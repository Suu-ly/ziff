use crate::annotations::Anchor;
use crate::git::{self, File, Review};
use anyhow::{Context, Result, ensure};
use std::{
    ffi::OsString,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug, PartialEq, Eq)]
pub enum Destination {
    Open(PathBuf),
    ConfirmLocal(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Editor {
    pub name: &'static str,
    pub icon: &'static str,
    launcher: PathBuf,
}

struct Application {
    name: &'static str,
    icon: &'static str,
    bundle: &'static str,
    commands: &'static [&'static str],
}

const SUPPORTED: &[Application] = &[
    Application {
        name: "Cursor",
        icon: "editors/cursor.svg",
        bundle: "Cursor",
        commands: &["cursor"],
    },
    Application {
        name: "VS Code",
        icon: "editors/vscode.svg",
        bundle: "Visual Studio Code",
        commands: &["code"],
    },
    Application {
        name: "Antigravity",
        icon: "editors/antigravity.svg",
        bundle: "Antigravity IDE",
        commands: &["antigravity-ide", "antigravity", "agy"],
    },
];

pub(crate) fn discover() -> Vec<Editor> {
    if cfg!(test) {
        // Simulated windows must never launch applications on the test machine.
        return SUPPORTED
            .iter()
            .map(|app| Editor {
                name: app.name,
                icon: app.icon,
                launcher: Path::new("/dev/null").join(app.commands[0]),
            })
            .collect();
    }
    let mut roots = vec![PathBuf::from("/Applications")];
    if let Some(home) = std::env::var_os("HOME") {
        roots.push(PathBuf::from(home).join("Applications"));
    }
    let path = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .unwrap_or_default();
    find_editors(&roots, &path)
}

fn find_editors(roots: &[PathBuf], path: &[PathBuf]) -> Vec<Editor> {
    SUPPORTED
        .iter()
        .filter_map(|app| {
            let bundled = roots
                .iter()
                .map(|root| root.join(format!("{}.app/Contents/Resources/app/bin", app.bundle)));
            let launcher = bundled
                .chain(path.iter().cloned())
                .flat_map(|dir| app.commands.iter().map(move |bin| dir.join(bin)))
                .find(|file| {
                    file.metadata()
                        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
                })?;
            Some(Editor {
                name: app.name,
                icon: app.icon,
                launcher,
            })
        })
        .collect()
}

pub(crate) fn preferred<'a>(available: &'a [Editor], saved: &str) -> Option<&'a Editor> {
    available
        .iter()
        .find(|e| e.name == saved)
        .or_else(|| available.first())
}

pub struct EditorTarget {
    repository: PathBuf,
    snapshot: Option<std::sync::Arc<git::Snapshot>>,
    branch: String,
    historical: bool,
    revision: String,
    pub(crate) path: PathBuf,
    pub line: usize,
}
impl EditorTarget {
    pub fn source_file(review: &Review, path: &Path, line: usize) -> Self {
        Self {
            repository: review.root.clone(),
            snapshot: review.snapshot.clone(),
            branch: review.source.clone(),
            historical: review.historical_source(),
            revision: review.head.clone(),
            path: path.to_owned(),
            line,
        }
    }
    pub fn from_review(review: &Review, file: &File, line: usize) -> Option<Self> {
        (!file.is_deleted()).then(|| Self::source_file(review, &file.path, line))
    }

    pub fn from_note(
        review: &Review,
        note: &crate::store::Note,
        anchor: Option<Anchor>,
    ) -> Option<Self> {
        if let Some(target) = anchor {
            let file = &review.files[target.file()];
            let line = match target {
                Anchor::File(_) => 1,
                Anchor::Lines(_, first, _) => file.source_line_at(first, None).unwrap_or(1),
            };
            return Self::from_review(review, file, line);
        }
        // Outdated notes may still identify a renamed file, but their old line is unreliable.
        if let Some(file) = review
            .files
            .iter()
            .find(|f| f.path == note.path)
            .or_else(|| {
                review
                    .files
                    .iter()
                    .find(|f| f.before == note.path && f.status == 'R')
            })
        {
            return Self::from_review(review, file, 1);
        }
        Some(Self::source_file(review, &note.path, 1))
    }

    fn read_snapshot(&self) -> Result<Vec<u8>> {
        let root = self
            .snapshot
            .as_ref()
            .map_or(self.repository.as_path(), |s| s.root());
        git::snapshot(root, &self.revision, &self.path)
    }
    pub fn destination(&self) -> Result<Destination> {
        let matches = crate::worktrees::matching(&crate::worktrees::WorktreeQuery {
            repository: &self.repository,
            branch: &self.branch,
            revision: &self.revision,
            historical: self.historical,
        })?;
        let fallback = matches.is_empty();
        let mut candidates = matches
            .iter()
            .map(|tree| &tree.path)
            .chain(fallback.then_some(&self.repository))
            .map(|root| root.join(&self.path))
            .filter(|path| path.is_file());
        let Some(first) = candidates.next() else {
            anyhow::bail!(
                "Couldn’t open {}. No local copy was found.",
                self.path.display()
            );
        };
        if !fallback && !self.historical {
            return Ok(Destination::Open(first));
        }
        let reviewed = self.read_snapshot()?;
        for path in std::iter::once(first.clone()).chain(candidates) {
            if std::fs::read(&path).as_deref().ok() == Some(reviewed.as_slice()) {
                return Ok(Destination::Open(path));
            }
        }
        Ok(Destination::ConfirmLocal(first))
    }

    #[cfg(test)]
    pub fn resolve(&self) -> Result<PathBuf> {
        match self.destination()? {
            Destination::Open(path) => Ok(path),
            Destination::ConfirmLocal(_) => anyhow::bail!("Local copy requires confirmation"),
        }
    }

    #[cfg(test)]
    pub fn location(&self) -> Result<OsString> {
        let mut loc = self.resolve()?.into_os_string();
        loc.push(format!(":{}", self.line));
        Ok(loc)
    }
}
impl Editor {
    pub fn open(&self, path: &Path, line: usize) -> Result<()> {
        ensure!(
            path.is_file(),
            "Couldn’t open {}. No local copy was found.",
            path.display()
        );
        let mut location = path.as_os_str().to_owned();
        location.push(format!(":{line}"));
        launch_at(&self.launcher, location).with_context(|| format!("Open with {}", self.name))
    }
}

#[cfg(test)]
pub(crate) fn launch(launcher: &Path, target: &EditorTarget) -> Result<()> {
    launch_at(launcher, target.location()?)
}

fn launch_at(launcher: &Path, location: OsString) -> Result<()> {
    let out = Command::new(launcher)
        .args(["--reuse-window", "--goto"])
        .arg(location)
        .output()
        .with_context(|| format!("Could not launch {}. Check that the editor is installed or its launcher is on PATH.", launcher.display()))?;
    ensure!(
        out.status.success(),
        "Editor exited with {}. {}",
        out.status,
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn launcher(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$0.args\"\n").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn executable_launchers_follow_bundle_precedence_and_preserve_the_fallback_target() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = [
            tmp.path().join("Applications"),
            tmp.path().join("home/Applications"),
        ];
        let path = [tmp.path().join("bin")];
        let bundle = roots[1].join("Visual Studio Code.app/Contents/Resources/app/bin/code");
        let cursor = path[0].join("cursor");
        fs::create_dir_all(path[0].join("agy")).unwrap();
        fs::write(&cursor, "not executable").unwrap();
        assert!(preferred(&find_editors(&roots, &path), "Cursor").is_none());
        launcher(&bundle);
        launcher(&path[0].join("code"));
        launcher(&path[0].join("antigravity"));
        let available = find_editors(&roots, &path);
        assert_eq!(
            available.iter().map(|e| e.name).collect::<Vec<_>>(),
            ["VS Code", "Antigravity"]
        );
        let fallback = preferred(&available, "Cursor").unwrap();
        assert_eq!(fallback.launcher, bundle);
        assert!(!bundle.with_extension("args").exists());
        let source = tmp.path().join("Review Page.tsx");
        fs::write(&source, "text").unwrap();
        fallback.open(&source, 17).unwrap();
        assert_eq!(
            fs::read_to_string(bundle.with_extension("args")).unwrap(),
            format!("--reuse-window\n--goto\n{}:17\n", source.display())
        );
        launcher(&cursor);
        let restored = find_editors(&roots, &path);
        assert_eq!(preferred(&restored, "Cursor").unwrap().launcher, cursor);
        assert_eq!(preferred(&restored, "VS Code").unwrap().launcher, bundle);
    }
}
