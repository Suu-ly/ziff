use crate::annotations::Anchor;
use crate::git::{self, File, Review};
use anyhow::{Context, Result, ensure};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug, PartialEq, Eq)]
pub enum Destination {
    Open(PathBuf),
    ConfirmLocal(PathBuf),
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
pub fn open(file: OpenFile) -> Result<()> {
    ensure!(
        file.path.is_file(),
        "Couldn’t open {}. No local copy was found.",
        file.path.display()
    );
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
