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

impl super::Revision {
    fn fetch_specs(&self, missing: &[&str]) -> Vec<String> {
        let reference = self
            .source_ref
            .as_deref()
            .filter(|r| r.starts_with("refs/") && git2::Reference::is_valid_name(r));
        missing
            .iter()
            .map(|&id| {
                if id == self.source {
                    reference.unwrap_or(id)
                } else {
                    id
                }
                .to_owned()
            })
            .collect()
    }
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

    fn missing_commits<'a>(&'a self, op: &Operation, root: &Path) -> Vec<&'a str> {
        let v = &self.version;
        let mut ids = Vec::new();
        for id in [&v.source, &v.base, &v.target] {
            if !ids.contains(&id.as_str()) && !op.has_commit(root, id) {
                ids.push(id.as_str());
            }
        }
        ids
    }

    fn fetch(&self, op: &Operation, root: &Path, remote: &str) -> Result<()> {
        let missing = self.missing_commits(op, root);
        if missing.is_empty() {
            return Ok(());
        }
        op.report("Fetching review commits…");
        let first = self.version.fetch_specs(&missing);
        // A moved or missing version ref can fail the whole batch. A successful
        // fetch can also return a newer commit, so check the exact IDs either way.
        let result = op.fetch_refs(root, remote, &first);
        ensure!(op.current(), "Cancelled");
        let remaining = self.missing_commits(op, root);
        if remaining.is_empty() {
            return Ok(());
        }
        const FAILED: &str =
            "Could not fetch the review revision. Check Git access and your network.";
        if first == remaining {
            result.context(FAILED)?;
        } else {
            let ids: Vec<_> = remaining.iter().map(|id| (*id).to_owned()).collect();
            op.fetch_refs(root, remote, &ids).context(FAILED)?;
        }
        ensure!(
            remaining.iter().all(|id| op.has_commit(root, id)),
            "This review revision is unavailable. Refresh the review."
        );
        Ok(())
    }

    pub(crate) fn compare(
        &self,
        op: &Operation,
        root: &Path,
        remote: &str,
    ) -> Result<(Review, git::RevisionPins)> {
        self.validate()?;
        op.report("Checking review commits…");
        self.fetch(op, root, remote)?;
        let mut branches = git::ReviewRemote::new(
            remote,
            self.same_repository.then_some(self.source.as_str()),
            &self.destination,
        );
        branches.refresh(op, root);
        op.begin_comparison()?;
        let mut pins = git::RevisionPins {
            source: Some(self.version.source.clone()),
            target: Some(self.version.target.clone()),
        };
        branches.unpin_latest(&mut pins);
        // A remote review identifies its actual merge base independently of the target tip.
        let mut review = git::compare_in(
            op,
            git::Comparison {
                mode: git::ComparisonMode::Explicit,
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
        let review_base = commit()?;
        let target = commit()?;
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
                base: review_base.clone(),
                target: target.clone(),
                source_ref: Some(reference.into()),
            },
        };

        std::fs::write(local.join("untracked"), "unsaved")?;
        let refs = git::git(local, &["show-ref", "--head"])?;
        assert!(git::git(local, &["cat-file", "-e", &source]).is_err());
        // Count real fetches without contacting an external service.
        use std::os::unix::fs::PermissionsExt;
        let upload = local.join("upload");
        std::fs::write(
            &upload,
            r#"#!/bin/sh
echo fetch >> "$0.log"
exec git-upload-pack "$@"
"#,
        )?;
        std::fs::set_permissions(&upload, std::fs::Permissions::from_mode(0o755))?;
        git::git(
            local,
            &[
                "config",
                "remote.origin.uploadpack",
                upload.to_str().unwrap(),
            ],
        )?;
        let count = || {
            std::fs::read_to_string(local.join("upload.log"))
                .unwrap()
                .lines()
                .count()
        };
        request.fetch(&Operation::default(), local, "origin")?;
        assert_eq!(count(), 1);
        for sha in [&source, &review_base, &target] {
            git::git(local, &["cat-file", "-e", sha])?;
        }
        request.fetch(&Operation::default(), local, "origin")?;
        assert_eq!(count(), 1);
        let exact = commit()?;
        request.version.source = exact.clone();
        request.version.target = exact.clone();
        assert_eq!(
            request.missing_commits(&Operation::default(), local),
            [exact.as_str()]
        );
        // The advertised version ref still points to the previous source.
        request.fetch(&Operation::default(), local, "origin")?;
        assert_eq!(count(), 3);
        git::git(local, &["cat-file", "-e", &exact])?;
        request.version.source = source.clone();
        request.version.target = target.clone();
        git::git(origin, &["update-ref", "refs/heads/main", &source])?;
        assert_eq!(
            String::from_utf8(git::git(local, &["rev-parse", "HEAD"])?)?.trim(),
            base
        );
        let op = Operation::default();
        let (compared, missing) = request.compare(&op, local, "origin")?;
        assert_eq!(compared.head, source);
        assert_eq!(compared.base, review_base);
        assert_eq!(compared.target_tip, target);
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
