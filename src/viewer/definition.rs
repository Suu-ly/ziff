use super::*;
use crate::lsp::byte_at_utf16;
use crate::{
    lsp::{Definition, DefinitionService},
    snapshot::{self, Document, Listing},
};
use std::ops::Range;

const NOTICE_DURATION: Duration = Duration::from_secs(3);

pub(crate) struct DefinitionNotice {
    pub message: SharedString,
    _timer: Task<()>,
}

#[derive(Default)]
pub(super) struct Link {
    request: Option<Task<()>>,
    targets: Option<Vec<Definition>>,
    pub(super) clicked: bool,
    prefetch: Option<Preparation>,
}

struct Destination {
    line: usize,
    bytes: Range<usize>,
}

impl Destination {
    fn resolve(target: &Definition, document: &Document) -> Option<Self> {
        let Document::Text(file, _) = document else {
            return None;
        };
        let range = &target.range;
        let line = range.start.line;
        let text = &file.lines.get(line)?.text;
        let start = byte_at_utf16(text, range.start.utf16)?;
        let end = if range.end.line == line {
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
        Some(Self {
            line,
            bytes: start..end,
        })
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
        if side != Side::Source
            || key.side != side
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
        if self.hover.link.request.is_some()
            || !self.hover.key.is_some_and(|k| k.side == Side::Source)
        {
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
                (v.hover.generation == generation)
                    .then(|| v.hover.sessions.definitions(&tools, symbol))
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

    pub(crate) fn follow_definition(&mut self, w: &mut Window, cx: &mut Context<Self>) {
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
            _ => cx.notify(),
        }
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
        self.definition_notice = None;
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
        let timeout = cx.background_executor().timer(NOTICE_DURATION);
        let timer = cx.spawn(async move |view, cx| {
            timeout.await;
            let _ = view.update(cx, |v, cx| {
                v.definition_notice = None;
                cx.notify();
            });
        });
        self.definition_notice = Some(DefinitionNotice {
            message: message.into(),
            _timer: timer,
        });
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
        let revision = (self.review.root.clone(), self.review.head.clone());
        if self.preparing_file.upgrade().is_some()
            || self.definition_pending()
            || self.hover.link.prefetch.is_some()
            || (self.indexed(&revision) && self.loaded_document(&target).is_some())
        {
            return;
        }
        self.hover.link.prefetch = self.prepare_definition(target, revision, cx);
    }

    pub(crate) fn open_definition(
        &mut self,
        target: Definition,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let revision = (self.review.root.clone(), self.review.head.clone());
        let prefetched = self.hover.link.prefetch.take().filter(|job| {
            job.target == target
                && job.revision == revision
                && job.generation == self.files.generation
        });
        self.hover.reset();
        self.cancel_definition();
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
        self.definition_jump = Some(cx.spawn_in(w, async move |view, cx| {
            let prepared = job.work.await;
            let _ = cx.update(|w, cx| {
                view.update(cx, |v, cx| {
                    v.definition_jump = None;
                    let scroll = v.document_scroll().logical_scroll_top();
                    if v.files.generation != job.generation
                        || v.review.root != job.revision.0
                        || v.review.head != job.revision.1
                        || scroll.item_ix != origin.item_ix
                        || (scroll.offset_in_item - origin.offset_in_item).abs() > px(1.)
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
                            let previous = v.files.begin_listing(job.revision);
                            cx.background_spawn(async move { drop(previous) }).detach();
                        }
                        v.files.tree.set_zoom(v.state.zoom);
                        v.files.accept(listing);
                        v.sync_tab_headers(cx);
                    }
                    v.show_prepared_file(&job.target.path, Some(document.clone()), w, cx);
                    v.select_definition(dest, w, cx);
                    v.highlight_destination(document, cx);
                })
            });
        }));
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
        let Destination { line, bytes } = dest;
        let pos = Pos {
            file: 0,
            line,
            side: Side::Source,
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
        self.center_match = Some(Rc::new(MatchGeometry {
            row: line,
            last_row: line,
            definition: Some(bytes),
            ..Default::default()
        }));
        w.focus(&self.focus);
        cx.notify();
    }
}
#[cfg(test)]
mod tests {
    use super::{Definition, State, Viewer, byte_at_utf16};
    use crate::lsp::{Position, tests::fixture};
    use gpui::Task;
    use std::sync::Arc;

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
    fn definition_jobs_follow_the_hover_and_revision(cx: &mut gpui::TestAppContext) {
        let data = tempfile::tempdir().unwrap();
        let (_old, a) = fixture(&[("a.ts", "const old = 1;"), ("b.ts", "const b = 1;")]);
        let (_new, b) = fixture(&[("a.ts", "const new = 2;")]);
        let target = |path: &str| Definition {
            path: path.into(),
            range: Position { line: 0, utf16: 6 }..Position { line: 0, utf16: 9 },
        };
        State {
            repo: data.path().into(),
            ..Default::default()
        }
        .save(data.path())
        .unwrap();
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
                assert!(v.definition_notice.is_none() && v.files.tabs.is_empty());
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
                    !v.files.enabled && v.files.tabs.is_empty() && v.definition_notice.is_none()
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
