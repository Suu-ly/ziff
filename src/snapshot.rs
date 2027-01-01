//! A read-only view of one Git tree. Paths come from Git, including symlinks and gitlinks.
use crate::{
    git::{self, File, Kind, Line},
    image_preview::Blob,
    motion::ScrollEdge,
    navigation::{FileTree, PreparedTree},
    position::TextAnchor,
    search::Index,
    store::Pos,
};
use anyhow::{Context, Result};
use gpui::{FocusHandle, ListAlignment, ListOffset, ListState, px};
use gpui_component::VirtualListScrollHandle;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    ffi::OsStr,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, Weak},
};

pub const FIRST_FRAME_BUDGET: std::time::Duration = std::time::Duration::from_millis(16);

#[derive(Clone)]
pub struct Entry {
    pub path: PathBuf,
    pub(crate) oid: String,
    kind: EntryKind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EntryKind {
    Regular,
    Link,
    Submodule,
}

// One thread-safe object database per reviewed tree reuses libgit2's pack
// indexes across file opens. Resolve through commondir for linked worktrees.
#[derive(Default)]
struct BlobStore(OnceLock<Option<git2::Odb<'static>>>);

impl BlobStore {
    fn get(&self, root: &Path) -> Option<&git2::Odb<'static>> {
        self.0
            .get_or_init(|| {
                let repo = git2::Repository::open(root).ok()?;
                let db = git2::Odb::new().ok()?;
                db.add_disk_alternate(repo.commondir().join("objects").to_str()?)
                    .ok()?;
                Some(db)
            })
            .as_ref()
    }
}

impl Entry {
    pub(crate) fn regular_oid(&self) -> Option<&str> {
        (self.kind == EntryKind::Regular).then_some(&self.oid)
    }

    pub(crate) fn image(&self) -> Option<Blob> {
        if self.kind != EntryKind::Regular {
            return None;
        }
        Blob::regular(&self.path, &self.oid)
    }

    pub fn name(&self) -> std::borrow::Cow<'_, str> {
        self.path.file_name().unwrap_or_default().to_string_lossy()
    }
    #[cfg(test)]
    pub fn load(&self, root: &Path) -> Result<Document> {
        let doc = self.read(root, &BlobStore::default())?;
        doc.highlight();
        Ok(doc)
    }

    // Keep the blob borrowed while splitting the source into lines. A fallback
    // lets Git handle object stores or object formats unsupported by libgit2.
    fn with_blob<T>(
        &self,
        root: &Path,
        store: &BlobStore,
        consume: impl FnOnce(&[u8]) -> T,
    ) -> Result<T> {
        if let Ok(id) = git2::Oid::from_str(&self.oid)
            && let Some(db) = store.get(root)
            && let Ok(blob) = db.read(id)
            && blob.kind() == git2::ObjectType::Blob
        {
            return Ok(consume(blob.data()));
        }
        let bytes = git::git(root, &["cat-file", "blob", &self.oid])?;
        Ok(consume(&bytes))
    }
    fn read(&self, root: &Path, store: &BlobStore) -> Result<Document> {
        if self.kind == EntryKind::Submodule {
            return Ok(Document::Message(format!("Submodule at {}", self.oid)));
        }
        // The shared preview cache owns the only read of a raster blob.
        if self.image().is_some_and(|blob| !blob.svg()) {
            return Ok(Document::Binary);
        }
        self.with_blob(root, store, |bytes| Document::from_blob(self, bytes))
    }
}

impl Document {
    fn from_blob(entry: &Entry, bytes: &[u8]) -> Self {
        // Git's default text heuristic checks the first 8,000 bytes for a NUL.
        let text = std::str::from_utf8(bytes)
            .ok()
            .filter(|_| !bytes[..bytes.len().min(8000)].contains(&0));
        let Some(text) = text else {
            return Self::Binary;
        };
        let block = crate::search::Block::source(text);
        let file = File {
            path: entry.path.clone(),
            before: PathBuf::new(),
            status: ' ',
            versions: String::new(),
            added: 0,
            removed: 0,
            binary: false,
            paired: vec![],
            gaps: vec![],
            compact: None,
            max_line_number: block.rows.len(),
            lines: (0..block.rows.len())
                .map(|i| Line {
                    text: git::LineText::slice(block.text.clone(), block.range(i)),
                    has_newline: i + 1 < block.rows.len(),
                    kind: Kind::Context,
                    new: Some(i + 1),
                    old: None,
                    tokens: Vec::new(),
                    #[cfg(test)]
                    base_tokens: None,
                })
                .collect(),
        };
        let data = SourceData {
            index: Arc::new(Index(vec![[Vec::new(), vec![block]]])),
            oid: entry.oid.clone(),
            tokens: OnceLock::new(),
        };
        Self::Text(Arc::new(file), Arc::new(data))
    }

    pub fn needs_highlight(&self) -> bool {
        matches!(self, Self::Text(_, data) if data.tokens.get().is_none())
    }

    // Only background workers initialize this cell. Readers never wait on it.
    #[cfg(test)]
    pub fn highlight(&self) {
        self.highlight_with(&Default::default());
    }

    pub fn highlight_with(&self, cache: &crate::syntax::SharedCache) {
        if let Self::Text(file, data) = self {
            data.tokens.get_or_init(|| {
                crate::syntax::highlight_block(
                    &file.path,
                    &data.index.0[0][1][0],
                    Some(&data.oid),
                    cache,
                )
                .unwrap_or_default()
            });
        }
    }
}

pub struct SourceData {
    pub index: Arc<Index>,
    oid: String,
    tokens: OnceLock<crate::syntax::TokenTable>,
}

impl SourceData {
    pub fn tokens(&self, line: usize) -> &[(std::ops::Range<usize>, usize)] {
        self.tokens
            .get()
            .and_then(|table| table.tokens.get(line))
            .map_or(&[], Vec::as_slice)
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
                kind: match mode {
                    "160000" => EntryKind::Submodule,
                    "100644" | "100755" => EntryKind::Regular,
                    _ => EntryKind::Link,
                },
            })
        })
        .collect()
}

// Requesting an index is cheap on the UI thread. Only background workers call
// load, sharing one Git read even if Files opens while a hover is preparing.
#[derive(Clone, Default)]
pub struct ListingRequest {
    revision: (PathBuf, String),
    expanded: Arc<HashSet<PathBuf>>,
    result: Arc<OnceLock<Result<Arc<Listing>, String>>>,
}

impl ListingRequest {
    pub(crate) fn revision(&self) -> &(PathBuf, String) {
        &self.revision
    }

    pub(crate) fn ready(&self) -> Option<&Listing> {
        self.result.get()?.as_ref().ok().map(Arc::as_ref)
    }

    pub(crate) fn shared_entries(&self) -> Result<Arc<[Entry]>, String> {
        self.load().map(|listing| listing.entries.clone())
    }

    pub fn load(&self) -> Result<Arc<Listing>, String> {
        self.result
            .get_or_init(|| {
                entries(&self.revision.0, &self.revision.1)
                    .map(|entries| Arc::new(Listing::prepare(entries, &self.expanded)))
                    .map_err(|err| err.to_string())
            })
            .clone()
    }
}

/// The paths and their indices always belong to the same Git listing.
#[derive(Default)]
pub struct Listing {
    entries: Arc<[Entry]>,
    by_path: HashMap<PathBuf, usize>,
    // A definition and Files can both finish the same request. Only the
    // first installation transfers the tree into the mutable sidebar.
    tree: Mutex<Option<PreparedTree>>,
    requests: Mutex<HashMap<usize, Weak<OnceLock<Document>>>>,
    store: Arc<BlobStore>,
}

impl Listing {
    fn prepare(entries: Vec<Entry>, expanded: &HashSet<PathBuf>) -> Self {
        let tree =
            PreparedTree::from_paths(entries.iter().map(|entry| entry.path.as_path()), expanded);
        let by_path = entries
            .iter()
            .enumerate()
            .map(|(i, entry)| (entry.path.clone(), i))
            .collect();
        Self {
            entries: entries.into(),
            by_path,
            tree: Mutex::new(Some(tree)),
            ..Default::default()
        }
    }

    pub fn entry(&self, path: &Path) -> Option<&Entry> {
        self.entries.get(*self.by_path.get(path)?)
    }

    // The listing belongs to a single repository and revision. Hold its lock
    // only while finding the shared cell, never while reading or parsing.
    pub fn request(&self, path: &Path) -> Option<DocumentRequest> {
        let i = *self.by_path.get(path)?;
        let mut requests = self.requests.lock().unwrap();
        requests.retain(|_, slot| slot.strong_count() > 0);
        let slot = requests.entry(i).or_default();
        let result = slot.upgrade().unwrap_or_else(|| {
            let result = Arc::new(OnceLock::new());
            *slot = Arc::downgrade(&result);
            result
        });
        Some(DocumentRequest {
            store: self.store.clone(),
            entry: self.entries[i].clone(),
            result,
        })
    }
}

#[derive(Clone)]
pub enum Document {
    Binary,
    Text(Arc<File>, Arc<SourceData>),
    Message(String),
    Error(String),
}

#[derive(Default, Clone, Copy)]
pub struct Selection {
    pub range: Option<(Pos, Pos)>,
    pub whole: Option<usize>,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct TabId(pub usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub(crate) enum TabDirection {
    Forward,
    Backward,
}

impl TabDirection {
    pub fn step(self, current: usize, count: usize) -> usize {
        match self {
            Self::Forward => (current + 1) % count,
            Self::Backward => (current + count - 1) % count,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OpenMode {
    Preview,
    Permanent,
}

// A definition can point to a tab that Files is still loading. Share the
// background read, highlighted file and search index for the lifetime of that load.
#[derive(Clone)]
pub struct DocumentRequest {
    store: Arc<BlobStore>,
    entry: Entry,
    result: Arc<OnceLock<Document>>,
}

impl DocumentRequest {
    pub fn read(&self, root: &Path) -> Document {
        self.result
            .get_or_init(|| {
                self.entry
                    .read(root, &self.store)
                    .unwrap_or_else(|e| Document::Error(format!("Could not read file: {e}")))
            })
            .clone()
    }
}

#[derive(Clone, Copy)]
pub struct TabLoad {
    generation: u64,
    id: TabId,
    restored_line: Option<usize>,
}

pub(crate) struct TabPosition {
    oid: String,
    anchor: TextAnchor,
}

impl TabLoad {
    pub(crate) fn relocate(mut self, position: Option<TabPosition>, doc: &Document) -> Self {
        if let Some(position) = position
            && let Document::Text(file, data) = doc
            && data.oid != position.oid
        {
            self.restored_line = position.anchor.locate(file, &data.index.0[0], || true);
        }
        self
    }
}

const CLOSED_TAB_LIMIT: usize = 50;

pub(crate) struct ClosedTab {
    path: PathBuf,
    index: usize,
    offset: ListOffset,
    selection: Selection,
    show_text: bool,
}

pub struct Tab {
    pub id: TabId,
    pub path: PathBuf,
    pub image: Option<Blob>,
    pub show_text: bool,
    pub document: Option<Document>,
    loading: Option<DocumentRequest>,
    pub scroll: ListState,
    pending_scroll: Option<ListOffset>,
    pub(crate) position: Option<TabPosition>,
    pub selection: Selection,
    pub focus: FocusHandle,
}

impl Tab {
    pub(crate) fn can_open_in_editor(&self) -> bool {
        matches!(self.document, Some(Document::Text(..) | Document::Binary))
    }

    pub fn text(&self) -> Option<&File> {
        if self.preview().is_some() {
            return None;
        }
        match self.document.as_ref()? {
            Document::Text(file, _) => Some(file),
            Document::Binary | Document::Message(_) | Document::Error(_) => None,
        }
    }
    pub fn tokens(&self, line: usize) -> &[(std::ops::Range<usize>, usize)] {
        match &self.document {
            Some(Document::Text(_, data)) => data.tokens(line),
            _ => &[],
        }
    }
    pub fn preview(&self) -> Option<Blob> {
        self.image.filter(|blob| !blob.svg() || !self.show_text)
    }

    pub fn set_document(&mut self, document: Document) {
        let offset = self
            .pending_scroll
            .take()
            .unwrap_or_else(|| self.scroll.logical_scroll_top());
        self.scroll.reset(match &document {
            Document::Text(file, _) => file.lines.len(),
            _ => 0,
        });
        self.scroll.scroll_to(offset);
        self.document = Some(document);
        self.loading = None;
    }

    fn new(id: TabId, entry: &Entry, focus: FocusHandle) -> Self {
        Self {
            id,
            path: entry.path.clone(),
            image: entry.image(),
            show_text: false,
            focus,
            document: None,
            loading: None,
            selection: Default::default(),
            pending_scroll: None,
            position: None,
            scroll: ListState::new(0, ListAlignment::Top, px(128.)),
        }
    }
}

#[derive(Default)]
pub struct TabChanges {
    pub headers_changed: bool,
    pub active_renamed: bool,
}

pub struct Workspace {
    pub enabled: bool,
    // Keep tabs across changes of the private object directory for this checkout.
    repository: PathBuf,
    pub revision: Option<(PathBuf, String)>,
    pub listing: bool,
    listing_new_root: bool,
    pub generation: u64,
    pub error: Option<String>,
    listing_data: Arc<Listing>,
    request: ListingRequest,
    pub tree: FileTree,
    pub sidebar: VirtualListScrollHandle,
    pub tree_edge: ScrollEdge,
    pub tabs: Vec<Tab>,
    // Most recent first. The active tab moves through this fixed order until Ctrl is released.
    recent: Vec<TabId>,
    cycling: bool,
    closed: VecDeque<ClosedTab>,
    moved_tab: Option<(PathBuf, PathBuf)>,
    pub active: Option<usize>,
    pub preview_tab: Option<TabId>,
    next_tab_id: usize,
    tab_indices: HashMap<TabId, usize>,
    tab_paths: HashMap<PathBuf, TabId>,
    pub diff_selection: Selection,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            enabled: false,
            repository: Default::default(),
            revision: None,
            listing: false,
            listing_new_root: false,
            generation: 0,
            error: None,
            listing_data: Default::default(),
            request: Default::default(),
            tree: Default::default(),
            sidebar: VirtualListScrollHandle::new(),
            tree_edge: Default::default(),
            tabs: Vec::new(),
            recent: Vec::new(),
            cycling: false,
            closed: VecDeque::new(),
            moved_tab: None,
            active: None,
            preview_tab: None,
            next_tab_id: 0,
            tab_indices: HashMap::new(),
            tab_paths: HashMap::new(),
            diff_selection: Default::default(),
        }
    }
}

impl Workspace {
    /// Keep load and tab IDs distinct from work still finishing in the old checkout.
    pub fn next_repository(&self) -> Self {
        Self {
            generation: self.generation,
            next_tab_id: self.next_tab_id,
            ..Self::default()
        }
    }

    pub fn opening_repository(&self) -> bool {
        self.listing && self.listing_new_root
    }

    pub fn entry(&self, path: &Path) -> Option<&Entry> {
        self.listing_data.entry(path)
    }
    pub fn shared_entries(&self) -> Arc<[Entry]> {
        self.listing_data.entries.clone()
    }
    pub fn entries(&self) -> &[Entry] {
        &self.listing_data.entries
    }
    fn active_entry_index(&self) -> Option<usize> {
        self.listing_data.by_path.get(&self.tab()?.path).copied()
    }
    pub fn reveal_active_file(&mut self) {
        if let Some(id) = self.active_entry_index() {
            self.tree.reveal(id, &self.listing_data.entries[id].path);
        } else {
            self.tree.follow(None);
        }
    }
    pub fn tab_index(&self, id: TabId) -> Option<usize> {
        self.tab_indices.get(&id).copied()
    }
    pub fn tab_for_path(&self, path: &Path) -> Option<usize> {
        self.tab_index(*self.tab_paths.get(path)?)
    }
    fn reindex_tabs(&mut self) {
        self.tab_indices.clear();
        self.tab_indices
            .extend(self.tabs.iter().enumerate().map(|(ix, t)| (t.id, ix)));
        self.preview_tab = self
            .preview_tab
            .filter(|id| self.tab_indices.contains_key(id));
        self.tab_paths
            .retain(|_, id| self.tab_indices.contains_key(id));
        self.recent.retain(|id| self.tab_indices.contains_key(id));
    }
    pub fn tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active?)
    }
    pub fn tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active?)
    }
    pub fn text(&self) -> Option<&File> {
        self.tab()?.text()
    }
    pub(crate) fn highlight_table(&self) -> Option<&crate::syntax::HighlightTable> {
        match self.tab()?.document.as_ref()? {
            Document::Text(_, data) => data.tokens.get().map(AsRef::as_ref),
            _ => None,
        }
    }
    pub fn tokens(&self, line: usize) -> &[(std::ops::Range<usize>, usize)] {
        self.tab().map_or(&[], |tab| tab.tokens(line))
    }
    pub fn activate(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active = Some(index);
            self.record_visit();
        }
    }
    fn record_visit(&mut self) {
        self.cycling = false;
        if let Some(id) = self.tab().map(|tab| tab.id)
            && self.recent.first() != Some(&id)
        {
            self.recent.retain(|&other| other != id);
            self.recent.insert(0, id);
        }
    }
    pub fn cycling_tabs(&self) -> bool {
        self.cycling
    }
    pub fn cycle_recent(&mut self, direction: TabDirection) {
        let Some(tab) = self.tab() else { return };
        let Some(current) = self.recent.iter().position(|&id| id == tab.id) else {
            return;
        };
        let next = direction.step(current, self.recent.len());
        self.active = self.tab_index(self.recent[next]);
        self.cycling = true;
    }
    pub fn finish_cycle(&mut self) -> bool {
        if !self.cycling {
            return false;
        }
        self.record_visit();
        true
    }
    pub fn promote(&mut self, id: TabId) -> bool {
        if self.preview_tab != Some(id) {
            return false;
        }
        self.preview_tab = None;
        true
    }

    /// Return the ID displaced from the preview slot for image player cleanup.
    pub fn open_new(&mut self, path: &Path, mode: OpenMode, focus: FocusHandle) -> Option<TabId> {
        if let Some(i) = self.tab_for_path(path) {
            if mode == OpenMode::Permanent {
                self.promote(self.tabs[i].id);
            }
            self.activate(i);
            return None;
        }
        self.closed.retain(|tab| tab.path != path);
        let id = TabId(self.next_tab_id);
        self.next_tab_id += 1;
        let tab = Tab::new(id, self.entry(path)?, focus);
        let replaced = match mode {
            OpenMode::Preview => self.preview_tab.replace(id),
            OpenMode::Permanent => None,
        };
        let index = if let Some(i) = replaced.and_then(|id| self.tab_index(id)) {
            self.recent.retain(|&id| id != self.tabs[i].id);
            self.tab_indices.remove(&self.tabs[i].id);
            self.tab_paths.remove(&self.tabs[i].path);
            self.tabs[i] = tab;
            i
        } else {
            self.tabs.push(tab);
            self.tabs.len() - 1
        };
        self.tab_indices.insert(id, index);
        self.tab_paths.insert(path.to_owned(), id);
        self.activate(index);
        replaced
    }
    pub(crate) fn capture_positions(&mut self, moved: Option<&(PathBuf, PathBuf)>) {
        self.moved_tab = moved.cloned();
        for tab in &mut self.tabs {
            let Some(Document::Text(file, data)) = &tab.document else {
                continue;
            };
            let offset = tab.scroll.logical_scroll_top();
            tab.pending_scroll = Some(offset);
            tab.position =
                TextAnchor::capture(file, &data.index.0[0], offset.item_ix).map(|anchor| {
                    TabPosition {
                        oid: data.oid.clone(),
                        anchor,
                    }
                });
        }
    }

    pub fn request_document(&self, path: &Path) -> Option<DocumentRequest> {
        self.listing_data.request(path)
    }

    pub fn start_load(&mut self) -> Option<(TabLoad, DocumentRequest)> {
        let tab = self.tab()?;
        if self.listing || tab.loading.is_some() || tab.document.is_some() {
            return None;
        }
        let request = TabLoad {
            generation: self.generation,
            id: tab.id,
            restored_line: None,
        };
        let document = self.request_document(&tab.path)?;
        self.tab_mut()?.loading = Some(document.clone());
        Some((request, document))
    }
    pub fn finish_load(&mut self, request: TabLoad, document: Document) -> Option<usize> {
        if self.generation != request.generation {
            return None;
        }
        let index = self.tab_index(request.id)?;
        let tab = &mut self.tabs[index];
        tab.loading.as_ref()?;
        if let Some(line) = request.restored_line
            && let Some(offset) = &mut tab.pending_scroll
        {
            offset.item_ix = line;
        }
        tab.set_document(document);
        Some(index)
    }
    pub fn active_load(&self, request: TabLoad) -> bool {
        self.enabled
            && self.generation == request.generation
            && self.tab().is_some_and(|t| t.id == request.id)
    }
    pub(crate) fn take_closed_tab(&mut self) -> Option<ClosedTab> {
        if self.listing || self.error.is_some() {
            return None;
        }
        while let Some(tab) = self.closed.pop_back() {
            if self.entry(&tab.path).is_some() && self.tab_for_path(&tab.path).is_none() {
                return Some(tab);
            }
        }
        None
    }

    pub(crate) fn reopen(&mut self, closed: ClosedTab, focus: FocusHandle) {
        // A fresh ID prevents late reads for the old tab from populating this one.
        self.open_new(&closed.path, OpenMode::Permanent, focus);
        let index = closed.index.min(self.tabs.len() - 1);
        self.tabs[index..].rotate_right(1);
        self.reindex_tabs();
        self.activate(index);
        let tab = &mut self.tabs[index];
        tab.selection = closed.selection;
        tab.show_text = closed.show_text;
        // A list with no loaded rows would clamp the offset to zero.
        tab.pending_scroll = Some(closed.offset);
    }

    pub fn close_matching(&mut self, closes: impl Fn(TabId) -> bool) {
        let closed_active = self.tab().is_some_and(|tab| closes(tab.id));
        // Reopening pops the leftmost closed tab first, restoring original positions.
        for index in (0..self.tabs.len()).rev() {
            if closes(self.tabs[index].id) {
                self.remove_tab(index);
            }
        }
        self.reindex_tabs();
        if closed_active {
            self.record_visit();
        }
    }

    fn remove_tab(&mut self, index: usize) {
        let tab = self.tabs.remove(index);
        if self.closed.len() == CLOSED_TAB_LIMIT {
            self.closed.pop_front();
        }
        self.closed.push_back(ClosedTab {
            path: tab.path,
            index,
            offset: tab
                .pending_scroll
                .unwrap_or_else(|| tab.scroll.logical_scroll_top()),
            selection: tab.selection,
            show_text: tab.show_text,
        });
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

    pub fn request_listing(&mut self, revision: &(PathBuf, String)) -> ListingRequest {
        if &self.request.revision != revision
            || self.request.result.get().is_some_and(Result::is_err)
        {
            self.request = ListingRequest {
                revision: revision.clone(),
                expanded: if self
                    .revision
                    .as_ref()
                    .is_some_and(|(root, _)| root == &revision.0)
                {
                    self.tree.expanded_folders()
                } else {
                    Default::default()
                },
                ..Default::default()
            };
        }
        self.request.clone()
    }

    #[cfg(test)]
    fn begin_listing(&mut self, revision: (PathBuf, String)) -> impl Send + use<> {
        self.begin_listing_in(&revision.0.clone(), revision)
    }

    // GPU handles stay here. The old file buffers and tree can be reclaimed off-thread.
    pub fn begin_listing_in(
        &mut self,
        repository: &Path,
        revision: (PathBuf, String),
    ) -> impl Send + use<> {
        self.finish_cycle();
        if self.revision.as_ref() != Some(&revision) {
            self.closed.clear();
        }
        self.listing_new_root = self.revision.is_none() || self.repository != repository;
        self.repository = repository.to_owned();
        let old_tree = self.tree.take_contents();
        let old_listing = std::mem::take(&mut self.listing_data);
        let old_request =
            (self.request.revision != revision).then(|| std::mem::take(&mut self.request));
        let documents: Vec<_> = self
            .tabs
            .iter_mut()
            .filter_map(|tab| tab.document.take())
            .collect();
        if self.revision.is_some() && self.listing_new_root {
            self.tabs.clear();
            self.recent.clear();
            self.preview_tab = None;
            self.tab_indices.clear();
            self.tab_paths.clear();
            self.active = None;
            self.tree = FileTree::default();
        }
        self.generation += 1;
        self.revision = Some(revision);
        self.listing = true;
        self.error = None;
        self.tree.install(PreparedTree::default());
        for tab in &mut self.tabs {
            tab.image = None;
            tab.loading = None;
            tab.selection = Default::default();
        }
        (old_tree, old_listing, old_request, documents)
    }
    fn follow_move(&mut self, listing: &Listing) -> Option<TabId> {
        let (from, to) = self.moved_tab.take()?;
        if listing.entry(&from).is_some()
            || listing.entry(&to).is_none()
            || self.tab_paths.contains_key(&to)
        {
            return None;
        }
        let index = self.tab_for_path(&from)?;
        let tab = &mut self.tabs[index];
        self.tab_paths.remove(&from);
        self.tab_paths.insert(to.clone(), tab.id);
        tab.path = to;
        Some(tab.id)
    }

    pub fn accept(&mut self, listing: impl Into<Arc<Listing>>) -> TabChanges {
        let listing = listing.into();
        let Some(tree) = listing.tree.lock().unwrap().take() else {
            return TabChanges::default();
        };
        let moved = self.follow_move(&listing);
        let count = self.tabs.len();
        self.listing = false;
        self.error = None;
        let active = self.tab().map(|t| t.id);
        self.tabs.retain(|t| listing.by_path.contains_key(&t.path));
        for tab in &mut self.tabs {
            tab.image = listing.entry(&tab.path).and_then(Entry::image);
        }
        self.reindex_tabs();
        self.active = active.and_then(|id| self.tab_index(id)).or_else(|| {
            self.active
                .filter(|_| !self.tabs.is_empty())
                .map(|i| i.min(self.tabs.len() - 1))
        });
        self.record_visit();
        self.tree.install(tree);
        self.listing_data = listing;
        TabChanges {
            headers_changed: moved.is_some() || self.tabs.len() != count,
            active_renamed: moved.is_some() && moved == active,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing(paths: &[&str]) -> Listing {
        let entries = paths
            .iter()
            .map(|path| Entry {
                path: PathBuf::from(path),
                oid: String::new(),
                kind: EntryKind::Regular,
            })
            .collect();
        Listing::prepare(entries, &Default::default())
    }

    #[gpui::test]
    fn preview_identity_survives_promotion_during_load_and_revision_changes(
        cx: &mut gpui::TestAppContext,
    ) {
        let focus = || cx.update(|cx| cx.focus_handle());
        let mut files = Workspace::default();
        files.begin_listing(("repo".into(), "one".into()));
        files.accept(listing(&["a", "b", "c"]));
        files.open_new(Path::new("a"), OpenMode::Preview, focus());
        let (loading, _) = files.start_load().unwrap();
        files.open_new(Path::new("a"), OpenMode::Permanent, focus());
        assert_eq!(files.preview_tab, None);
        assert_eq!(files.finish_load(loading, Document::Binary), Some(0));
        files.open_new(Path::new("b"), OpenMode::Preview, focus());
        files.activate(0);
        files.open_new(Path::new("c"), OpenMode::Preview, focus());
        assert_eq!(files.tabs.len(), 2);
        assert_eq!(files.tabs[0].id, loading.id);
        let id = files.tabs[1].id;
        assert_eq!(files.recent, [id, loading.id]);
        files.begin_listing(("repo".into(), "two".into()));
        files.accept(listing(&["c"]));
        assert_eq!(files.preview_tab, Some(id));
        assert_eq!(files.recent, [id]);
        assert_eq!(files.tab_index(id), Some(0));
        files.begin_listing(("repo".into(), "three".into()));
        files.accept(listing(&["a"]));
        assert!(files.preview_tab.is_none());
        files.open_new(Path::new("a"), OpenMode::Preview, focus());
        files.begin_listing(("other".into(), "one".into()));
        assert!(files.preview_tab.is_none());
        assert!(files.recent.is_empty());
    }

    #[gpui::test]
    fn loads_follow_tab_identity_across_replacement_and_close(cx: &mut gpui::TestAppContext) {
        let mut files = Workspace::default();
        files.accept(listing(&["a/same.rs", "b/same.rs", "c.rs"]));
        let focus = || cx.update(|cx| cx.focus_handle());
        files.open_new(Path::new("a/same.rs"), OpenMode::Preview, focus());
        let (first, _) = files.start_load().unwrap();
        files.open_new(Path::new("b/same.rs"), OpenMode::Permanent, focus());
        let (second, entry) = files.start_load().unwrap();
        let for_definition = files.request_document(Path::new("b/same.rs")).unwrap();
        assert!(Arc::ptr_eq(&entry.result, &for_definition.result));
        assert_eq!(entry.entry.path, Path::new("b/same.rs"));

        files.activate(0);
        assert_eq!(files.tab().unwrap().id, first.id);
        files.open_new(Path::new("c.rs"), OpenMode::Preview, focus());
        assert_eq!(files.tabs.len(), 2);
        assert_eq!(files.tab_for_path(Path::new("a/same.rs")), None);
        assert_eq!(files.tab_for_path(Path::new("c.rs")), Some(0));
        assert_eq!(files.tab_index(first.id), None);
        assert_eq!(files.finish_load(first, Document::Binary), None);
        let (replaced, _) = files.start_load().unwrap();
        files.close_matching(|id| id == replaced.id);
        assert_eq!(files.active, Some(0));
        assert_eq!(files.tab_index(second.id), Some(0));
        assert_eq!(files.tab_for_path(Path::new("b/same.rs")), Some(0));
        assert_eq!(files.tab_for_path(Path::new("c.rs")), None);
        assert_eq!(files.finish_load(second, Document::Binary), Some(0));

        let closed = files.take_closed_tab().unwrap();
        files.reopen(closed, focus());
        assert_ne!(files.tab().unwrap().id, replaced.id);
        assert_eq!(files.finish_load(replaced, Document::Binary), None);
        assert!(files.tab().unwrap().document.is_none());
    }

    #[gpui::test]
    fn closed_tab_history_is_bounded_and_revision_local(cx: &mut gpui::TestAppContext) {
        let mut files = Workspace::default();
        files.begin_listing(("repo".into(), "a".into()));
        let names: Vec<_> = (0..55).map(|i| i.to_string()).collect();
        files.accept(listing(
            &names.iter().map(String::as_str).collect::<Vec<_>>(),
        ));
        let focus = || cx.update(|cx| cx.focus_handle());
        for name in &names {
            files.open_new(Path::new(name), OpenMode::Preview, focus());
            files.close_matching(|_| true);
        }
        assert_eq!(files.closed.len(), 50);
        assert_eq!(files.closed.front().unwrap().path, Path::new("5"));
        files.open_new(Path::new("54"), OpenMode::Permanent, focus());
        assert_eq!(files.take_closed_tab().unwrap().path, Path::new("53"));
        files.begin_listing(("repo".into(), "b".into()));
        assert!(files.closed.is_empty());
    }

    #[gpui::test]
    fn revision_reindexes_surviving_tabs_and_rejects_old_loads(cx: &mut gpui::TestAppContext) {
        let mut files = Workspace::default();
        files.begin_listing(("repo".into(), "old".into()));
        files.accept(listing(&["a/same.rs", "b/same.rs"]));
        for path in ["a/same.rs", "b/same.rs"] {
            files.open_new(
                Path::new(path),
                OpenMode::Permanent,
                cx.update(|cx| cx.focus_handle()),
            );
        }
        let (old, prior) = files.start_load().unwrap();
        files.begin_listing(("repo".into(), "new".into()));
        assert!(files.start_load().is_none());
        files.accept(listing(&["b/same.rs", "c.rs"]));
        assert_eq!(files.active, Some(0));
        assert_eq!(files.tabs.len(), 1);
        let path = Path::new("b/same.rs");
        assert_eq!(files.tab_for_path(Path::new("a/same.rs")), None);
        assert_eq!(files.tab_for_path(path), Some(0));
        let prefetched = files.request_document(path).unwrap();
        assert!(!Arc::ptr_eq(&prior.result, &prefetched.result));
        let (current, entry) = files.start_load().unwrap();
        assert!(Arc::ptr_eq(&entry.result, &prefetched.result));
        assert_eq!(old.id, current.id);
        assert_eq!(entry.entry.path, Path::new("b/same.rs"));
        assert_eq!(files.finish_load(old, Document::Binary), None);
        assert!(files.tab().unwrap().loading.is_some());
        assert_eq!(files.finish_load(current, Document::Binary), Some(0));
        let weak = Arc::downgrade(&entry.result);
        drop(entry);
        drop(prefetched);
        assert!(weak.upgrade().is_none());

        files.begin_listing(("another-repo".into(), "new".into()));
        assert!(files.tabs.is_empty());
        assert!(files.active.is_none());
    }
}
