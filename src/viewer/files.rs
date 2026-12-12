use super::*;
use crate::interface::file_tabs::TabEvent;
use crate::shortcuts::FileTabCommand;
use crate::snapshot::{self, Document, Selection};
use std::path::Path;

impl Viewer {
    pub fn displayed_tree(&self) -> &FileTree {
        if self.files.enabled {
            &self.files.tree
        } else {
            &self.tree
        }
    }
    pub fn tree_scroll(&self) -> &VirtualListScrollHandle {
        if self.files.enabled {
            &self.files.sidebar
        } else {
            &self.sidebar_scroll
        }
    }
    pub fn code_file(&self, id: usize) -> &git::File {
        if self.files.enabled {
            self.files.text().expect("loaded tab")
        } else {
            &self.review.files[id]
        }
    }
    pub(crate) fn active_tab_editor_target(&self) -> Option<crate::editor::EditorTarget> {
        let tab = self.files.tab()?;
        let line = match tab.document.as_ref()? {
            Document::Text(file, _) => self
                .selection
                .and_then(|(start, _)| file.lines.get(start.line)?.new)
                .unwrap_or(1),
            Document::Binary => 1,
            Document::Message(_) => return None,
        };
        Some(crate::editor::EditorTarget::source_file(
            &self.review,
            &tab.path,
            line,
        ))
    }
    pub fn document_scroll(&self) -> &ListState {
        self.files
            .tab()
            .filter(|_| self.files.enabled)
            .map_or(&self.scroll, |t| &t.scroll)
    }
    pub fn selectable_file(&self) -> Option<usize> {
        if self.files.enabled {
            self.files.text().map(|_| 0)
        } else {
            self.active_file.or_else(|| self.shown.first().copied())
        }
    }
    fn stash_selection(&mut self) {
        let selection = Selection {
            range: self.selection.take(),
            whole: self.selected_diff.take(),
        };
        if !self.files.enabled {
            self.files.diff_selection = selection;
        } else if let Some(t) = self.files.tab_mut() {
            t.selection = selection;
        }
        self.selection_drag = None;
        self.selection_point.set(None);
    }
    fn restore_selection(&mut self) {
        let s = if self.files.enabled {
            self.files.tab().map(|t| t.selection).unwrap_or_default()
        } else {
            self.files.diff_selection
        };
        self.selection = s.range;
        self.selected_diff = s.whole;
    }
    pub fn switch_view(&mut self, files: bool, w: &mut Window, cx: &mut Context<Self>) {
        if files == self.files.enabled {
            return;
        }
        self.dismiss_diff_menu(w, cx);
        self.dismiss_picker(w, cx);
        self.stash_selection();
        if files && self.page == Page::Notes {
            self.close_panel(w, cx);
        }
        self.hover.reset();
        self.files.enabled = files;
        self.tree_layout += 1;
        self.restore_selection();
        self.blame = None;
        self.blame_cache.reset_view();
        if files {
            self.sync_snapshot(cx);
            self.load_active_tab(cx);
            self.reveal_active_tab(cx);
        } else {
            self.warm_active_hover(cx);
        }
        self.search(&self.ui.find.read(cx).value(), false, cx);
        w.focus(&self.focus);
        cx.notify();
    }
    pub(super) fn sync_snapshot(&mut self, cx: &mut Context<Self>) {
        if self.review.head.is_empty() || (!self.files.enabled && self.files.revision.is_none()) {
            return;
        }
        let revision = (self.review.root.clone(), self.review.head.clone());
        if self.files.revision.as_ref() == Some(&revision) && self.files.error.is_none() {
            return;
        }
        self.files.begin_listing(revision.clone());
        let generation = self.files.generation;
        self.sync_tab_headers(cx);
        self.files.tree.set_zoom(self.state.zoom);
        if self.files.enabled {
            self.selection = None;
            self.selected_diff = None;
            self.refresh_file_picker(cx);
            self.search(&self.ui.find.read(cx).value(), false, cx);
        }
        let work = cx.background_spawn(async move {
            snapshot::entries(&revision.0, &revision.1).map(snapshot::Listing::from)
        });
        cx.spawn(async move |view, cx| {
            let result = work.await;
            let _ = view.update(cx, |v, cx| {
                if v.files.generation != generation {
                    return;
                }
                match result {
                    Ok(listing) => {
                        v.files.accept(listing);
                        v.sync_tab_headers(cx);
                    }
                    Err(err) => {
                        v.files.listing = false;
                        v.files.error = Some(format!("Could not list files: {err}"));
                    }
                }
                if v.files.enabled {
                    v.load_active_tab(cx);
                    v.refresh_file_picker(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn refresh_file_picker(&mut self, cx: &Context<Self>) {
        let Some(picker) = self.picker.as_mut().filter(|p| p.kind == PickerKind::Files) else {
            return;
        };
        let query = self.ui.quick.read(cx).value();
        if self.files.enabled {
            picker.search_snapshot(self.files.entries(), &self.files.tree.matches, &query);
        } else {
            picker.search(&self.review.files, &self.shown, &query);
        }
    }
    fn sync_tab_headers(&self, cx: &mut Context<Self>) {
        self.file_tabs
            .update(cx, |strip, cx| strip.set_tabs(&self.files, cx));
    }

    pub(super) fn reveal_active_tab(&self, cx: &mut Context<Self>) {
        self.file_tabs
            .update(cx, |strip, cx| strip.activate(self.files.active, cx));
    }

    pub(super) fn on_tab_event(
        &mut self,
        _: &Entity<FileTabStrip>,
        event: &TabEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match *event {
            TabEvent::Activate(id) => {
                if let Some(index) = self.files.tab_index(id) {
                    self.activate_tab(index, cx);
                    w.focus(&self.files.tabs[index].focus);
                }
            }
            TabEvent::Close(id) => {
                if let Some(index) = self.files.tab_index(id) {
                    self.close_file_tab(index, w, cx);
                }
            }
        }
    }

    pub fn open_snapshot_file(&mut self, path: &Path, append: bool, cx: &mut Context<Self>) {
        if let Some(index) = self.files.tabs.iter().position(|tab| tab.path == path) {
            self.activate_tab(index, cx);
            return;
        }
        self.stash_selection();
        self.files
            .open_new(path, append, cx.focus_handle().tab_stop(true));
        self.sync_tab_headers(cx);
        self.active_tab_changed(cx);
    }

    fn activate_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.files.active != Some(index) {
            self.stash_selection();
            self.files.activate(index);
            self.active_tab_changed(cx);
        }
        self.reveal_active_tab(cx);
    }
    pub(crate) fn file_tab_command(
        &mut self,
        command: &FileTabCommand,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(active) = self.files.active else {
            return;
        };
        let count = self.files.tabs.len();
        let next = match *command {
            FileTabCommand::Close => return self.close_file_tab(active, w, cx),
            FileTabCommand::Next => (active + 1) % count,
            FileTabCommand::Previous => (active + count - 1) % count,
            FileTabCommand::Last => count - 1,
            FileTabCommand::Position(i) if i < count => i,
            FileTabCommand::Position(_) => return,
        };
        let focus_tab = self.file_tabs.read(cx).focus.contains_focused(w, cx);
        self.activate_tab(next, cx);
        if focus_tab {
            w.focus(&self.files.tabs[next].focus);
        }
    }

    pub fn close_file_tab(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let focus_tab = self.files.tabs[index].focus.contains_focused(w, cx);
        let active = self.files.active == Some(index);
        if active {
            self.stash_selection();
        }
        self.files.close(index);
        self.sync_tab_headers(cx);
        if focus_tab {
            w.focus(self.files.tab().map_or(&self.focus, |t| &t.focus));
        }
        if active {
            self.active_tab_changed(cx);
        }
        cx.notify();
    }
    fn active_tab_changed(&mut self, cx: &mut Context<Self>) {
        self.hover.reset();
        self.restore_selection();
        self.blame_cache.reset_view();
        self.blame = None;
        if let Some(ix) = self.files.reveal_active_file() {
            self.files.sidebar.scroll_to_item(ix, ScrollStrategy::Top);
        }
        self.load_active_tab(cx);
        self.search(&self.ui.find.read(cx).value(), false, cx);
        cx.notify();
    }
    fn load_active_tab(&mut self, cx: &mut Context<Self>) {
        if self.files.tab().is_some_and(|tab| tab.document.is_some()) {
            self.warm_active_hover(cx);
            return;
        }
        let Some((root, _)) = &self.files.revision else {
            return;
        };
        let root = root.clone();
        let Some((request, entry)) = self.files.start_load() else {
            return;
        };
        let work = cx.background_spawn(async move {
            entry
                .load(&root)
                .unwrap_or_else(|e| Document::Message(format!("Could not read file: {e}")))
        });
        cx.spawn(async move |view, cx| {
            let doc = work.await;
            let _ = view.update(cx, |v, cx| {
                if let Some(index) = v.files.finish_load(request, doc)
                    && v.files.enabled
                    && v.files.active == Some(index)
                {
                    v.warm_active_hover(cx);
                    v.search(&v.ui.find.read(cx).value(), false, cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }
    pub(super) fn selected_file_text(&self) -> Option<String> {
        let lines = &self.files.text()?.lines;
        if self.selected_diff.is_some() {
            return Some(
                lines
                    .iter()
                    .map(|l| l.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
        }
        let (a, b) = self.selection?;
        let (first, last) = if (a.line, a.byte) <= (b.line, b.byte) {
            (a, b)
        } else {
            (b, a)
        };
        Some(
            lines
                .get(first.line..=last.line)?
                .iter()
                .enumerate()
                .map(|(i, l)| {
                    let start = if i == 0 { first.byte } else { 0 };
                    let end = if i + first.line == last.line {
                        last.byte
                    } else {
                        l.text.len()
                    };
                    &l.text[start..end]
                })
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }
}
