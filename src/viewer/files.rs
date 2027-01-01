use super::*;
use crate::image_preview::Blob;
use crate::interface::file_tabs::{TabAction, TabEvent, TabScroll};
use crate::shortcuts::FileTabCommand;
use crate::snapshot::{Document, Listing, OpenMode, Selection, TabDirection};
use std::path::Path;

pub(crate) struct FileDestination {
    pub path: PathBuf,
    /// One-based source line. File-level actions keep the tab's existing position.
    pub line: Option<usize>,
}

impl Viewer {
    pub(crate) fn sidebar_snapshot(&self) -> &crate::snapshot::Workspace {
        self.incoming
            .as_ref()
            .and_then(|next| next.snapshot.as_deref())
            .unwrap_or(&self.files)
    }

    pub(crate) fn sidebar_snapshot_mut(&mut self) -> &mut crate::snapshot::Workspace {
        self.incoming
            .as_mut()
            .and_then(|next| next.snapshot.as_deref_mut())
            .unwrap_or(&mut self.files)
    }

    pub(crate) fn incoming_tree_ready(&self, mode: WorkspaceMode) -> bool {
        match mode {
            WorkspaceMode::Diff => self.tree_ready(),
            WorkspaceMode::File => self
                .incoming
                .as_ref()
                .and_then(|next| next.snapshot.as_ref())
                .is_some_and(|files| !files.listing),
        }
    }

    pub(crate) fn tree_for(&self, mode: WorkspaceMode) -> &FileTree {
        if mode == WorkspaceMode::File {
            &self.sidebar_snapshot().tree
        } else if let Some(next) = &self.incoming {
            &next.tree
        } else {
            &self.tree
        }
    }
    pub fn tree_scroll(&self) -> &VirtualListScrollHandle {
        self.tree_scroll_for(self.mode())
    }
    pub(crate) fn tree_scroll_for(&self, mode: WorkspaceMode) -> &VirtualListScrollHandle {
        if mode == WorkspaceMode::File {
            &self.sidebar_snapshot().sidebar
        } else if let Some(next) = &self.incoming {
            &next.scroll
        } else {
            &self.sidebar_scroll
        }
    }
    pub fn code_file(&self, id: usize) -> Option<&git::File> {
        if self.files.enabled {
            self.files.text().filter(|_| id == 0)
        } else {
            self.review.files.get(id)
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
            Document::Message(_) | Document::Error(_) => return None,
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
            self.active_file
                .or_else(|| self.shown.first().copied())
                .filter(|&i| self.review.files.get(i).is_some())
        }
    }
    fn stash_selection(&mut self) {
        let selection = Selection {
            range: self.selection.take(),
            whole: self.selected_diff.take(),
        };
        if !self.files.enabled {
            self.files.diff_selection = selection;
        } else if let Some(t) = self.files.tab_mut().filter(|t| t.preview().is_none()) {
            t.selection = selection;
        }
        self.selection_drag = None;
        self.selection_point.set(None);
    }
    fn restore_selection(&mut self) {
        let s = if self.files.enabled {
            self.files
                .tab()
                .filter(|t| t.preview().is_none())
                .map(|t| t.selection)
                .unwrap_or_default()
        } else {
            self.files.diff_selection
        };
        self.selection = s.range;
        self.selected_diff = s.whole;
    }

    pub(crate) fn set_file_svg_text(&mut self, text: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.files.tab() else { return };
        if tab.show_text == text || !tab.image.is_some_and(Blob::svg) {
            return;
        }
        if !text {
            self.stash_selection();
            self.center_match = None;
            self.cancel_definition();
            self.diff_menu = None;
            self.hover.reset();
            self.blame_cache.reset_view();
            self.blame = None;
        }
        self.invalidate_document();
        self.files.tab_mut().unwrap().show_text = text;
        if text {
            self.restore_selection();
        }
        cx.notify();
    }

    pub(crate) fn image_failed(&mut self, blob: Blob, cx: &mut Context<Self>) {
        if blob.svg()
            && self.files.enabled
            && self.files.tab().and_then(|tab| tab.preview()) == Some(blob)
        {
            self.set_file_svg_text(true, cx);
        }
        // A single failed side keeps its placeholder when the other side is valid.
        if self
            .rows
            .iter()
            .any(|row| matches!(row, Row::Image(i) if !self.previews.showing(*i)))
        {
            self.rebuild();
        }
    }

    pub fn switch_view(&mut self, files: bool, w: &mut Window, cx: &mut Context<Self>) {
        if files == self.files.enabled || self.is_loading(LoadTrigger::Repository) {
            return;
        }
        self.file_destination = None;
        if let Some(next) = &mut self.incoming {
            next.open_in_files = None;
        }
        self.dismiss_diff_menu(w, cx);
        self.dismiss_picker(w, cx);
        self.begin_view_transition(files, cx.background_executor().now());
        self.stash_selection();
        if files && self.page == Page::Notes {
            self.close_panel(w, cx);
        }
        self.hover.reset();
        self.hover.occurrences.clear();
        self.cancel_definition();
        self.groups.finish_cycle();
        self.files.finish_cycle();
        self.files.enabled = files;
        self.workspace_changed(cx);
        self.workspace_activation += 1;
        self.file_tabs.update(cx, |strip, cx| {
            strip.set_activation(self.workspace_activation, cx);
        });
        self.invalidate_document();
        self.restore_selection();
        self.blame_cache.reset_view();
        if files {
            self.sync_snapshot(cx);
            self.load_active_tab(cx);
            self.reveal_active_tab(cx);
        }
        self.search(&self.ui.find.read(cx).value(), false, cx);
        w.focus(&self.focus);
        cx.notify();
    }
    pub(super) fn sync_snapshot(&mut self, cx: &mut Context<Self>) {
        if self.review.head.is_empty() {
            return;
        }
        let revision = (
            self.review.source_root().to_owned(),
            self.review.head.clone(),
        );
        if self.files.revision.as_ref() == Some(&revision)
            && (self.files.error.is_none() || !self.files.enabled)
        {
            return;
        }
        self.cancel_definition();
        self.file_destination = None;
        let tab_count = self.files.tabs.len();
        let previous = self
            .files
            .begin_listing_in(&self.review.root, revision.clone());
        let preview = self.incoming.as_mut().and_then(|next| next.snapshot.take());
        let replacing = preview.is_some();
        if let Some(mut files) = preview {
            files.enabled = self.files.enabled;
            self.files = *files;
        }
        if replacing || self.files.tabs.len() != tab_count {
            self.sync_tab_headers(cx);
        }
        let generation = self.files.generation;
        self.files.tree.set_zoom(self.state.zoom);
        if self.files.enabled {
            self.selection = None;
            self.selected_diff = None;
            if self.files.listing {
                self.refresh_file_picker(cx);
            }
            self.search(&self.ui.find.read(cx).value(), false, cx);
        }
        // Language services can join this exact revision's in-flight listing,
        // including one already prepared during a repository switch.
        let request = self.files.request_listing(&revision);
        self.hover.sessions.share_source(request.clone());
        // Keep the outgoing listing alive until both owners have let go.
        cx.background_spawn(async move { drop(previous) }).detach();
        if !self.files.listing {
            self.load_active_tab(cx);
            return;
        }
        #[cfg(test)]
        let listing_gate = self.listing_gate.take();
        // If the comparison won the race, join the preview's existing request.
        let work = cx.background_spawn(async move { request.load() });
        cx.spawn(async move |view, cx| {
            let result = work.await;
            #[cfg(test)]
            if let Some(gate) = listing_gate {
                let _ = gate.recv().await;
            }
            let _ = view.update(cx, |v, cx| {
                if v.files.generation != generation || !v.files.listing {
                    return;
                }
                match result {
                    Ok(listing) => {
                        v.accept_snapshot_listing(listing, cx);
                        if v.files.enabled {
                            if let Some(destination) = v.file_destination.take() {
                                v.open_destination(destination, cx);
                            }
                            v.files.reveal_active_file();
                        }
                    }
                    Err(err) => {
                        v.file_destination = None;
                        v.files.listing = false;
                        v.files.error = Some(format!("Could not list files: {err}"));
                    }
                }
                if v.files.enabled {
                    v.load_active_tab(cx);
                    v.refresh_file_picker(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // A definition jump and File view can finish the same listing. Restore
    // saved tabs before either path activates the user's new destination.
    pub(super) fn accept_snapshot_listing(
        &mut self,
        listing: Arc<Listing>,
        cx: &mut Context<Self>,
    ) {
        let changes = self.files.accept(listing);
        // A rename preserves both the tab ID and the listing generation.
        if self.files.enabled && changes.active_renamed {
            self.invalidate_document();
        }
        let restored = self.restore_tabs(cx);
        if restored || changes.headers_changed {
            self.sync_tab_headers(cx);
        }
    }

    pub(super) fn refresh_file_picker(&mut self, cx: &mut Context<Self>) {
        if let Some(picker) = self.picker.as_mut().filter(|p| p.kind == PickerKind::Files) {
            // The underlying file set changed. Existing row indices may now be invalid.
            picker.set_results(Vec::new());
            let query = self.ui.quick.read(cx).value();
            self.match_picker(&query, cx);
        }
    }

    pub(crate) fn match_picker(&mut self, query: &str, cx: &mut Context<Self>) {
        use crate::navigation::{Candidates, PendingMatch};
        let snapshot = self
            .incoming
            .as_ref()
            .and_then(|next| next.snapshot.as_deref())
            .unwrap_or(&self.files);
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        let query = query.trim();
        if query.is_empty() {
            match picker.kind {
                PickerKind::Files if self.files.enabled => {
                    picker.set_results(snapshot.tree.matches().to_vec())
                }
                PickerKind::Files => picker.set_results(
                    self.incoming
                        .as_ref()
                        .map_or_else(|| self.shown.clone(), |next| next.tree.matches().to_vec()),
                ),
                PickerKind::External => return,
                PickerKind::Branch(_) | PickerKind::Commit(_) => picker.show_all(),
            }
            return;
        }
        if picker.loading_history {
            return;
        }
        let candidates = match picker.kind {
            PickerKind::Files if self.files.enabled => {
                Candidates::Snapshot(snapshot.shared_entries())
            }
            PickerKind::Files => match &self.incoming {
                Some(next) => Candidates::Changes(next.paths.clone(), next.tree.matches().to_vec()),
                None => Candidates::Changes(self.review_paths.clone(), self.shown.clone()),
            },
            PickerKind::External => return,
            PickerKind::Branch(_) => Candidates::Branches(picker.branch_candidates().clone()),
            PickerKind::Commit(_) if !picker.commits.is_empty() => Candidates::Commits {
                items: picker.commits.clone(),
                actions: picker.actions,
            },
            PickerKind::Commit(_) => return,
        };
        let pending = PendingMatch::default();
        // Replacing the request or closing the picker drops the only strong token.
        let token = Arc::downgrade(&pending.token);
        // Leave the mounted page alone until the latest ranking is ready.
        picker.pending = Some(pending);
        let query = query.to_owned();
        let window = self.window;
        #[cfg(test)]
        let gate = self.picker_gate.take();
        let work = cx.background_spawn(async move {
            #[cfg(test)]
            if let Some(gate) = gate {
                let _ = gate.recv().await;
            }
            let ids = candidates.rank(&query, || token.strong_count() != 0);
            (token, ids)
        });
        cx.spawn(async move |this, cx| {
            let (token, ids) = work.await;
            if token.strong_count() == 0 {
                return;
            }
            let _ = window.update(cx, |_, w, cx| {
                let _ = this.update(cx, |v, cx| {
                    let Some(picker) = v.picker.as_mut() else {
                        return;
                    };
                    if token.strong_count() == 0 {
                        return;
                    }
                    let Some(pending) = picker.pending.take() else {
                        return;
                    };
                    // Once local matching has finished, keep keyboard input queued
                    // while an empty result may still be filled by discovery.
                    if ids.is_empty() && picker.discovering.is_some() {
                        picker.set_results(ids);
                        picker.pending = Some(pending);
                        cx.notify();
                        return;
                    }
                    if pending.preserve_page
                        && let Some(branches) = picker.incoming_branches.take()
                    {
                        picker.apply_branch_results(branches, ids.into());
                    } else {
                        picker.set_results(ids);
                    }
                    for step in pending.steps {
                        picker.step(step);
                    }
                    if pending.enter
                        && let Some(&id) = picker.results.get(picker.selected)
                    {
                        v.choose_result(id, w, cx);
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }
    pub(super) fn show_prepared_file(
        &mut self,
        path: &Path,
        document: Option<Document>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.files.enabled {
            self.stash_selection();
        }
        self.files
            .open_new(path, OpenMode::Permanent, cx.focus_handle().tab_stop(true));
        self.sync_tab_headers(cx);
        if let Some(document) = document {
            self.files.tab_mut().unwrap().set_document(document);
        }
        // Source-location navigation always targets actual text.
        if let Some(tab) = self
            .files
            .tab_mut()
            .filter(|t| t.image.is_some_and(Blob::svg))
        {
            tab.show_text = true;
        }
        if self.files.enabled {
            self.active_tab_changed(SelectionOrigin::Navigation, cx);
            self.reveal_active_tab(cx);
        } else {
            self.switch_view(true, w, cx);
            self.files.reveal_active_file();
        }
    }

    pub(super) fn sync_tab_headers(&mut self, cx: &mut Context<Self>) {
        self.update_tab_headers(TabScroll::RevealActive, cx);
    }

    fn update_tab_headers(&mut self, scroll: TabScroll, cx: &mut Context<Self>) {
        self.workspace_changed(cx);
        self.file_tabs
            .update(cx, |strip, cx| strip.set_tabs(&self.files, scroll, cx));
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
        if event.activation != self.workspace_activation
            || !self.files.enabled
            || self.group_dialog.is_some()
            || self.is_loading(LoadTrigger::Repository)
        {
            return;
        }
        match event.action {
            TabAction::Menu { id, position } => self.open_tab_menu(id, position, w, cx),
            TabAction::Promote(id) => {
                if let Some(index) = self.files.tab_index(id) {
                    if self.files.promote(id) {
                        self.sync_tab_headers(cx);
                    }
                    self.activate_tab(index, SelectionOrigin::Navigation, cx);
                    w.focus(&self.focus);
                }
            }
            TabAction::Activate(id) => {
                if let Some(index) = self.files.tab_index(id) {
                    self.activate_tab(index, SelectionOrigin::Navigation, cx);
                    w.focus(&self.files.tabs[index].focus);
                }
            }
            TabAction::Close { id, .. } => {
                if let Some(index) = self.files.tab_index(id) {
                    self.close_file_tab(index, w, cx);
                }
            }
        }
    }

    pub(crate) fn open_in_file_view(
        &mut self,
        destination: FileDestination,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(next) = &mut self.incoming {
            // The visible tree belongs to a comparison that can still fail.
            next.open_in_files = Some(destination);
            return;
        }
        self.switch_view(true, w, cx);
        if self.files.listing {
            self.file_destination = Some(destination);
        } else {
            self.open_destination(destination, cx);
        }
    }

    fn open_destination(&mut self, destination: FileDestination, cx: &mut Context<Self>) {
        if self.files.entry(&destination.path).is_none() {
            self.warn("The file is unavailable in this source revision.", cx);
            return;
        }
        self.open_snapshot_file(&destination.path, OpenMode::Permanent, cx);
        if destination.line.is_some() {
            self.set_file_svg_text(true, cx);
            self.file_destination = Some(destination);
            self.reveal_destination();
        }
    }

    fn reveal_destination(&mut self) {
        let Some(tab) = self.files.tab().filter(|tab| tab.document.is_some()) else {
            return;
        };
        let Some(destination) = self.file_destination.take() else {
            return;
        };
        if destination.path == tab.path
            && let Some(row) = destination.line.and_then(|n| n.checked_sub(1))
            && tab.text().is_some_and(|file| row < file.lines.len())
        {
            self.center_code_range(row, (Side::Source, 0..0));
        }
    }

    pub(super) fn center_code_range(&mut self, row: usize, jump: (Side, std::ops::Range<usize>)) {
        self.center_match = Some(Rc::new(MatchGeometry {
            row,
            last_row: row,
            jump: Some(jump),
            ..Default::default()
        }));
    }

    pub fn open_snapshot_file(&mut self, path: &Path, mode: OpenMode, cx: &mut Context<Self>) {
        self.open_snapshot_from(path, mode, SelectionOrigin::Navigation, cx);
    }

    pub(crate) fn open_snapshot_from(
        &mut self,
        path: &Path,
        mode: OpenMode,
        origin: SelectionOrigin,
        cx: &mut Context<Self>,
    ) {
        if let Some(files) = self
            .incoming
            .as_mut()
            .and_then(|next| next.snapshot.as_mut())
        {
            files.open_new(path, mode, cx.focus_handle().tab_stop(true));
            if origin == SelectionOrigin::Navigation {
                files.reveal_active_file();
            } else {
                files.tree.follow(None);
            }
            cx.notify();
            return;
        }
        if let Some(index) = self.files.tab_for_path(path) {
            if mode == OpenMode::Permanent && self.files.promote(self.files.tabs[index].id) {
                self.sync_tab_headers(cx);
            }
            self.activate_tab(index, origin, cx);
            return;
        }
        self.stash_selection();
        if let Some(id) = self
            .files
            .open_new(path, mode, cx.focus_handle().tab_stop(true))
        {
            self.previews.forget_tab(id);
        }
        self.sync_tab_headers(cx);
        self.active_tab_changed(origin, cx);
    }

    fn activate_tab(&mut self, index: usize, origin: SelectionOrigin, cx: &mut Context<Self>) {
        self.cancel_definition();
        if self.files.active != Some(index) {
            self.stash_selection();
            self.files.activate(index);
            self.active_tab_changed(origin, cx);
        } else {
            self.finish_tab_cycle(cx);
            self.update_tab_selection(origin);
            cx.notify();
        }
        self.reveal_active_tab(cx);
    }
    pub(crate) fn finish_tab_cycle(&mut self, cx: &mut Context<Self>) {
        self.groups.finish_cycle();
        if self.files.finish_cycle() {
            self.warm_file_tab(cx);
            cx.notify();
        }
    }
    fn cycle_recent_tab(&mut self, direction: TabDirection, cx: &mut Context<Self>) {
        if self.files.tabs.len() < 2 {
            return;
        }
        self.stash_selection();
        self.files.cycle_recent(direction);
        self.active_tab_changed(SelectionOrigin::Navigation, cx);
        self.reveal_active_tab(cx);
    }
    pub(crate) fn file_tab_command(
        &mut self,
        command: &FileTabCommand,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use FileTabCommand::*;
        let count = self.files.tabs.len();
        let focus_tab = self.file_tabs.read(cx).focus.contains_focused(w, cx);
        match (*command, self.files.active) {
            (Reopen, _) => return self.reopen_file_tab(w, cx),
            (Close, Some(active)) => return self.close_file_tab(active, w, cx),
            (Close, None) if count == 0 => return self.switch_view(false, w, cx),
            (_, None) => return,
            (Cycle(direction), _) if self.state.cycle_recent_tabs => {
                self.cycle_recent_tab(direction, cx)
            }
            (Adjacent(direction) | Cycle(direction), Some(active)) => self.activate_tab(
                direction.step(active, count),
                SelectionOrigin::Navigation,
                cx,
            ),
            (Last, _) => self.activate_tab(count - 1, SelectionOrigin::Navigation, cx),
            (Position(i), _) if i < count => self.activate_tab(i, SelectionOrigin::Navigation, cx),
            (Position(_), _) => return,
        }
        if focus_tab && let Some(tab) = self.files.tab() {
            w.focus(&tab.focus);
        }
    }

    fn reopen_file_tab(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(closed) = self.files.take_closed_tab() else {
            return;
        };
        let focus_tab = self.file_tabs.read(cx).focus.contains_focused(w, cx);
        self.stash_selection();
        self.files.reopen(closed, cx.focus_handle().tab_stop(true));
        self.sync_tab_headers(cx);
        self.active_tab_changed(SelectionOrigin::Navigation, cx);
        if focus_tab && let Some(tab) = self.files.tab() {
            w.focus(&tab.focus);
        }
    }

    pub fn close_file_tab(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let target = self.files.tabs[index].id;
        self.close_matching_files(|id| id == target, w, cx);
    }

    pub(super) fn close_matching_files(
        &mut self,
        closes: impl Fn(crate::snapshot::TabId) -> bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_definition();
        let mut focus_tab = false;
        for tab in self.files.tabs.iter().filter(|tab| closes(tab.id)) {
            focus_tab |= tab.focus.contains_focused(w, cx);
            self.previews.forget_tab(tab.id);
        }
        let active = self.files.tab().is_some_and(|tab| closes(tab.id));
        if active {
            self.stash_selection();
        }
        self.files.close_matching(closes);
        let scroll = if active {
            TabScroll::RevealActive
        } else {
            TabScroll::Preserve
        };
        self.update_tab_headers(scroll, cx);
        if focus_tab || self.files.tabs.is_empty() {
            w.focus(self.files.tab().map_or(&self.focus, |t| &t.focus));
        }
        if active {
            self.active_tab_changed(SelectionOrigin::Navigation, cx);
        }
        cx.notify();
    }
    fn active_tab_changed(&mut self, origin: SelectionOrigin, cx: &mut Context<Self>) {
        self.workspace_changed(cx);
        self.invalidate_document();
        self.file_destination = None;
        self.diff_menu = None;
        self.cancel_definition();
        self.hover.reset();
        self.hover.occurrences.clear();
        self.restore_selection();
        self.blame_cache.reset_view();
        self.blame = None;
        self.update_tab_selection(origin);
        self.load_active_tab(cx);
        self.search(&self.ui.find.read(cx).value(), false, cx);
        cx.notify();
    }
    fn update_tab_selection(&mut self, origin: SelectionOrigin) {
        match origin {
            SelectionOrigin::Navigation => self.files.reveal_active_file(),
            SelectionOrigin::TreeClick => self.files.tree.follow(None),
        }
    }
    pub(super) fn load_active_tab(&mut self, cx: &mut Context<Self>) {
        if let Some(blob) = self.files.tab().and_then(|t| t.preview())
            && blob.svg()
            && self.previews.failed(blob)
        {
            self.set_file_svg_text(true, cx);
        }
        if self.files.tab().is_some_and(|tab| tab.document.is_some()) {
            self.warm_file_tab(cx);
            return;
        }
        let Some((root, _)) = &self.files.revision else {
            return;
        };
        let root = root.clone();
        let Some((request, document)) = self.files.start_load() else {
            return;
        };
        let position = self.files.tab_mut().and_then(|tab| tab.position.take());
        let deadline = cx
            .background_executor()
            .timer(crate::snapshot::FIRST_FRAME_BUDGET);
        let (send, readable) = async_channel::bounded(1);
        #[cfg(test)]
        let gate = self.highlight_gate.take();
        let cache = self.syntax.cache.clone();
        let work = cx.background_spawn(async move {
            let doc = document.read(&root);
            let request = request.relocate(position, &doc);
            if doc.needs_highlight() {
                let _ = send.try_send((request, doc.clone()));
                #[cfg(test)]
                if let Some(gate) = gate {
                    let _ = gate.recv().await;
                }
                doc.highlight_with(&cache);
            }
            (request, doc)
        });
        self.publish_file(readable, deadline, work, cx);
    }

    fn publish_file(
        &self,
        readable: async_channel::Receiver<(crate::snapshot::TabLoad, Document)>,
        deadline: Task<()>,
        work: Task<(crate::snapshot::TabLoad, Document)>,
        cx: &mut Context<Self>,
    ) {
        // Slow parses publish their immutable text first. The same source index
        // and line allocations remain valid when the token table arrives.
        let partial = cx.spawn(async move |view, cx| {
            deadline.await;
            if let Ok((request, doc)) = readable.recv().await
                && doc.needs_highlight()
            {
                let _ = view.update(cx, |v, cx| v.accept_file(request, doc, cx));
            }
        });
        cx.spawn(async move |view, cx| {
            let (request, doc) = work.await;
            drop(partial);
            let _ = view.update(cx, |v, cx| v.accept_file(request, doc, cx));
        })
        .detach();
    }

    fn accept_file(
        &mut self,
        request: crate::snapshot::TabLoad,
        doc: Document,
        cx: &mut Context<Self>,
    ) {
        let installed = self.files.finish_load(request, doc).is_some();
        if self.files.active_load(request) {
            if installed {
                self.warm_file_tab(cx);
                self.search(&self.ui.find.read(cx).value(), false, cx);
                self.reveal_destination();
            }
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Path, State, Viewer};
    use crate::lsp::tests::fixture;

    #[gpui::test]
    fn switching_joins_preparation_and_retries_a_failed_hidden_listing(
        cx: &mut gpui::TestAppContext,
    ) {
        let data = tempfile::tempdir().unwrap();
        let (_a, a) = fixture(&[("old.rs", "")]);
        let (_b, b) = fixture(&[("latest.rs", "")]);
        let (offline, retry) = fixture(&[("retry.rs", "")]);
        State::for_repo(data.path()).save(data.path()).unwrap();
        cx.update(gpui_component::init);
        let (view, cx) = cx.add_window_view(|w, cx| Viewer::new(data.path().into(), w, cx));
        cx.run_until_parked();
        let generation = cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.review.root = a.repo;
                v.review.head = a.commit;
                v.sync_snapshot(cx);
                v.review.root = b.repo;
                v.review.head = b.commit;
                v.sync_snapshot(cx);
                let generation = v.files.generation;
                v.switch_view(true, w, cx);
                v.change_zoom(1, w, cx);
                assert!(v.files.listing);
                generation
            })
        });
        cx.run_until_parked();
        let missing = data.path().join("missing");
        let before = cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                assert_eq!(v.files.generation, generation);
                assert_eq!(v.files.entries()[0].path, Path::new("latest.rs"));
                assert_eq!(
                        v.files.tree.row_sizes[0].height,
                        v.state
                            .zoom
                            .px(crate::navigation::TREE_ROW_HEIGHT
                                + crate::navigation::TREE_BOTTOM_GAP)
                    );
                v.switch_view(false, w, cx);
                v.review.root = missing.clone();
                v.review.head = retry.commit;
                v.sync_snapshot(cx);
                v.error.clone()
            })
        });
        cx.run_until_parked();
        std::fs::rename(offline.path(), missing).unwrap();
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                assert_eq!(v.error, before);
                assert!(v.files.error.is_some() && v.files.tabs.is_empty());
                v.switch_view(true, w, cx);
                assert!(v.files.listing && v.files.error.is_none());
            })
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            let files = &view.read(cx).files;
            assert_eq!(files.entries()[0].path, Path::new("retry.rs"));
            assert!(!files.listing && files.error.is_none());
        });
    }
}
