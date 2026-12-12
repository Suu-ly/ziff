//! A read-only view of one Git tree. Paths come from Git, including symlinks and gitlinks.
use crate::{
    git::{self, File, Kind, Line},
    motion::ScrollEdge,
    navigation::FileTree,
    search::Index,
    store::Pos,
};
use anyhow::{Context, Result};
use gpui::{FocusHandle, ListAlignment, ListState, ScrollHandle, px};
use gpui_component::VirtualListScrollHandle;
use std::{
    ffi::OsStr,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone)]
pub struct Entry {
    pub path: PathBuf,
    oid: String,
    submodule: bool,
}

impl Entry {
    pub fn name(&self) -> std::borrow::Cow<'_, str> {
        self.path.file_name().unwrap_or_default().to_string_lossy()
    }
    pub fn load(&self, root: &Path) -> Result<Document> {
        if self.submodule {
            return Ok(Document::Message(format!("Submodule at {}", self.oid)));
        }
        let bytes = git::git(root, &["cat-file", "blob", &self.oid])?;
        Ok(Document::from_blob(&self.path, &bytes))
    }
}

impl Document {
    fn from_blob(path: &Path, bytes: &[u8]) -> Self {
        // Git's default text heuristic checks the first 8,000 bytes for a NUL.
        let text = std::str::from_utf8(bytes)
            .ok()
            .filter(|_| !bytes[..bytes.len().min(8000)].contains(&0));
        let Some(text) = text else {
            return Self::Binary;
        };
        let mut file = File {
            path: path.to_owned(),
            before: PathBuf::new(),
            status: ' ',
            versions: String::new(),
            added: 0,
            removed: 0,
            binary: false,
            paired: vec![],
            gaps: vec![],
            compact: None,
            lines: text
                .split('\n')
                .enumerate()
                .map(|(i, text)| Line {
                    text: text.strip_suffix('\r').unwrap_or(text).into(),
                    kind: Kind::Context,
                    new: Some(i + 1),
                    old: None,
                    tokens: Vec::new(),
                    base_tokens: None,
                })
                .collect(),
        };
        crate::syntax::highlight(&mut file);
        let index = Index::new(std::slice::from_ref(&file));
        Self::Text(file, Arc::new(index))
    }
}

pub fn entries(root: &Path, commit: &str) -> Result<Vec<Entry>> {
    let records = git::git(root, &["ls-tree", "--full-tree", "-r", "-z", commit])?;
    records
        .split(|b| *b == 0)
        .filter(|r| !r.is_empty())
        .map(|record| {
            let split = record
                .iter()
                .position(|b| *b == b'\t')
                .context("Missing Git tree path")?;
            let mut header = std::str::from_utf8(&record[..split])?.split_ascii_whitespace();
            let mode = header.next().context("Missing Git tree mode")?;
            let oid = header.nth(1).context("Missing Git tree object")?.to_owned();
            Ok(Entry {
                path: OsStr::from_bytes(&record[split + 1..]).into(),
                oid,
                submodule: mode == "160000",
            })
        })
        .collect()
}

pub enum Document {
    Binary,
    Text(File, Arc<Index>),
    Message(String),
}

#[derive(Default, Clone, Copy)]
pub struct Selection {
    pub range: Option<(Pos, Pos)>,
    pub whole: Option<usize>,
}

pub struct Tab {
    pub path: PathBuf,
    pub document: Option<Document>,
    pub loading: bool,
    pub scroll: ListState,
    pub selection: Selection,
    pub focus: FocusHandle,
}

impl Tab {
    pub fn new(path: PathBuf, focus: FocusHandle) -> Self {
        Self {
            path,
            focus,
            document: None,
            loading: false,
            selection: Default::default(),
            scroll: ListState::new(0, ListAlignment::Top, px(128.)),
        }
    }
}

pub struct Workspace {
    pub enabled: bool,
    pub revision: Option<(PathBuf, String)>,
    pub listing: bool,
    pub generation: u64,
    pub error: Option<String>,
    pub entries: Vec<Entry>,
    pub tree: FileTree,
    pub sidebar: VirtualListScrollHandle,
    pub tree_edge: ScrollEdge,
    pub tabs: Vec<Tab>,
    pub active: Option<usize>,
    pub tab_strip: ScrollHandle,
    pub tab_edges: [ScrollEdge; 2],
    pub reveal_tab: std::cell::Cell<bool>,
    pub diff_selection: Selection,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            enabled: false,
            revision: None,
            listing: false,
            generation: 0,
            error: None,
            entries: Vec::new(),
            tree: Default::default(),
            sidebar: VirtualListScrollHandle::new(),
            tree_edge: Default::default(),
            tabs: Vec::new(),
            active: None,
            tab_strip: ScrollHandle::new(),
            tab_edges: Default::default(),
            reveal_tab: Default::default(),
            diff_selection: Default::default(),
        }
    }
}

impl Workspace {
    pub fn tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active?)
    }
    pub fn tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active?)
    }
    pub fn text(&self) -> Option<&File> {
        match self.tab()?.document.as_ref()? {
            Document::Text(file, _) => Some(file),
            Document::Binary | Document::Message(_) => None,
        }
    }
    pub fn open(&mut self, path: &Path, append: bool, focus: impl FnOnce() -> FocusHandle) {
        let index = if let Some(i) = self.tabs.iter().position(|t| t.path == path) {
            i
        } else {
            let tab = Tab::new(path.to_owned(), focus());
            if let Some(i) = self.active.filter(|_| !append) {
                self.tabs[i] = tab;
                i
            } else {
                self.tabs.push(tab);
                self.tabs.len() - 1
            }
        };
        self.active = Some(index);
        self.reveal_tab.set(true);
    }
    pub fn close(&mut self, index: usize) {
        self.tabs.remove(index);
        self.active = self.active.and_then(|active| {
            (!self.tabs.is_empty()).then(|| {
                if active > index {
                    active - 1
                } else {
                    active.min(self.tabs.len() - 1)
                }
            })
        });
        self.reveal_tab.set(true);
    }
    pub fn accept(&mut self, entries: Vec<Entry>) {
        let active_path = self.tab().map(|t| t.path.clone());
        let paths: std::collections::HashSet<_> = entries.iter().map(|e| &e.path).collect();
        self.tabs.retain(|t| paths.contains(&t.path));
        self.active = active_path
            .and_then(|p| self.tabs.iter().position(|t| t.path == p))
            .or_else(|| {
                self.active
                    .filter(|_| !self.tabs.is_empty())
                    .map(|i| i.min(self.tabs.len() - 1))
            });
        self.tree
            .update_paths(entries.iter().map(|e| e.path.as_path()));
        self.entries = entries;
        self.reveal_tab.set(true);
    }
}
