//! A read-only view of one Git tree. Paths come from Git, including symlinks and gitlinks.
use crate::{
    git::{self, File, Kind, Line},
    motion::ScrollEdge,
    navigation::FileTree,
    search::Index,
    store::Pos,
};
use anyhow::{Context, Result};
use gpui::{FocusHandle, ListAlignment, ListState, px};
use gpui_component::VirtualListScrollHandle;
use std::{
    collections::HashMap,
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

/// The paths and their indices always belong to the same Git listing.
#[derive(Default)]
pub struct Listing {
    entries: Vec<Entry>,
    by_path: HashMap<PathBuf, usize>,
}

impl From<Vec<Entry>> for Listing {
    fn from(entries: Vec<Entry>) -> Self {
        let by_path = entries
            .iter()
            .enumerate()
            .map(|(i, entry)| (entry.path.clone(), i))
            .collect();
        Self { entries, by_path }
    }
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

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct TabId(pub usize);

pub struct TabLoad {
    generation: u64,
    id: TabId,
}

pub struct Tab {
    pub id: TabId,
    pub path: PathBuf,
    pub document: Option<Document>,
    loading: bool,
    pub scroll: ListState,
    pub selection: Selection,
    pub focus: FocusHandle,
}

impl Tab {
    fn new(id: TabId, path: PathBuf, focus: FocusHandle) -> Self {
        Self {
            id,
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
    listing_data: Listing,
    pub tree: FileTree,
    pub sidebar: VirtualListScrollHandle,
    pub tree_edge: ScrollEdge,
    pub tabs: Vec<Tab>,
    pub active: Option<usize>,
    next_tab_id: usize,
    tab_indices: HashMap<TabId, usize>,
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
            listing_data: Listing::default(),
            tree: Default::default(),
            sidebar: VirtualListScrollHandle::new(),
            tree_edge: Default::default(),
            tabs: Vec::new(),
            active: None,
            next_tab_id: 0,
            tab_indices: HashMap::new(),
            diff_selection: Default::default(),
        }
    }
}

impl Workspace {
    pub fn entries(&self) -> &[Entry] {
        &self.listing_data.entries
    }
    fn active_entry_index(&self) -> Option<usize> {
        self.listing_data.by_path.get(&self.tab()?.path).copied()
    }
    pub fn reveal_active_file(&mut self) -> Option<usize> {
        let id = self.active_entry_index()?;
        self.tree.reveal(id, &self.listing_data.entries[id].path)
    }
    pub fn tab_index(&self, id: TabId) -> Option<usize> {
        self.tab_indices.get(&id).copied()
    }
    fn reindex_tabs(&mut self) {
        self.tab_indices.clear();
        self.tab_indices
            .extend(self.tabs.iter().enumerate().map(|(ix, t)| (t.id, ix)));
    }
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
    pub fn activate(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active = Some(index);
        }
    }
    pub fn open_new(&mut self, path: &Path, append: bool, focus: FocusHandle) {
        let id = TabId(self.next_tab_id);
        self.next_tab_id += 1;
        let tab = Tab::new(id, path.to_owned(), focus);
        let index = if let Some(i) = self.active.filter(|_| !append) {
            self.tab_indices.remove(&self.tabs[i].id);
            self.tabs[i] = tab;
            i
        } else {
            self.tabs.push(tab);
            self.tabs.len() - 1
        };
        self.tab_indices.insert(id, index);
        self.activate(index);
    }
    pub fn start_load(&mut self) -> Option<(TabLoad, Entry)> {
        let tab = self.tab()?;
        if self.listing || tab.loading || tab.document.is_some() {
            return None;
        }
        let request = TabLoad {
            generation: self.generation,
            id: tab.id,
        };
        let entry = self.listing_data.entries[self.active_entry_index()?].clone();
        self.tab_mut()?.loading = true;
        Some((request, entry))
    }
    pub fn finish_load(&mut self, request: TabLoad, document: Document) -> Option<usize> {
        if self.generation != request.generation {
            return None;
        }
        let index = self.tab_index(request.id)?;
        let tab = &mut self.tabs[index];
        let offset = tab.scroll.logical_scroll_top();
        tab.scroll.reset(match &document {
            Document::Text(file, _) => file.lines.len(),
            _ => 0,
        });
        tab.scroll.scroll_to(offset);
        tab.document = Some(document);
        tab.loading = false;
        Some(index)
    }
    pub fn close(&mut self, index: usize) {
        self.tabs.remove(index);
        self.reindex_tabs();
        self.active = self.active.and_then(|active| {
            (!self.tabs.is_empty()).then(|| {
                if active > index {
                    active - 1
                } else {
                    active.min(self.tabs.len() - 1)
                }
            })
        });
    }
    pub fn begin_listing(&mut self, revision: (PathBuf, String)) {
        if self
            .revision
            .as_ref()
            .is_some_and(|(root, _)| root != &revision.0)
        {
            self.tabs.clear();
            self.tab_indices.clear();
            self.active = None;
            self.tree = FileTree::default();
        }
        self.generation += 1;
        self.revision = Some(revision);
        self.listing = true;
        self.error = None;
        self.listing_data = Listing::default();
        self.tree.update_paths(std::iter::empty());
        for tab in &mut self.tabs {
            tab.document = None;
            tab.loading = false;
            tab.selection = Default::default();
        }
    }
    pub fn accept(&mut self, listing: Listing) {
        self.listing = false;
        let active = self.tab().map(|t| t.id);
        self.tabs.retain(|t| listing.by_path.contains_key(&t.path));
        self.reindex_tabs();
        self.active = active.and_then(|id| self.tab_index(id)).or_else(|| {
            self.active
                .filter(|_| !self.tabs.is_empty())
                .map(|i| i.min(self.tabs.len() - 1))
        });
        self.tree
            .update_paths(listing.entries.iter().map(|e| e.path.as_path()));
        self.listing_data = listing;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing(paths: &[&str]) -> Listing {
        paths
            .iter()
            .map(|path| Entry {
                path: PathBuf::from(path),
                oid: String::new(),
                submodule: false,
            })
            .collect::<Vec<_>>()
            .into()
    }

    #[gpui::test]
    fn loads_follow_tab_identity_across_replacement_and_close(cx: &mut gpui::TestAppContext) {
        let mut files = Workspace::default();
        files.accept(listing(&["a/same.rs", "b/same.rs", "c.rs"]));
        let focus = || cx.update(|cx| cx.focus_handle());
        files.open_new(Path::new("a/same.rs"), true, focus());
        let (first, _) = files.start_load().unwrap();
        files.open_new(Path::new("b/same.rs"), true, focus());
        let (second, entry) = files.start_load().unwrap();
        assert_eq!(entry.path, Path::new("b/same.rs"));

        files.activate(0);
        assert_eq!(files.tab().unwrap().id, first.id);
        files.open_new(Path::new("c.rs"), false, focus());
        assert_eq!(files.tabs.len(), 2);
        assert_eq!(files.tab_index(first.id), None);
        assert_eq!(files.finish_load(first, Document::Binary), None);
        let (replaced, _) = files.start_load().unwrap();
        files.close(0);
        assert_eq!(files.active, Some(0));
        assert_eq!(files.tab_index(second.id), Some(0));
        assert_eq!(files.finish_load(second, Document::Binary), Some(0));

        files.open_new(Path::new("c.rs"), true, focus());
        assert_ne!(files.tab().unwrap().id, replaced.id);
        assert_eq!(files.finish_load(replaced, Document::Binary), None);
        assert!(files.tab().unwrap().document.is_none());
    }

    #[gpui::test]
    fn revision_reindexes_surviving_tabs_and_rejects_old_loads(cx: &mut gpui::TestAppContext) {
        let mut files = Workspace::default();
        files.begin_listing(("repo".into(), "old".into()));
        files.accept(listing(&["a/same.rs", "b/same.rs"]));
        for path in ["a/same.rs", "b/same.rs"] {
            files.open_new(Path::new(path), true, cx.update(|cx| cx.focus_handle()));
        }
        let (old, _) = files.start_load().unwrap();
        files.begin_listing(("repo".into(), "new".into()));
        assert!(files.start_load().is_none());
        files.accept(listing(&["b/same.rs", "c.rs"]));
        assert_eq!(files.active, Some(0));
        assert_eq!(files.tabs.len(), 1);
        let (current, entry) = files.start_load().unwrap();
        assert_eq!(old.id, current.id);
        assert_eq!(entry.path, Path::new("b/same.rs"));
        assert_eq!(files.finish_load(old, Document::Binary), None);
        assert!(files.tab().unwrap().loading);
        assert_eq!(files.finish_load(current, Document::Binary), Some(0));

        files.begin_listing(("another-repo".into(), "new".into()));
        assert!(files.tabs.is_empty());
        assert!(files.active.is_none());
    }
}
