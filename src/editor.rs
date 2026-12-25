use crate::git::{self, File, Review};
use anyhow::{Context, Result, ensure};
use std::{
    ffi::OsString,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

pub struct Mismatch {
    pub local: PathBuf,
    pub snapshot: PathBuf,
}

pub enum Destination {
    Open(PathBuf),
    Choose(Mismatch),
}

pub struct OpenFile {
    pub editor: String,
    pub path: PathBuf,
    pub line: usize,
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
    pub fn from_review(review: &Review, file: &File, base_side: bool, line: usize) -> Self {
        if !base_side && file.status != 'D' {
            return Self::source_file(review, &file.path, line);
        }
        Self {
            repository: review.root.clone(),
            snapshot: review.snapshot.clone(),
            branch: review.target.clone(),
            historical: !review.pins.exact() || review.pins.target.is_some(),
            revision: review.base.clone(),
            path: file.before.clone(),
            line,
        }
    }
    pub fn from_note(
        review: &Review,
        note: &crate::store::Note,
        anchor: Option<crate::annotations::Anchor>,
    ) -> Self {
        let base = note.side == crate::store::Side::Base;
        if let Some(target) = anchor {
            return Self::from_review(
                review,
                &review.files[target.file()],
                base,
                note.location(review, anchor).first.max(1),
            );
        }
        Self {
            repository: note.repo.clone(),
            snapshot: review.snapshot.clone(),
            branch: if base { &note.target } else { &note.source }.clone(),
            historical: true,
            revision: note.rev.clone(),
            path: note.path.clone(),
            line: note.first.max(1),
        }
    }
    #[cfg(test)]
    pub fn resolve(&self, data_dir: &Path) -> Result<PathBuf> {
        Ok(match self.destination(data_dir)? {
            Destination::Open(path) => path,
            Destination::Choose(choice) => choice.snapshot,
        })
    }
    fn read_snapshot(&self) -> Result<Vec<u8>> {
        let root = self
            .snapshot
            .as_ref()
            .map_or(self.repository.as_path(), |s| s.root());
        git::snapshot(root, &self.revision, &self.path)
    }
    pub fn destination(&self, data_dir: &Path) -> Result<Destination> {
        let matches = crate::worktrees::matching(&crate::worktrees::WorktreeQuery {
            repository: &self.repository,
            branch: &self.branch,
            revision: &self.revision,
            historical: self.historical,
        })?;
        if matches.is_empty() {
            let local = self.repository.join(&self.path);
            if local.is_file() {
                let bytes = self.read_snapshot()?;
                if std::fs::read(&local).ok().as_deref() == Some(&bytes) {
                    return Ok(Destination::Open(local));
                }
                let snapshot = self.cached_snapshot(data_dir, Some(bytes))?;
                return Ok(Destination::Choose(Mismatch { local, snapshot }));
            }
        }
        let mut reviewed = None;
        for tree in matches {
            let path = tree.path.join(&self.path);
            if !path.is_file() {
                continue;
            }
            if !self.historical {
                return Ok(Destination::Open(path));
            }
            if reviewed.is_none() {
                reviewed = Some(self.read_snapshot()?);
            }
            if std::fs::read(&path).ok().as_deref() == reviewed.as_deref() {
                return Ok(Destination::Open(path));
            }
        }
        self.cached_snapshot(data_dir, reviewed)
            .map(Destination::Open)
    }

    fn cached_snapshot(&self, data_dir: &Path, reviewed: Option<Vec<u8>>) -> Result<PathBuf> {
        let dest = data_dir
            .join("Snapshots")
            .join(&self.revision)
            .join(&self.path);
        if dest.is_file() {
            return Ok(dest);
        }
        let parent = dest.parent().context("Missing snapshot directory")?;
        std::fs::create_dir_all(parent)?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        let bytes = match reviewed {
            Some(bytes) => bytes,
            None => self.read_snapshot()?,
        };
        tmp.write_all(&bytes)?;
        let mut permissions = tmp.as_file().metadata()?.permissions();
        permissions.set_readonly(true);
        tmp.as_file().set_permissions(permissions)?;
        match tmp.persist_noclobber(&dest) {
            Ok(_) => {}
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
        Ok(dest)
    }
    #[cfg(test)]
    pub fn location(&self, data_dir: &Path) -> Result<OsString> {
        let mut loc = self.resolve(data_dir)?.into_os_string();
        loc.push(format!(":{}", self.line));
        Ok(loc)
    }
}
pub fn open(file: OpenFile) -> Result<()> {
    let editor = file.editor.as_str();
    let (app, binaries): (&str, &[&str]) = match editor {
        "Cursor" => ("Cursor", &["cursor"]),
        "VS Code" => ("Visual Studio Code", &["code"]),
        "Antigravity" => (
            "Antigravity IDE",
            &["antigravity-ide", "antigravity", "agy"],
        ),
        _ => anyhow::bail!("Unknown editor {editor}"),
    };
    let mut roots = vec![PathBuf::from("/Applications")];
    if let Some(home) = std::env::var_os("HOME") {
        roots.push(PathBuf::from(home).join("Applications"));
    }
    let cmd = roots
        .iter()
        .flat_map(|root| {
            binaries
                .iter()
                .map(move |bin| root.join(format!("{app}.app/Contents/Resources/app/bin/{bin}")))
        })
        .find(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from(binaries[0]));
    let mut location = file.path.into_os_string();
    location.push(format!(":{}", file.line));
    launch_at(&cmd, location).with_context(|| format!("Open with {editor}"))
}

#[cfg(test)]
pub(crate) fn launch(launcher: &Path, target: &EditorTarget, data_dir: &Path) -> Result<()> {
    launch_at(launcher, target.location(data_dir)?)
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
