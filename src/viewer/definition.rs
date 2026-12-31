use super::*;
use crate::lsp::byte_at_utf16;
use crate::{
    lsp::{Definition, DefinitionProgress, DefinitionService, Position, install::Status},
    snapshot::{self, Document, Listing},
};
use std::ops::Range;

#[derive(Default)]
pub(super) struct Link {
    request: Option<Task<()>>,
    progress: Option<DefinitionProgress>,
    feedback: Option<ClickFeedback>,
    targets: Option<Vec<Definition>>,
    pub(super) clicked: bool,
    prefetch: Option<Preparation>,
}

// This timer belongs to the click, even if the lookup began on hover. Move it
// with the jump when the link is reset to open a single destination.
struct ClickFeedback {
    visible_at: Instant,
    _wake: Task<()>,
}

impl ClickFeedback {
    fn new(cx: &mut Context<Viewer>) -> Self {
        const DELAY: Duration = Duration::from_millis(150);
        let visible_at = cx.background_executor().now() + DELAY;
        let delay = cx.background_executor().timer(DELAY);
        let wake = cx.spawn(async move |view, cx| {
            delay.await;
            let _ = view.update(cx, |_, cx| cx.notify());
        });
        Self {
            visible_at,
            _wake: wake,
        }
    }
}

pub(super) struct Jump {
    _task: Task<()>,
    feedback: Option<ClickFeedback>,
    origin: ListOffset,
}

impl Jump {
    pub(super) fn scrolled(&self, scroll: ListOffset) -> bool {
        scroll.item_ix != self.origin.item_ix
            || (scroll.offset_in_item - self.origin.offset_in_item).abs() > px(1.)
    }
}

enum Route {
    Diff { origin: Pos, target: Definition },
    Source(Definition),
}

fn map_definition_range(
    mut range: Range<Position>,
    map_line: impl Fn(usize) -> Option<usize>,
) -> Option<Range<Position>> {
    let first = range.start.line;
    let span = range.end.line.checked_sub(first)?;
    let mapped = map_line(first)?;
    // The end position is exclusive. A line starting there need not survive.
    let last = if range.end.utf16 == 0 {
        span.saturating_sub(1)
    } else {
        span
    };
    for offset in 1..=last {
        if map_line(first + offset)? != mapped + offset {
            return None;
        }
    }
    range.start.line = mapped;
    range.end.line = mapped + span;
    Some(range)
}

struct Destination {
    side: Side,
    file: usize,
    line: usize,
    row: usize,
    bytes: Range<usize>,
}

impl Destination {
    fn resolve(target: &Definition, document: &Document) -> Option<Self> {
        let Document::Text(file, _) = document else {
            return None;
        };
        let line = target.range.start.line;
        Some(Self {
            side: Side::Source,
            file: 0,
            line,
            row: line,
            bytes: Self::symbol_bytes(target, &file.lines.get(line)?.text)?,
        })
    }

    fn symbol_bytes(target: &Definition, text: &str) -> Option<Range<usize>> {
        let range = &target.range;
        let start = byte_at_utf16(text, range.start.utf16)?;
        let end = if range.end.line == range.start.line {
            byte_at_utf16(text, range.end.utf16).unwrap_or(start)
        } else {
            text.len()
        };
        let end = if start == end {
            start
                + text[start..]
                    .chars()
                    .take_while(|c| *c == '$' || unicode_ident::is_xid_continue(*c))
                    .map(char::len_utf8)
                    .sum::<usize>()
        } else {
            end
        };
        Some(start..end)
    }
}

struct Preparation {
    target: Definition,
    revision: (PathBuf, String),
    generation: u64,
    work: Task<Option<PreparedDefinition>>,
}

struct PreparedDefinition {
    // Keep this load shareable while the hover result is waiting for a click.
    _request: snapshot::DocumentRequest,
    listing: Option<Arc<Listing>>,
    document: Document,
    dest: Destination,
}

enum Source {
    Indexed(snapshot::DocumentRequest),
    Listing(snapshot::ListingRequest),
}

impl Source {
    fn load(self, target: &Definition, root: &std::path::Path) -> Option<PreparedDefinition> {
        let (listing, request) = match self {
            Self::Indexed(request) => (None, request),
            Self::Listing(request) => {
                let listing = request.load().ok()?;
                let request = listing.request(&target.path)?;
                (Some(listing), request)
            }
        };
        let document = request.read(root);
        let dest = Destination::resolve(target, &document)?;
        Some(PreparedDefinition {
            _request: request,
            listing,
            document,
            dest,
        })
    }
}

impl Viewer {
    pub(crate) fn definition_underline(
        &self,
        file: usize,
        line: usize,
        side: Side,
    ) -> Option<Range<usize>> {
        let key = self.hover.key?;
        if key.side != side
            || key.file != file
            || key.line != line
            || self.hover.link.targets.as_ref()?.is_empty()
        {
            return None;
        }
        Some(key.byte..self.hover.end_byte)
    }
    pub(crate) fn definition_choices(&self) -> Option<&[Definition]> {
        let link = &self.hover.link;
        link.targets
            .as_deref()
            .filter(|targets| link.clicked && targets.len() > 1)
    }
    pub(crate) fn definition_modifier(
        &mut self,
        command: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.hover.link.clicked || self.diff_menu.is_some() {
            return;
        }
        if command {
            self.preview_definition(w, cx);
        } else if self.hover.link.request.is_some() {
            self.hover.link = Link::default();
            if let Some(symbol) = self.hover.symbol.clone()
                && let Some(adapter) = symbol.document.adapter()
            {
                self.schedule_hover(adapter, symbol, cx);
            }
            cx.notify();
        }
    }
    pub(super) fn preview_definition(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.hover.link.request.is_some() || self.hover.key.is_none() {
            return;
        }
        let Some(symbol) = self.hover.symbol.clone() else {
            return;
        };
        let Some(adapter) = symbol.document.adapter() else {
            return;
        };
        let Some(ready) = self.server_ready(adapter, cx) else {
            return;
        };
        self.hover.task = None;
        self.hover.content = Default::default();
        let generation = self.hover.generation;
        let dwell = cx.background_executor().timer(super::hover::HOVER_DELAY);
        self.hover.link.request = Some(cx.spawn_in(w, async move |view, cx| {
            let Ok(tools) = ready.recv().await else {
                return;
            };
            let Ok(Some(rx)) = view.update(cx, |v, _| {
                if v.hover.generation != generation {
                    return None;
                }
                let request = v.hover.sessions.definitions(&tools, symbol);
                v.hover.link.progress = Some(request.progress);
                Some(request.reply)
            }) else {
                return;
            };
            let response = rx
                .recv()
                .await
                .unwrap_or_else(|_| Err("Language server stopped".into()));
            let _ = cx.update(|w, cx| {
                view.update(cx, |v, cx| {
                    if v.hover.generation != generation {
                        return;
                    }
                    let targets = match response {
                        Ok(targets) => {
                            v.hover.errors.remove(&adapter);
                            targets
                        }
                        Err(error) => {
                            v.hover.errors.insert(adapter, error);
                            Vec::new()
                        }
                    };
                    v.hover.link.targets = Some(targets);
                    if v.hover.link.clicked {
                        v.follow_definition(w, cx);
                    }
                    cx.notify();
                })
            });
            // Overlap the dwell time with the server round trip. Resetting the
            // link drops this timer and any unclaimed background task.
            dwell.await;
            let _ = view.update(cx, |v, cx| {
                if v.hover.generation == generation
                    && !v.hover.link.clicked
                    && let Some([only]) = v.hover.link.targets.as_deref()
                {
                    v.prefetch_definition(only.clone(), cx);
                }
            });
        }));
        cx.notify();
    }

    pub(super) fn click_definition(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.hover.link.clicked && self.hover.link.request.is_some() {
            self.toasts.begin_definition();
            self.hover.link.feedback = Some(ClickFeedback::new(cx));
        }
        self.follow_definition(w, cx);
    }

    pub(super) fn follow_definition(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.hover.link.request.is_none() {
            return;
        }
        if !self.hover.link.clicked && self.hover.link.targets.is_none() {
            // Drop the diagnostic receiver so the session can cancel any
            // outstanding low-priority request while the user waits.
            self.hover.deprecations.pause();
        }
        self.hover.link.clicked = true;
        match self.hover.link.targets.as_deref() {
            Some([]) => {
                self.hover.reset();
                self.show_definition_notice(cx);
            }
            Some([only]) => self.open_definition(only.clone(), w, cx),
            Some(_) => {
                self.toasts.clear_definition();
                self.hover.link.feedback = None;
                cx.notify();
            }
            None => cx.notify(),
        }
    }

    pub(crate) fn definition_message(&self, cx: &App) -> Option<String> {
        let link = &self.hover.link;
        let feedback = match &self.definition_jump {
            Some(jump) => jump.feedback.as_ref()?,
            None => link.feedback.as_ref()?,
        };
        if cx.background_executor().now() < feedback.visible_at {
            return None;
        }
        if self.definition_jump.is_some() {
            return Some("Opening definition…".into());
        }
        // The spinner redraws the view. Sample the latest state here rather
        // than waking the UI for every server progress notification.
        if let Some(progress) = &link.progress {
            return Some(progress.message());
        }
        let adapter = self.hover.symbol.as_ref()?.document.adapter()?;
        let stage = match self.language_servers[&adapter].read(cx).status {
            Status::Installing(stage) => stage,
            _ => "Checking",
        };
        Some(format!("{stage} {}…", adapter.id()))
    }

    #[cfg(test)]
    pub(crate) fn has_prefetched_definition(&self) -> bool {
        self.hover.link.prefetch.is_some()
    }

    pub(crate) fn definition_pending(&self) -> bool {
        self.definition_jump.is_some()
    }

    pub(crate) fn cancel_definition(&mut self) {
        self.definition_jump = None;
        self.toasts.clear_definition();
        if self.hover.link.clicked {
            self.hover.reset();
        }
    }

    pub(crate) fn show_definition_notice(&mut self, cx: &mut Context<Self>) {
        self.definition_warning("No definition in the reviewed source", cx);
    }

    pub(super) fn definition_warning(
        &mut self,
        message: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.toasts.show(
            ToastKind::Definition,
            message.into(),
            ToastOrigin::UserAction,
            cx.background_executor().now(),
        );
        cx.notify();
    }

    fn indexed(&self, revision: &(PathBuf, String)) -> bool {
        self.files.revision.as_ref() == Some(revision)
            && !self.files.listing
            && self.files.error.is_none()
    }

    fn loaded_document(&self, target: &Definition) -> Option<&Document> {
        self.files.tabs[self.files.tab_for_path(&target.path)?]
            .document
            .as_ref()
    }

    fn prepare_definition(
        &mut self,
        target: Definition,
        revision: (PathBuf, String),
        cx: &Context<Self>,
    ) -> Option<Preparation> {
        let source = if self.indexed(&revision) {
            Source::Indexed(self.files.request_document(&target.path)?)
        } else {
            Source::Listing(self.files.request_listing(&revision))
        };
        let root = revision.0.clone();
        let destination = target.clone();
        // Dropping a GPUI task cannot interrupt a blocking Git read. Hold a
        // token until the worker actually exits to bound speculative work.
        let token = Arc::new(());
        self.preparing_file = Arc::downgrade(&token);
        let work = cx.background_spawn(async move {
            let _token = token;
            source.load(&destination, &root)
        });
        Some(Preparation {
            target,
            revision,
            generation: self.files.generation,
            work,
        })
    }

    fn prefetch_definition(&mut self, target: Definition, cx: &Context<Self>) {
        let Some(Route::Source(target)) = self.definition_route(target) else {
            return;
        };
        let revision = (
            self.review.source_root().to_owned(),
            self.review.head.clone(),
        );
        if self.preparing_file.upgrade().is_some()
            || self.definition_pending()
            || self.hover.link.prefetch.is_some()
            || (self.indexed(&revision) && self.loaded_document(&target).is_some())
        {
            return;
        }
        self.hover.link.prefetch = self.prepare_definition(target, revision, cx);
    }

    fn definition_route(&self, target: Definition) -> Option<Route> {
        let Some(origin) = self.hover.key.filter(|_| !self.files.enabled) else {
            return Some(Route::Source(target));
        };
        let file = self.review.files.get(origin.file)?;
        let path = match origin.side {
            Side::Base => &file.before,
            Side::Source => &file.path,
        };
        if !self.state.always_open_definitions_in_file_view
            && self.displays_diff_file(origin.file)
            && *path == target.path
        {
            return Some(Route::Diff { origin, target });
        }
        match origin.side {
            Side::Source => Some(Route::Source(target)),
            Side::Base => self.source_definition(target).map(Route::Source),
        }
    }

    // File tabs always show the reviewed source. Git's full-context patch
    // supplies an exact mapping only for lines shared by both revisions.
    fn source_definition(&self, mut target: Definition) -> Option<Definition> {
        let Some((file, change)) = self
            .review
            .files
            .iter()
            .enumerate()
            .find(|(_, f)| f.before == target.path && f.status != 'A')
        else {
            // An unchanged file is absent from the patch. The source listing
            // and document are still checked before switching workspaces.
            return Some(target);
        };
        if change.is_deleted() || change.binary {
            return None;
        }
        let block = self.search_index.0.get(file)?[Side::Base as usize].first()?;
        target.range = map_definition_range(target.range, |row| {
            let line = change.lines.get(block.rows.get(row)?.1)?;
            if line.old != Some(row + 1) {
                return None;
            }
            line.new?.checked_sub(1)
        })?;
        target.path.clone_from(&change.path);
        Some(target)
    }

    fn definition_line(&self, origin: Pos, number: usize) -> Option<(usize, Range<usize>)> {
        const CONTEXT: usize = 10;
        let Pos { file, side, .. } = origin;
        let block = self.search_index.0.get(file)?[side as usize].first()?;
        let line = block.rows.get(number)?.1;
        if side.number(self.review.files[file].lines.get(line)?) != Some(number + 1) {
            return None;
        }
        let first = block.rows[number.saturating_sub(CONTEXT)].1;
        let last = block.rows[(number + CONTEXT).min(block.rows.len() - 1)].1;
        Some((line, first..last + 1))
    }

    fn diff_destination(&mut self, origin: Pos, target: &Definition) -> Option<Destination> {
        let Pos { file, side, .. } = origin;
        let (line, context) = self.definition_line(origin, target.range.start.line)?;
        let bytes = Destination::symbol_bytes(target, &self.review.files[file].lines[line].text)?;
        // A unified whitespace-filtered row can show source text at different
        // columns. Expose the original base line before selecting its bytes.
        if side == Side::Base
            && !self.state.split
            && self.projection(file).is_some_and(|diff| {
                diff.original_range_needed(line..line + 1, side, &self.review.files[file].lines)
            })
            && self.reveal_search_projection(file, side, line..line + 1)
        {
            self.rebuild();
        }
        let pos = Pos {
            line,
            byte: bytes.start,
            ..origin
        };
        let find_row = |v: &Self| v.rows.iter().position(v.matches_diff_line(pos));
        let row = find_row(self).or_else(|| {
            let window = match self.projection(file) {
                Some(diff) => diff.side_positions(context, side),
                None => context,
            };
            git::reveal_window(self.gaps_mut(file), window);
            self.rebuild_file(file);
            find_row(self)
        })?;
        Some(Destination {
            file,
            side,
            line,
            row,
            bytes,
        })
    }

    pub(crate) fn open_definition(
        &mut self,
        target: Definition,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.definition_jump = None;
        match self.definition_route(target) {
            Some(Route::Source(target)) => self.open_source_definition(target, w, cx),
            Some(Route::Diff { origin, target }) => {
                self.hover.reset();
                if let Some(dest) = self.diff_destination(origin, &target) {
                    self.pending_reveal = None;
                    if self.sync_active_file(dest.file, cx) {
                        self.reveal_in_tree(dest.file);
                    }
                    self.select_definition(dest, w, cx);
                } else if origin.side == Side::Source {
                    self.open_source_definition(target, w, cx);
                } else {
                    self.show_definition_notice(cx);
                }
            }
            None => {
                self.hover.reset();
                self.show_definition_notice(cx);
            }
        }
    }

    fn open_source_definition(
        &mut self,
        target: Definition,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let revision = (
            self.review.source_root().to_owned(),
            self.review.head.clone(),
        );
        let prefetched = self.hover.link.prefetch.take().filter(|job| {
            job.target == target
                && job.revision == revision
                && job.generation == self.files.generation
        });
        let feedback = self.hover.link.feedback.take();
        self.hover.reset();
        if self.indexed(&revision)
            && let Some(doc) = self.loaded_document(&target)
        {
            if let Some(dest) = Destination::resolve(&target, doc) {
                self.show_prepared_file(&target.path, None, w, cx);
                self.select_definition(dest, w, cx);
            } else {
                self.show_definition_notice(cx);
            }
            return;
        }
        let Some(job) = prefetched.or_else(|| self.prepare_definition(target, revision, cx)) else {
            self.show_definition_notice(cx);
            return;
        };
        let origin = self.document_scroll().logical_scroll_top();
        let task = cx.spawn_in(w, async move |view, cx| {
            let prepared = job.work.await;
            let _ = cx.update(|w, cx| {
                view.update(cx, |v, cx| {
                    let Some(jump) = v.definition_jump.take() else {
                        return;
                    };
                    cx.notify();
                    let scroll = v.document_scroll().logical_scroll_top();
                    if v.files.generation != job.generation
                        || v.review.source_root() != job.revision.0
                        || v.review.head != job.revision.1
                        || jump.scrolled(scroll)
                    {
                        return;
                    }
                    let Some(PreparedDefinition {
                        listing,
                        document,
                        dest,
                        ..
                    }) = prepared
                    else {
                        v.show_definition_notice(cx);
                        return;
                    };
                    if let Some(listing) = listing
                        && !v.indexed(&job.revision)
                    {
                        if v.files.revision.as_ref() != Some(&job.revision) {
                            let previous = v.files.begin_listing_in(&v.review.root, job.revision);
                            cx.background_spawn(async move { drop(previous) }).detach();
                        }
                        v.files.tree.set_zoom(v.state.zoom);
                        v.accept_snapshot_listing(listing, cx);
                    }
                    v.show_prepared_file(&job.target.path, Some(document.clone()), w, cx);
                    v.select_definition(dest, w, cx);
                    v.highlight_destination(document, cx);
                })
            });
        });
        self.definition_jump = Some(Jump {
            _task: task,
            feedback,
            origin,
        });
        cx.notify();
    }

    fn highlight_destination(&mut self, document: Document, cx: &mut Context<Self>) {
        if !document.needs_highlight() {
            return;
        }
        let cache = self.syntax.cache.clone();
        #[cfg(test)]
        let gate = self.highlight_gate.take();
        let work = cx.background_spawn(async move {
            #[cfg(test)]
            if let Some(gate) = gate {
                let _ = gate.recv().await;
            }
            // The installed tab and any concurrent file load share this token cell.
            document.highlight_with(&cache);
            document
        });
        cx.spawn(async move |view, cx| {
            let Document::Text(file, _) = work.await else {
                return;
            };
            let _ = view.update(cx, |v, cx| {
                if v.files.enabled
                    && v.files
                        .text()
                        .is_some_and(|current| std::ptr::eq(current, &*file))
                {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn select_definition(&mut self, dest: Destination, w: &mut Window, cx: &mut Context<Self>) {
        self.toasts.clear_definition();
        let Destination {
            side,
            file,
            line,
            row,
            bytes,
        } = dest;
        let pos = Pos {
            file,
            line,
            side,
            byte: bytes.start,
        };
        self.selected_diff = None;
        self.selection = Some((
            pos,
            Pos {
                byte: bytes.end,
                ..pos
            },
        ));
        self.highlight_selection(cx);
        self.center_code_range(row, (side, bytes));
        w.focus(&self.focus);
        cx.notify();
    }
}
#[cfg(test)]
mod tests {
    use super::{Definition, State, Viewer, byte_at_utf16, map_definition_range};
    use crate::lsp::{Position, tests::fixture};
    use gpui::Task;
    use std::sync::Arc;

    #[test]
    fn definition_range_only_requires_covered_lines_to_survive() {
        let pos = |line, utf16| Position { line, utf16 };
        let map = |line| (line != 3).then_some(line + 2);
        assert_eq!(
            map_definition_range(pos(1, 6)..pos(3, 0), map),
            Some(pos(3, 6)..pos(5, 0))
        );
        assert_eq!(map_definition_range(pos(1, 6)..pos(3, 1), map), None);
        assert_eq!(map_definition_range(pos(1, 6)..pos(4, 0), map), None);
        assert_eq!(
            map_definition_range(pos(1, 0)..pos(1, 0), map),
            Some(pos(3, 0)..pos(3, 0))
        );
    }

    impl Viewer {
        pub(crate) fn show_test_choices(&mut self) {
            self.hover.link.clicked = true;
            self.hover.link.targets = Some(
                (0..30)
                    .map(|line| Definition {
                        path: "lib.ts".into(),
                        range: Position { line, utf16: 0 }..Position { line, utf16: 1 },
                    })
                    .collect(),
            );
        }
    }

    #[gpui::test]
    fn feedback_follows_a_slow_click_until_navigation_finishes(cx: &mut gpui::TestAppContext) {
        use crate::viewer::ToastKind;
        let data = tempfile::tempdir().unwrap();
        let (_repo, revision) = fixture(&[("lib.ts", "abc")]);
        State::for_repo(data.path()).save(data.path()).unwrap();
        cx.update(gpui_component::init);
        let (view, cx) = cx.add_window_view(|w, cx| Viewer::new(data.path().into(), w, cx));
        cx.run_until_parked();
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.review.root = revision.repo;
                v.review.head = revision.commit;
                v.sync_snapshot(cx);
            })
        });
        cx.run_until_parked();
        let target = Definition {
            path: "lib.ts".into(),
            range: Position { line: 0, utf16: 0 }..Position { line: 0, utf16: 3 },
        };
        for count in [0, 2, 1] {
            cx.update(|w, cx| {
                view.update(cx, |v, cx| {
                    v.hover.link.request = Some(Task::ready(()));
                    v.hover.link.progress = Some(Default::default());
                    v.click_definition(w, cx);
                })
            });
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(150));
            cx.update(|w, cx| {
                view.update(cx, |v, cx| {
                    let progress = |v: &mut Viewer, cx: &mut gpui::Context<Viewer>| {
                        v.review_toasts(cx)
                            .into_iter()
                            .find(|t| t.kind == ToastKind::DefinitionProgress)
                    };
                    let toast = progress(v, cx).unwrap();
                    assert_eq!(toast.message.as_ref(), "Preparing workspace…");
                    v.hover.link.targets = Some(vec![target.clone(); count]);
                    v.follow_definition(w, cx);
                    assert_eq!(v.definition_choices().is_some(), count > 1);
                    assert_eq!(
                        progress(v, cx).map(|t| (t.id, t.message)),
                        (count == 1).then_some((toast.id, "Opening definition…".into()))
                    );
                    if count != 1 {
                        v.cancel_definition();
                    }
                })
            });
            cx.run_until_parked();
            assert!(cx.update(|_, cx| view.read(cx).definition_message(cx).is_none()));
        }
        assert_eq!(
            cx.update(|_, cx| view.read(cx).selected_code()).as_deref(),
            Some("abc")
        );
    }

    #[gpui::test]
    fn definition_jobs_follow_the_hover_and_revision(cx: &mut gpui::TestAppContext) {
        let data = tempfile::tempdir().unwrap();
        let (_old, a) = fixture(&[("a.ts", "const old = 1;"), ("b.ts", "const b = 1;")]);
        let (_new, b) = fixture(&[("a.ts", "const new = 2;")]);
        let target = |path: &str| Definition {
            path: path.into(),
            range: Position { line: 0, utf16: 6 }..Position { line: 0, utf16: 9 },
        };
        State::for_repo(data.path()).save(data.path()).unwrap();
        cx.update(gpui_component::init);
        let (view, cx) = cx.add_window_view(|w, cx| Viewer::new(data.path().into(), w, cx));
        cx.run_until_parked();
        let revision = (a.repo.clone(), a.commit.clone());
        let request = cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.review.root = a.repo;
                v.review.head = a.commit;
                v.sync_snapshot(cx);
                assert!(v.files.listing);
                v.hover.link.request = Some(Task::ready(()));
                v.prefetch_definition(target("a.ts"), cx);
                let token = v.preparing_file.clone();
                for _ in 0..30 {
                    v.prefetch_definition(target("b.ts"), cx);
                    assert!(v.preparing_file.ptr_eq(&token));
                }
                v.files.request_listing(&revision)
            })
        });
        cx.run_until_parked();
        let listing = request.load().unwrap();
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                assert!(v.has_prefetched_definition() && !v.files.enabled);
                assert!(!v.files.listing);
                let path = std::path::Path::new("a.ts");
                assert!(std::ptr::eq(
                    v.files.entry(path).unwrap(),
                    listing.entry(path).unwrap()
                ));
                v.definition_modifier(false, w, cx);
                assert!(!v.has_prefetched_definition() && !v.definition_pending());
                assert!(v.toasts.definition().is_none() && v.files.tabs.is_empty());
                v.prefetch_definition(target("b.ts"), cx);
            })
        });
        cx.run_until_parked();
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                let shared = v.files.request_listing(&revision).load().unwrap();
                assert!(Arc::ptr_eq(&listing, &shared));
                v.hover.reset();
                v.prefetch_definition(target("a.ts"), cx);
                let token = v.preparing_file.clone();
                v.open_definition(target("a.ts"), w, cx);
                assert!(v.definition_pending() && v.preparing_file.ptr_eq(&token));
                // The queued jump cannot outlive a revision change.
                v.review.root = b.repo;
                v.review.head = b.commit;
            })
        });
        cx.run_until_parked();
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                assert!(
                    !v.files.enabled && v.files.tabs.is_empty() && v.toasts.definition().is_none()
                );
                v.open_definition(target("a.ts"), w, cx);
            })
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                assert_eq!(v.selected_code().as_deref(), Some("new"));
                v.prefetch_definition(target("a.ts"), cx);
                assert!(!v.has_prefetched_definition());
            })
        });
    }

    #[test]
    fn definition_columns_respect_utf16_surrogate_pairs() {
        let line = "🦀λabc";
        assert_eq!(byte_at_utf16(line, 0), Some(0));
        assert_eq!(byte_at_utf16(line, 1), None);
        assert_eq!(byte_at_utf16(line, 2), Some(4));
        assert_eq!(byte_at_utf16(line, 3), Some(6));
        assert_eq!(byte_at_utf16(line, 6), Some(line.len()));
        assert_eq!(byte_at_utf16(line, 7), None);
    }
}
