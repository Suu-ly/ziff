//! Private Git objects let all readers see one immutable view of the working files.
//! Neither the checkout's index nor its object database is a write destination.
use super::*;
use std::{fs, os::unix::ffi::OsStrExt, sync::Arc};
use tempfile::TempDir;

pub(crate) const WORKTREE: &str = ":worktree";
pub(crate) const WORKTREE_LABEL: &str = "Uncommitted changes";

pub(crate) struct Snapshot {
    directory: TempDir,
}

impl Snapshot {
    pub fn root(&self) -> &Path {
        self.directory.path()
    }

    fn new(op: &Operation, repo: &Path) -> Result<Self> {
        let directory = tempfile::Builder::new().prefix("ziff-review-").tempdir()?;
        let objects = git_path(op, repo, "objects")?;
        ensure!(
            !objects.as_os_str().as_bytes().contains(&b'\n'),
            "Unsupported Git object path"
        );
        let format = op.value(repo, &["rev-parse", "--show-object-format"])?;
        op.git(
            directory.path(),
            &[
                "init",
                "--quiet",
                "--template=",
                &format!("--object-format={format}"),
            ],
        )?;
        let info = directory.path().join(".git/objects/info");
        fs::create_dir_all(&info)?;
        let mut path = objects.into_os_string().into_vec();
        path.push(b'\n');
        fs::write(info.join("alternates"), path)?;
        let shallow = git_path(op, repo, "shallow")?;
        if shallow.is_file() {
            fs::copy(shallow, directory.path().join(".git/shallow"))?;
        }
        Ok(Self { directory })
    }

    fn capture(
        &self,
        op: &Operation,
        checkout: &Path,
        branch: &str,
        parent: &str,
    ) -> Result<String> {
        let private = self.root().join(".git");
        let index = private.join("index");
        let original = git_path(op, checkout, "index")?;
        if original.exists() {
            fs::copy(original, &index)?;
        } else if index.exists() {
            fs::remove_file(&index)?;
        }
        // Start with the actual index so tracked ignored files, staged additions
        // and sparse entries retain their Git semantics. Update only the copy.
        let run = |args: &[&str]| -> Result<String> {
            let output = op.output(
                Command::new("git")
                    .arg("-C")
                    .arg(checkout)
                    .env("GIT_INDEX_FILE", &index)
                    .env("GIT_OBJECT_DIRECTORY", private.join("objects"))
                    .env("GIT_OPTIONAL_LOCKS", "0")
                    .args([
                        "-c",
                        "core.hooksPath=/dev/null",
                        "-c",
                        "core.fsmonitor=false",
                        "-c",
                        "core.splitIndex=false",
                    ])
                    .args(args),
            )?;
            ensure!(
                output.status.success(),
                "Could not capture {}: {}",
                checkout.display(),
                String::from_utf8_lossy(&output.stderr).trim()
            );
            Ok(String::from_utf8(output.stdout)?.trim().to_owned())
        };
        run(&["add", "--all", "--", "."])?;
        let tree = run(&["write-tree"])?;
        let active = op
            .value(checkout, &["symbolic-ref", "--quiet", "--short", "HEAD"])
            .unwrap_or_else(|_| "HEAD".into());
        ensure!(
            (active == branch || format!("refs/heads/{active}") == branch)
                && op.value(checkout, &["rev-parse", "HEAD"])? == parent,
            "Checkout changed while loading. Refresh to retry."
        );
        // A deterministic, unreferenced parented commit gives blame the real
        // history and keeps the same identity across unchanged refreshes.
        let output = op.output(
            Command::new("git")
                .arg("-C")
                .arg(self.root())
                .env("GIT_AUTHOR_NAME", "Ziff")
                .env("GIT_AUTHOR_EMAIL", "review@ziff.invalid")
                .env("GIT_COMMITTER_NAME", "Ziff")
                .env("GIT_COMMITTER_EMAIL", "review@ziff.invalid")
                .env("GIT_AUTHOR_DATE", "@1000000000 +0000")
                .env("GIT_COMMITTER_DATE", "@1000000000 +0000")
                .args(["commit-tree", &tree, "-p", parent, "-m", WORKTREE_LABEL]),
        )?;
        ensure!(
            output.status.success(),
            "Could not capture Git tree: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(String::from_utf8(output.stdout)?.trim().to_owned())
    }
}

fn git_path(op: &Operation, repo: &Path, name: &str) -> Result<PathBuf> {
    let mut path = op.git(
        repo,
        &["rev-parse", "--path-format=absolute", "--git-path", name],
    )?;
    ensure!(path.pop() == Some(b'\n'), "Missing Git path");
    Ok(PathBuf::from(OsString::from_vec(path)))
}

impl Review {
    pub fn object_root(&self) -> &Path {
        self.snapshot
            .as_ref()
            .map_or(self.root.as_path(), |s| s.root())
    }
    pub fn source_root(&self) -> &Path {
        self.revision_root(&self.head)
    }
    pub fn revision_label<'a>(&self, rev: &'a str) -> &'a str {
        if self.local_revision(rev) {
            WORKTREE_LABEL
        } else {
            rev
        }
    }
    pub fn revision_root(&self, rev: &str) -> &Path {
        if self.local_revision(rev) {
            self.object_root()
        } else {
            &self.root
        }
    }

    pub fn local_revision(&self, rev: &str) -> bool {
        (self.pins.source.as_deref() == Some(WORKTREE) && self.head == rev)
            || (self.pins.target.as_deref() == Some(WORKTREE) && self.base == rev)
    }

    pub(super) fn capture_checkouts(&mut self, op: &Operation) -> Result<()> {
        let source = self.pins.source.as_deref() == Some(WORKTREE);
        let target = self.pins.target.as_deref() == Some(WORKTREE);
        if !source && !target {
            return Ok(());
        }
        let snapshot = Arc::new(Snapshot::new(op, &self.root)?);
        if source {
            let path = self
                .source_checkout
                .as_ref()
                .context("Source branch is not checked out locally")?;
            self.head = snapshot.capture(op, path, &self.source, &self.head)?;
        }
        if target {
            let path = self
                .target_checkout
                .as_ref()
                .context("Target branch is not checked out locally")?;
            self.base = if source && self.source_checkout.as_ref() == Some(path) {
                self.head.clone()
            } else {
                snapshot.capture(op, path, &self.target, &self.base)?
            };
        }
        self.snapshot = Some(snapshot);
        Ok(())
    }
}
