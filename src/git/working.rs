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

#[derive(Default)]
struct WorkingChanges {
    invalidate: Vec<u8>,
    update: Vec<u8>,
}

impl WorkingChanges {
    // Each porcelain v1 record owns one path when rename detection is off.
    fn from_status(status: &[u8], on_disk: impl Fn(&Path) -> Result<bool>) -> Result<Self> {
        let mut changes = Self::default();
        for record in status.split(|&b| b == 0).filter(|r| !r.is_empty()) {
            let [index, worktree, b' ', path @ ..] = record else {
                bail!("Invalid Git status record");
            };
            let path = path.strip_suffix(b"/").unwrap_or(path);
            if *worktree == b' ' {
                // Keep staged deletions, gitlinks and sparse entries without
                // local files. A re-created untracked path has its own record.
                if *index == b'D' || !on_disk(Path::new(std::ffi::OsStr::from_bytes(path)))? {
                    continue;
                }
                // A staged file can still match its cached stat data even when
                // a clean filter changed the blob. Force a read from disk.
                changes.invalidate.extend_from_slice(path);
                changes.invalidate.push(0);
            }
            changes.update.extend_from_slice(path);
            changes.update.push(0);
        }
        Ok(changes)
    }
}

struct SnapshotIndex<'a> {
    op: &'a Operation,
    checkout: &'a Path,
    private: PathBuf,
}

impl SnapshotIndex<'_> {
    fn git(&self) -> Command {
        let mut command = Command::new("git");
        command
            .arg("-C")
            .arg(self.checkout)
            .env("GIT_INDEX_FILE", self.private.join("index"))
            .env("GIT_OBJECT_DIRECTORY", self.private.join("objects"))
            .env("GIT_OPTIONAL_LOCKS", "0")
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.splitIndex=false",
            ]);
        command
    }

    fn run(&self, command: &mut Command, paths: Option<&[u8]>) -> Result<Vec<u8>> {
        let output = if let Some(paths) = paths {
            let input = self.private.join("paths");
            fs::write(&input, paths)?;
            self.op.output_with_stdin(
                command.args(["-z", "--stdin"]),
                fs::File::open(input)?.into(),
            )?
        } else {
            self.op.output(command)?
        };
        ensure!(
            output.status.success(),
            "Could not capture {}: {}",
            self.checkout.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
        Ok(output.stdout)
    }

    fn copy_index(&self) -> Result<()> {
        let original = git_path(self.op, self.checkout, "index")?;
        let index = self.private.join("index");
        if original.exists() {
            fs::copy(original, index)?;
        } else if index.exists() {
            fs::remove_file(index)?;
        }
        Ok(())
    }

    fn changes(&self) -> Result<WorkingChanges> {
        // Git can use the checkout's own filters to verify touched but clean
        // files. Keep any LFS objects from that check in the snapshot.
        let mut lfs = OsString::from("lfs.storage=");
        lfs.push(self.private.join("lfs"));
        let status = self.run(
            self.git()
                .env("GIT_LFS_SKIP_SMUDGE", "1")
                .arg("-c")
                .arg(lfs)
                .args([
                    "status",
                    "--porcelain=v1",
                    "-z",
                    "--no-renames",
                    "--untracked-files=all",
                ]),
            None,
        )?;
        WorkingChanges::from_status(&status, |path| {
            match self.checkout.join(path).symlink_metadata() {
                Ok(meta) => Ok(meta.is_file() || meta.is_symlink()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
                Err(e) => Err(e.into()),
            }
        })
    }

    fn write_tree(&self) -> Result<String> {
        self.copy_index()?;
        let changes = self.changes()?;
        if !changes.update.is_empty() {
            // Resolve a split index while Git can still find the checkout's
            // shared index. Only the private copy loses its cached entries.
            self.run(
                self.git()
                    .args(["update-index", "--no-split-index", "--force-remove"]),
                Some(&changes.invalidate),
            )?;
            self.run(
                self.git()
                    .env("GIT_DIR", &self.private)
                    .env("GIT_WORK_TREE", self.checkout)
                    .args(["update-index", "--add", "--remove", "--replace"]),
                Some(&changes.update),
            )?;
        }
        let tree = self.run(self.git().arg("write-tree"), None)?;
        Ok(String::from_utf8(tree)?.trim().to_owned())
    }
}

impl Snapshot {
    pub fn root(&self) -> &Path {
        self.directory.path()
    }

    pub(crate) fn new(op: &Operation, repo: &Path) -> Result<Self> {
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
        // These attributes take precedence over every .gitattributes in the
        // checkout. Only the private index reads edited files with this policy.
        let attributes = directory.path().join(".git/info");
        fs::create_dir_all(&attributes)?;
        fs::write(
            attributes.join("attributes"),
            b"* -filter -text -crlf -ident !eol !working-tree-encoding\n",
        )?;
        let shallow = git_path(op, repo, "shallow")?;
        if shallow.is_file() {
            fs::copy(shallow, directory.path().join(".git/shallow"))?;
        }
        Ok(Self { directory })
    }

    // The picker only needs the tree and its parent for Git's line counts.
    pub(crate) fn changes(
        &self,
        op: &Operation,
        checkout: &Path,
        branch: &str,
    ) -> Result<(String, String)> {
        let head = op.value(checkout, &["rev-parse", "HEAD"])?;
        let tree = self.write_tree(op, checkout, branch, &head)?;
        Ok((head, tree))
    }

    fn write_tree(
        &self,
        op: &Operation,
        checkout: &Path,
        branch: &str,
        parent: &str,
    ) -> Result<String> {
        let tree = SnapshotIndex {
            op,
            checkout,
            private: self.root().join(".git"),
        }
        .write_tree()?;
        let active = op
            .value(checkout, &["symbolic-ref", "--quiet", "--short", "HEAD"])
            .unwrap_or_else(|_| "HEAD".into());
        ensure!(
            (active == branch || format!("refs/heads/{active}") == branch)
                && op.value(checkout, &["rev-parse", "HEAD"])? == parent,
            "Checkout changed while loading. Refresh to retry."
        );
        Ok(tree)
    }

    fn capture(
        &self,
        op: &Operation,
        checkout: &Path,
        branch: &str,
        parent: &str,
    ) -> Result<String> {
        let tree = self.write_tree(op, checkout, branch, parent)?;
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
        let source = (self.pins.source.as_deref() == Some(WORKTREE))
            .then(|| self.source_checkout.require("Source"))
            .transpose()?;
        let target = (self.pins.target.as_deref() == Some(WORKTREE))
            .then(|| self.target_checkout.require("Target"))
            .transpose()?;
        if source.is_none() && target.is_none() {
            return Ok(());
        }
        let snapshot = Arc::new(Snapshot::new(op, &self.root)?);
        if let Some(path) = source {
            self.head = snapshot.capture(op, path, &self.source, &self.head)?;
        }
        if let Some(path) = target {
            self.base = if source == Some(path) {
                self.head.clone()
            } else {
                snapshot.capture(op, path, &self.target, &self.base)?
            };
        }
        self.snapshot = Some(snapshot);
        Ok(())
    }
}
