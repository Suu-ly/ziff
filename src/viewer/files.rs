use super::*;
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
            self.files.reveal_tab.set(true);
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
        if self
            .files
            .revision
            .as_ref()
            .is_some_and(|(root, _)| root != &revision.0)
        {
            self.files.tabs.clear();
            self.files.active = None;
            self.files.tree = FileTree::default();
        }
        self.files.generation += 1;
        let generation = self.files.generation;
        self.files.revision = Some(revision.clone());
        self.files.listing = true;
        self.files.error = None;
        self.files.entries.clear();
        self.files.tree.update_paths(std::iter::empty());
        self.files.tree.set_zoom(self.state.zoom);
        for t in &mut self.files.tabs {
            t.document = None;
            t.loading = false;
            t.selection = Default::default();
        }
        if self.files.enabled {
            self.selection = None;
            self.selected_diff = None;
            self.refresh_file_picker(cx);
            self.search(&self.ui.find.read(cx).value(), false, cx);
        }
        let work = cx.background_spawn(async move { snapshot::entries(&revision.0, &revision.1) });
        cx.spawn(async move |view, cx| {
            let result = work.await;
            let _ = view.update(cx, |v, cx| {
                if v.files.generation != generation {
                    return;
                }
                v.files.listing = false;
                match result {
                    Ok(entries) => v.files.accept(entries),
                    Err(err) => v.files.error = Some(format!("Could not list files: {err}")),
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
            picker.search_snapshot(&self.files.entries, &self.files.tree.matches, &query);
        } else {
            picker.search(&self.review.files, &self.shown, &query);
        }
    }
    pub fn open_snapshot_file(&mut self, path: &Path, append: bool, cx: &mut Context<Self>) {
        if self.files.tab().is_some_and(|t| t.path == path) {
            self.files.reveal_tab.set(true);
            cx.notify();
            return;
        }
        self.stash_selection();
        self.files
            .open(path, append, || cx.focus_handle().tab_stop(true));
        self.activate_tab(cx);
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
        let focus_tab = self
            .files
            .tabs
            .iter()
            .any(|t| t.focus.contains_focused(w, cx));
        let path = self.files.tabs[next].path.clone();
        self.open_snapshot_file(&path, false, cx);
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
        if focus_tab {
            w.focus(self.files.tab().map_or(&self.focus, |t| &t.focus));
        }
        if active {
            self.activate_tab(cx);
        }
        cx.notify();
    }
    fn activate_tab(&mut self, cx: &mut Context<Self>) {
        self.hover.reset();
        self.restore_selection();
        self.blame_cache.reset_view();
        self.blame = None;
        if let Some(path) = self.files.tab().map(|t| t.path.clone())
            && let Some(id) = self.files.entries.iter().position(|e| e.path == path)
            && let Some(ix) = self.files.tree.reveal(id, &path)
        {
            self.files.sidebar.scroll_to_item(ix, ScrollStrategy::Top);
        }
        self.load_active_tab(cx);
        self.search(&self.ui.find.read(cx).value(), false, cx);
        cx.notify();
    }
    fn load_active_tab(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.files.tab() else { return };
        if tab.document.is_some() {
            self.warm_active_hover(cx);
            return;
        }
        if tab.loading || self.files.listing {
            return;
        }
        let Some(entry) = self
            .files
            .entries
            .iter()
            .find(|e| e.path == tab.path)
            .cloned()
        else {
            return;
        };
        let Some(revision) = self.files.revision.clone() else {
            return;
        };
        let generation = self.files.generation;
        let focus = tab.focus.clone();
        self.files.tab_mut().unwrap().loading = true;
        let work = cx.background_spawn(async move {
            entry
                .load(&revision.0)
                .unwrap_or_else(|e| Document::Message(format!("Could not read file: {e}")))
        });
        cx.spawn(async move |view, cx| {
            let doc = work.await;
            let _ = view.update(cx, |v, cx| {
                if v.files.generation != generation {
                    return;
                }
                let Some(index) = v.files.tabs.iter().position(|t| t.focus == focus) else {
                    return;
                };
                let tab = &mut v.files.tabs[index];
                let offset = tab.scroll.logical_scroll_top();
                tab.scroll.reset(match &doc {
                    Document::Text(f, _) => f.lines.len(),
                    _ => 0,
                });
                tab.scroll.scroll_to(offset);
                tab.document = Some(doc);
                tab.loading = false;
                if v.files.enabled && v.files.active == Some(index) {
                    v.warm_active_hover(cx);
                    v.search(&v.ui.find.read(cx).value(), false, cx);
                }
                cx.notify();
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
