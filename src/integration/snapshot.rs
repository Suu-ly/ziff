use super::{Operation, Snapshot};
use crate::git::{self, Review};
use anyhow::{Context, Result, ensure};
use std::{path::Path, time::Duration};

pub(crate) fn matching_remote(
    op: &Operation,
    root: &Path,
    matches: impl Fn(&str) -> bool,
) -> Option<String> {
    if root.as_os_str().is_empty() {
        return None;
    }
    let remotes = String::from_utf8(op.git(root, &["remote"]).ok()?).ok()?;
    remotes
        .lines()
        .find(|name| {
            let Ok(bytes) = op.git(root, &["remote", "get-url", "--", name]) else {
                return false;
            };
            matches(String::from_utf8_lossy(&bytes).trim())
        })
        .map(str::to_owned)
}

impl Snapshot {
    fn validate(&self) -> Result<()> {
        let v = &self.version;
        ensure!(
            [&self.source, &self.destination]
                .into_iter()
                .all(|branch| git2::Branch::name_is_valid(branch).unwrap_or(false))
                && [&v.source, &v.base, &v.target]
                    .into_iter()
                    .all(|id| matches!(id.len(), 40 | 64)
                        && id.bytes().all(|c| c.is_ascii_hexdigit())),
            "Invalid branch or revision in review."
        );
        Ok(())
    }

    fn fetch(&self, op: &Operation, root: &Path, remote: &str) -> Result<()> {
        let version = &self.version;
        let present = |id: &str| {
            op.git(root, &["cat-file", "-e", &format!("{id}^{{commit}}")])
                .is_ok()
        };
        let fetch = |name: &str| {
            op.git(
                root,
                &[
                    "fetch",
                    "--no-tags",
                    "--no-prune",
                    "--no-write-fetch-head",
                    "--no-recurse-submodules",
                    "--refmap=",
                    "--",
                    remote,
                    name,
                ],
            )
        };
        if !present(&version.source)
            && let Some(reference) = &version.source_ref
            && reference.starts_with("refs/")
            && git2::Reference::is_valid_name(reference)
        {
            // Some servers only advertise the version ref. Verify the object even if it moved.
            let _ = fetch(reference);
        }
        // Target history uses the review version's tip even if no local branch tracks it.
        for id in [&version.source, &version.base, &version.target] {
            if !present(id) {
                fetch(id).context(
                    "Could not fetch the review revision. Check Git access and your network.",
                )?;
                ensure!(
                    present(id),
                    "This review revision is unavailable. Refresh the review."
                );
            }
        }
        Ok(())
    }

    // Only advertise Latest for an exact, verified remote branch head. A
    // fork, deleted branch or unavailable remote cannot establish that fact.
    fn display_pins(&self, op: &Operation, root: &Path, remote: &str) -> git::RevisionPins {
        let source = format!("refs/heads/{}", self.source);
        let target = format!("refs/heads/{}", self.destination);
        let budget = Duration::from_secs(3).min(op.remaining() / 2);
        let heads = op
            .limited(budget)
            .git(
                root,
                &[
                    "ls-remote",
                    "--heads",
                    "--refs",
                    "--",
                    remote,
                    &source,
                    &target,
                ],
            )
            .unwrap_or_default();
        let heads = String::from_utf8_lossy(&heads);
        let matches = |name: &str, sha: &str| {
            heads
                .lines()
                .any(|line| line.split_once('\t') == Some((sha, name)))
        };
        let version = &self.version;
        git::RevisionPins {
            source: (!(self.same_repository && matches(&source, &version.source)))
                .then(|| version.source.clone()),
            target: (!matches(&target, self.version.target.as_str()))
                .then(|| self.version.target.as_str().into()),
        }
    }

    pub(crate) fn compare(
        &self,
        op: &Operation,
        root: &Path,
        remote: &str,
    ) -> Result<(Review, git::RevisionPins)> {
        self.validate()?;
        self.fetch(op, root, remote)?;
        // A remote review identifies its actual merge base independently of the target tip.
        let mut review = git::compare_in(
            op,
            git::Comparison {
                root,
                source: &self.source,
                target: &self.destination,
                pins: git::RevisionPins {
                    source: Some(self.version.source.clone()),
                    target: Some(self.version.base.clone()),
                },
                loaded: None,
            },
            || op.current(),
            |_, _| {},
        )
        .context("Could not compare the review commits. Verify the checkout and retry.")?;
        review.pins = Default::default();
        Ok((review, self.display_pins(op, root, remote)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fetch_version_in_restricted_clone_leaves_refs_and_worktree_alone() -> Result<()> {
        let upstream = tempfile::tempdir()?;
        let checkout = tempfile::tempdir()?;
        let local = checkout.path();
        let origin = upstream.path();
        let commit = || -> Result<String> {
            git::git(
                origin,
                &[
                    "-c",
                    "user.name=Reviewer",
                    "-c",
                    "user.email=review@example.invalid",
                    "commit",
                    "--no-gpg-sign",
                    "--allow-empty",
                    "-qm",
                    "commit",
                ],
            )?;
            Ok(
                String::from_utf8(git::git(origin, &["rev-parse", "HEAD"])?)?
                    .trim()
                    .to_string(),
            )
        };
        git::git(origin, &["init", "-qb", "main"])?;
        let base = commit()?;
        git::git(
            local,
            &[
                "clone",
                "-q",
                "--single-branch",
                "--branch",
                "main",
                origin.to_str().unwrap(),
                ".",
            ],
        )?;
        let source = commit()?;
        let reference = "refs/merge-requests/0/5/1";
        git::git(origin, &["update-ref", reference, &source])?;
        let mut request = Snapshot {
            source: "topic".into(),
            destination: "main".into(),
            same_repository: true,
            discussions: None,
            version: crate::integration::Revision {
                source: source.clone(),
                base: base.clone(),
                target: base.clone(),
                source_ref: Some(reference.into()),
            },
        };

        std::fs::write(local.join("untracked"), "unsaved")?;
        let refs = git::git(local, &["show-ref", "--head"])?;
        assert!(git::git(local, &["cat-file", "-e", &source]).is_err());
        request.fetch(&Operation::default(), local, "origin")?;
        git::git(local, &["cat-file", "-e", &source])?;
        let op = Operation::default();
        let missing = request.display_pins(&op, local, "origin");
        assert_eq!(missing.source.as_deref(), Some(source.as_str()));
        assert_eq!(
            missing.target.as_deref(),
            Some(request.version.target.as_str())
        );
        git::git(origin, &["branch", "topic", &source])?;
        request.version.target = source.clone();
        let latest = request.display_pins(&op, local, "origin");
        assert!(latest.source.is_none() && latest.target.is_none());
        request.same_repository = false;
        assert!(request.display_pins(&op, local, "origin").source.is_some());
        let unknown = request.display_pins(&op, local, "absent");
        assert!(unknown.source.is_some() && unknown.target.is_some());
        request.version.source = "f".repeat(40);
        assert!(
            request
                .fetch(&Operation::default(), local, "origin")
                .is_err()
        );
        assert_eq!(git::git(local, &["show-ref", "--head"])?, refs);
        assert_eq!(std::fs::read_to_string(local.join("untracked"))?, "unsaved");
        assert!(!local.join(".git/FETCH_HEAD").exists());
        Ok(())
    }
}
