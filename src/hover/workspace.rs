use super::Revision;
use anyhow::{Result, ensure};
use git2::{Repository, StatusOptions};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::{
    ffi::OsStr,
    fs,
    os::unix::{ffi::OsStrExt, fs::symlink},
    path::{Component, Path, PathBuf},
};

pub(super) enum Workspace {
    Checkout {
        root: PathBuf,
        changed: Arc<AtomicBool>,
        _watcher: RecommendedWatcher,
    },
    Snapshot(tempfile::TempDir),
}

fn clean_at(path: &Path, commit: &str) -> bool {
    let Ok(repo) = Repository::open(path) else {
        return false;
    };
    if repo
        .head()
        .ok()
        .and_then(|r| r.target())
        .is_none_or(|id| id.to_string() != commit)
    {
        return false;
    }
    let mut options = StatusOptions::new();
    options.include_untracked(true).include_ignored(false);
    repo.statuses(Some(&mut options))
        .is_ok_and(|s| s.is_empty())
}

impl Workspace {
    pub fn path(&self) -> &Path {
        match self {
            Self::Checkout { root, .. } => root,
            Self::Snapshot(dir) => dir.path(),
        }
    }
    pub fn still_current(&self) -> bool {
        match self {
            Self::Checkout { changed, .. } => !changed.load(Ordering::Acquire),
            Self::Snapshot(_) => true,
        }
    }
    fn watch_checkout(path: &Path, commit: &str) -> Option<Self> {
        let root = path.canonicalize().ok()?;
        let repo = Repository::open(&root).ok()?;
        let git_dir = repo.path().canonicalize().ok()?;
        let common = repo.commondir().canonicalize().ok()?;
        let changed = Arc::new(AtomicBool::new(false));
        let dirty = changed.clone();
        let metadata = [git_dir.clone(), common.clone()];
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                let relevant = event.map_or(true, |e| {
                    e.need_rescan()
                        || e.paths.iter().any(|path| {
                            // Index locks and other Git bookkeeping do not change the reviewed document.
                            metadata
                                .iter()
                                .find_map(|dir| path.strip_prefix(dir).ok())
                                .is_none_or(|rel| {
                                    rel == Path::new("HEAD")
                                        || rel == Path::new("packed-refs")
                                        || rel.starts_with("refs")
                                })
                        })
                });
                if relevant {
                    dirty.store(true, Ordering::Release);
                }
            })
            .ok()?;
        watcher.watch(&root, RecursiveMode::Recursive).ok()?;
        for (i, dir) in [&git_dir, &common].into_iter().enumerate() {
            if !dir.starts_with(&root) && (i == 0 || dir != &git_dir) {
                watcher.watch(dir, RecursiveMode::Recursive).ok()?;
            }
        }
        clean_at(&root, commit).then_some(Self::Checkout {
            root,
            changed,
            _watcher: watcher,
        })
    }

    pub fn open(revision: &Revision) -> Result<Self> {
        let candidates = crate::worktrees::matching(&crate::worktrees::WorktreeQuery {
            repository: &revision.repo,
            branch: "",
            revision: &revision.commit,
            historical: true,
        })?;
        for candidate in candidates {
            if let Some(workspace) = Self::watch_checkout(&candidate.path, &revision.commit) {
                return Ok(workspace);
            }
        }
        Self::snapshot(revision)
    }

    pub fn snapshot(revision: &Revision) -> Result<Self> {
        let repo = Repository::open(&revision.repo)?;
        let tree = repo.revparse_single(&revision.commit)?.peel_to_tree()?;
        let dir = tempfile::Builder::new()
            .prefix("diffuse-hover-")
            .tempdir_in(std::env::temp_dir().canonicalize()?)?;
        export_tree(&repo, &tree, dir.path(), 0)?;
        Ok(Self::Snapshot(dir))
    }
}

// Preserve internal relative links. A revision cannot redirect the export into another checkout.
fn internal_link(path: &Path, mut depth: usize) -> bool {
    let mut descended = false;
    for part in path.components() {
        match part {
            Component::CurDir => (),
            Component::Normal(_) => descended = true,
            Component::ParentDir if !descended && depth > 0 => depth -= 1,
            _ => return false,
        }
    }
    true
}

fn export_tree(repo: &Repository, tree: &git2::Tree<'_>, dir: &Path, depth: usize) -> Result<()> {
    use std::io::Write;
    for entry in tree {
        let name = Path::new(OsStr::from_bytes(entry.name_bytes()));
        ensure!(
            matches!(
                name.components().collect::<Vec<_>>().as_slice(),
                [Component::Normal(_)]
            ) && !entry.name_bytes().eq_ignore_ascii_case(b".git"),
            "Invalid Git entry"
        );
        let path = dir.join(name);
        match entry.filemode() {
            0o040000 => {
                fs::create_dir(&path)?;
                export_tree(repo, &repo.find_tree(entry.id())?, &path, depth + 1)?;
            }
            0o100644 | 0o100755 => {
                fs::File::create_new(path)?.write_all(repo.find_blob(entry.id())?.content())?;
            }
            0o120000 => {
                let blob = repo.find_blob(entry.id())?;
                let target = Path::new(OsStr::from_bytes(blob.content()));
                if internal_link(target, depth) {
                    symlink(target, path)?;
                }
            }
            _ => (),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn changed_checkout_is_replaced_by_the_reviewed_snapshot() {
        let temp = tempfile::tempdir().unwrap();
        let repo = Repository::init(temp.path()).unwrap();
        let path = Path::new("types.ts");
        fs::write(temp.path().join(path), "export type Value = string;").unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(path).unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let author = git2::Signature::now("Reviewer", "review@example.invalid").unwrap();
        let commit = repo
            .commit(Some("HEAD"), &author, &author, "types", &tree, &[])
            .unwrap();
        let revision = Revision {
            repo: temp.path().to_owned(),
            commit: commit.to_string(),
        };
        let workspace = Workspace::open(&revision).unwrap();
        assert!(matches!(workspace, Workspace::Checkout { .. }));
        assert!(workspace.still_current());
        fs::write(temp.path().join(path), "export type Value = number;").unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while workspace.still_current() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            !workspace.still_current(),
            "checkout change was not observed"
        );
        let snapshot = Workspace::open(&revision).unwrap();
        assert!(matches!(snapshot, Workspace::Snapshot(_)));
        assert_eq!(
            fs::read_to_string(snapshot.path().join(path)).unwrap(),
            "export type Value = string;"
        );
    }
}
