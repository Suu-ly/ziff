use super::{Operation, Snapshot};
use crate::git::{self, Review};
use anyhow::{Context, Result, ensure};
use std::path::Path;

pub(crate) fn matching_remote(
    op: &Operation,
    root: &Path,
    matches: impl Fn(&str) -> bool,
) -> Option<String> {
    if root.as_os_str().is_empty() {
        return None;
    }
    let remotes = String::from_utf8(op.git(root, &["remote"]).ok()?).ok()?;
    let mut names = remotes.lines().collect::<Vec<_>>();
    names.sort_by_key(|name| *name != "origin");
    names
        .into_iter()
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
        if !op.has_commit(root, &version.source)
            && let Some(reference) = &version.source_ref
            && reference.starts_with("refs/")
            && git2::Reference::is_valid_name(reference)
        {
            // Some servers only advertise the version ref. Verify the object even if it moved.
            let _ = op.fetch_object(root, remote, reference);
        }
        // Target history uses the review version's tip even if no local branch tracks it.
        for id in [&version.source, &version.base, &version.target] {
            if !op.has_commit(root, id) {
                op.fetch_object(root, remote, id).context(
                    "Could not fetch the review revision. Check Git access and your network.",
                )?;
                ensure!(
                    op.has_commit(root, id),
                    "This review revision is unavailable. Refresh the review."
                );
            }
        }
        Ok(())
    }

    pub(crate) fn compare(
        &self,
        op: &Operation,
        root: &Path,
        remote: &str,
    ) -> Result<(Review, git::RevisionPins)> {
        self.validate()?;
        self.fetch(op, root, remote)?;
        let mut branches = git::ReviewRemote::new(
            remote,
            self.same_repository.then_some(self.source.as_str()),
            &self.destination,
        );
        branches.refresh(op, root);
        let mut pins = git::RevisionPins {
            source: Some(self.version.source.clone()),
            target: Some(self.version.target.clone()),
        };
        branches.unpin_latest(&mut pins);
        // A remote review identifies its actual merge base independently of the target tip.
        let mut review = git::compare_in(
            op,
            git::Comparison {
                direct: false,
                root,
                source: &self.source,
                target: &self.destination,
                remote: branches,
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
        review.target_tip.clone_from(&self.version.target);
        Ok((review, pins))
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
        let (_, missing) = request.compare(&op, local, "origin")?;
        assert_eq!(missing.source.as_deref(), Some(source.as_str()));
        assert_eq!(
            missing.target.as_deref(),
            Some(request.version.target.as_str())
        );
        git::git(origin, &["branch", "topic", &source])?;
        request.version.target = source.clone();
        let (_, latest) = request.compare(&op, local, "origin")?;
        assert!(latest.source.is_none() && latest.target.is_none());
        request.same_repository = false;
        let (fork, pins) = request.compare(&op, local, "origin")?;
        assert_eq!(pins.source.as_ref(), Some(&source));
        assert!(fork.historical_source());
        assert!(fork.remote.source.as_ref().unwrap().branch.is_none());
        request.same_repository = true;
        let (_, unknown) = request.compare(&op, local, "absent")?;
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
