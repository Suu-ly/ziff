use super::*;
use crate::cards::CardFrame;
use crate::lsp::{
    DocumentKey, HoverContent, HoverService, LanguageAdapter, Position, Revision, ServerRegistry,
    Symbol, install::Status,
};

const SCROLL_DELAY: Duration = Duration::from_millis(150);
pub(super) const WARM_DELAY: Duration = Duration::from_millis(300);
pub(super) const HOVER_DELAY: Duration = Duration::from_millis(75);

fn identifier(c: char) -> bool {
    c == '$' || unicode_ident::is_xid_continue(c)
}

#[derive(Clone, Copy)]
pub(crate) struct CodeWord {
    document: DocumentTarget,
    pub(super) key: Pos,
    byte: usize,
    pub(super) adapter: LanguageAdapter,
}

pub(crate) struct CodePointer {
    pub document: DocumentTarget,
    pub pos: Pos,
    pub point: Point<Pixels>,
    pub command: bool,
    pub click: bool,
}

struct Warmup {
    document: DocumentKey,
    waiting_for_delay: bool,
    _task: Task<()>,
}

#[derive(Default)]
pub(crate) struct HoverState {
    pub(super) occurrences: super::occurrences::Occurrences,
    pub(super) deprecations: super::deprecations::Deprecations,
    first_diff_frame: bool,
    warmup: Option<Warmup>,
    pub errors: HashMap<LanguageAdapter, String>,
    pub(super) sessions: ServerRegistry,
    pub(super) symbol: Option<Symbol>,
    pub(super) link: super::definition::Link,
    pub(super) end_byte: usize,
    pub(super) key: Option<Pos>,
    pointer: Option<Point<Pixels>>,
    pub anchor: Point<Pixels>,
    pub content: HoverContent,
    pub generation: u64,
    scroll: Option<ListOffset>,
    pub(super) task: Option<Task<()>>,
    leave: Option<Task<()>>,
}

impl HoverState {
    pub fn reset(&mut self) {
        self.key = None;
        self.generation += 1;
        self.task = None;
        self.leave = None;
        self.scroll = None;
        self.content = Default::default();
        self.symbol = None;
        self.link = Default::default();
        self.pointer = None;
    }
    pub(super) fn cancel_preparation(&mut self) {
        self.warmup = None;
        self.sessions.cancel_preparation();
    }

    pub fn accept_revision(&mut self, review: &Review) {
        self.reset();
        self.occurrences.clear();
        self.deprecations.accept_revision(review);
        self.first_diff_frame = true;
        self.warmup = None;
        self.sessions.retain(
            [&review.head, &review.base].map(|commit| Revision::for_review(review, commit)),
        );
    }
    pub fn track_pointer(&mut self, point: Point<Pixels>) {
        self.pointer = Some(point);
        self.leave = None;
    }
}

impl Revision {
    pub(super) fn for_review(review: &Review, commit: &str) -> Self {
        Self {
            repo: review.revision_root(commit).to_owned(),
            commit: commit.into(),
        }
    }
}

impl Viewer {
    pub(super) fn server_changed(&mut self, adapter: LanguageAdapter, cx: &mut Context<Self>) {
        self.update_server_notice(adapter, cx);
        if matches!(
            self.language_servers[&adapter].read(cx).status,
            Status::Missing | Status::Removed | Status::Failed(_)
        ) {
            self.hover.occurrences.remove_server(adapter);
            self.hover.sessions.remove(adapter);
            if adapter == LanguageAdapter::TypeScript {
                self.hover.deprecations = Default::default();
            }
            if self
                .hover
                .symbol
                .as_ref()
                .is_some_and(|symbol| symbol.document.adapter() == Some(adapter))
            {
                if self.hover.link.clicked
                    && matches!(
                        self.language_servers[&adapter].read(cx).status,
                        Status::Missing
                    )
                {
                    self.missing_server(adapter, cx);
                }
                self.hover.reset();
            }
            if self
                .hover
                .warmup
                .as_ref()
                .is_some_and(|warmup| warmup.document.adapter() == Some(adapter))
            {
                self.hover.warmup = None;
            }
            self.hover.errors.remove(&adapter);
        }
        cx.notify();
    }

    fn visible_source(
        &self,
        cards: &[CardFrame],
        viewport: Bounds<Pixels>,
        cx: &App,
    ) -> Option<usize> {
        let mut best = None;
        let mut largest = px(0.);
        for card in cards {
            let index = card.file;
            let file = &self.review.files[index];
            let height =
                card.bounds.bottom().min(viewport.bottom()) - card.bounds.top().max(viewport.top());
            if height <= px(0.)
                || file.binary
                || file.status == 'D'
                || self.collapsed.contains(&index)
                || self.previews.showing(index)
                || LanguageAdapter::detect(&file.path).is_none_or(|(adapter, _)| {
                    matches!(
                        self.language_servers[&adapter].read(cx).status,
                        Status::Missing | Status::Removed | Status::Failed(_)
                    )
                })
            {
                continue;
            }
            if self.active_file == Some(index) {
                return Some(index);
            }
            if height > largest {
                largest = height;
                best = Some(index);
            }
        }
        best
    }

    // Decide from the rows GPUI actually laid out. Tree selection alone may
    // point at a collapsed header, deleted file or an unsupported language.
    pub(crate) fn observe_visible_source(
        &mut self,
        cards: &[CardFrame],
        viewport: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.pending.is_some() || self.files.enabled {
            return;
        }
        let index = self.visible_source(cards, viewport, cx);
        let immediate = !cards.is_empty() && std::mem::take(&mut self.hover.first_diff_frame);
        let path = index.map(|i| self.review.files[i].path.as_path());
        let scheduled = self
            .hover
            .warmup
            .as_ref()
            .map(|w| w.document.path.as_path());
        if !immediate && scheduled == path {
            return;
        }
        let document = path.map(|path| self.source_document(path.to_owned()));
        self.schedule_warm(
            document,
            if immediate {
                Duration::ZERO
            } else {
                SCROLL_DELAY
            },
            cx,
        );
    }

    fn source_document(&self, path: PathBuf) -> DocumentKey {
        DocumentKey {
            revision: Revision::for_review(&self.review, &self.review.head),
            path,
        }
    }

    pub(super) fn warm_file_tab(&mut self, cx: &mut Context<Self>) {
        let document = self
            .files
            .tab()
            .filter(|tab| !self.files.cycling_tabs() && tab.text().is_some())
            .map(|tab| self.source_document(tab.path.clone()));
        // Start known tools as soon as the file is readable. Keep the dwell
        // before a preview can trigger discovery or a first-use installation.
        let installed = document
            .as_ref()
            .and_then(DocumentKey::adapter)
            .is_some_and(|adapter| {
                matches!(
                    self.language_servers[&adapter].read(cx).status,
                    Status::Ready(_)
                )
            });
        self.schedule_warm(
            document,
            if installed {
                Duration::ZERO
            } else {
                WARM_DELAY
            },
            cx,
        );
    }

    fn schedule_warm(
        &mut self,
        document: Option<DocumentKey>,
        delay: Duration,
        cx: &mut Context<Self>,
    ) {
        // An immediate request can skip a pending delay, but must leave
        // server setup and already submitted work alone.
        if let Some(current) = &self.hover.warmup
            && Some(&current.document) == document.as_ref()
            && (!current.waiting_for_delay || !delay.is_zero())
        {
            return;
        }
        self.hover.warmup = document.and_then(|document| Warmup::start(document, delay, cx));
    }
}

impl Warmup {
    fn start(document: DocumentKey, delay: Duration, cx: &mut Context<Viewer>) -> Option<Self> {
        let adapter = document.adapter()?;
        let key = document.clone();
        let task = cx.spawn(async move |view, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let Ok(Some(ready)) = view.update(cx, |v, cx| {
                let warmup = v.hover.warmup.as_mut()?;
                if warmup.document != document {
                    return None;
                }
                warmup.waiting_for_delay = false;
                v.server_ready(adapter, cx)
            }) else {
                return;
            };
            let Ok(tools) = ready.recv().await else {
                return;
            };
            let Ok(Some(rx)) = view.update(cx, |v, _| {
                (v.hover.warmup.as_ref()?.document == document)
                    .then(|| v.hover.sessions.warm(&tools, document))
            }) else {
                return;
            };
            if let Ok(Err(error)) = rx.recv().await {
                let _ = view.update(cx, |v, cx| {
                    v.hover.errors.insert(adapter, error);
                    cx.notify();
                });
            }
        });
        Some(Self {
            document: key,
            waiting_for_delay: !delay.is_zero(),
            _task: task,
        })
    }
}

impl Viewer {
    pub(crate) fn hover_code(
        &mut self,
        pointer: CodePointer,
        layout: &TextLayout,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let CodePointer {
            document,
            pos,
            point,
            command,
            click,
        } = pointer;
        if (self.hover.link.clicked && !click)
            || self.selection_drag.is_some()
            || self.picker.is_some()
            || self.diff_menu.is_some()
        {
            return;
        }
        // A click on the current line supersedes a pending jump even between words.
        if click && document.line(self, pos).is_some() && self.definition_jump.take().is_some() {
            cx.notify();
        }
        let Some(word) = self.code_word_at(document, pos, layout, point) else {
            if click && self.hover.link.clicked && document.line(self, pos).is_some() {
                self.dismiss_hover(cx);
            }
            return;
        };
        if self.hover.key != Some(word.key) {
            let glyph = layout.position_for_index(word.byte).unwrap_or(point);
            let anchor = gpui::point(point.x, glyph.y + layout.line_height());
            if !self.track_word(word, point, anchor) {
                return;
            }
            if !command && let Some(symbol) = self.hover.symbol.clone() {
                self.schedule_hover(word.adapter, symbol, cx);
            }
            cx.notify();
        } else {
            self.hover.track_pointer(point);
        }
        if command {
            if click
                && matches!(
                    self.language_servers[&word.adapter].read(cx).status,
                    Status::Missing
                )
            {
                self.missing_server(word.adapter, cx);
                return;
            }
            self.preview_definition(w, cx);
            if click {
                self.click_definition(w, cx);
            }
        }
    }

    pub(crate) fn code_word_at(
        &self,
        document: DocumentTarget,
        pos: Pos,
        layout: &TextLayout,
        point: Point<Pixels>,
    ) -> Option<CodeWord> {
        let byte = layout.index_for_position(point).ok()?;
        self.code_word_at_byte(document, Pos { byte, ..pos })
    }

    pub(super) fn selected_code_word(&self, document: DocumentTarget) -> Option<CodeWord> {
        let (a, b) = self.selection?;
        if a.file != b.file || a.side != b.side || a.line != b.line || a == b {
            return None;
        }
        let (start, end) = if a.byte < b.byte { (a, b) } else { (b, a) };
        let line = document.line(self, start)?;
        if !line.text.get(start.byte..end.byte)?.chars().all(identifier) {
            return None;
        }
        self.code_word_at_byte(document, start)
    }

    fn code_word_at_byte(&self, document: DocumentTarget, pos: Pos) -> Option<CodeWord> {
        let f = document.file(self, pos.file)?;
        let path = if pos.side == Side::Base {
            &f.before
        } else {
            &f.path
        };
        let (adapter, _) = LanguageAdapter::detect(path)?;
        let line = f.lines.get(pos.line)?;
        pos.side.number(line)?;
        let byte = line.text.floor_char_boundary(pos.byte.min(line.text.len()));
        if !line.text[byte..].chars().next().is_some_and(identifier) {
            return None;
        }
        let start = line.text[..byte].trim_end_matches(identifier).len();
        let key = Pos { byte: start, ..pos };
        Some(CodeWord {
            document,
            key,
            byte,
            adapter,
        })
    }

    pub(crate) fn missing_server(&mut self, adapter: LanguageAdapter, cx: &mut Context<Self>) {
        self.server_notices.dismiss(adapter, cx);
        self.definition_warning(
            format!(
                "{} unavailable. See Settings → Language servers.",
                adapter.name()
            ),
            cx,
        );
    }

    pub(crate) fn can_define(&self, word: CodeWord, cx: &App) -> bool {
        !matches!(
            self.language_servers[&word.adapter].read(cx).status,
            Status::Missing | Status::Removed | Status::Failed(_)
        )
    }

    pub(crate) fn go_to_word(
        &mut self,
        word: CodeWord,
        point: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.track_word(word, point, point) {
            self.clear_occurrences(cx);
            self.preview_definition(w, cx);
            self.follow_definition(w, cx);
        }
    }

    pub(super) fn symbol_for_word(&self, word: CodeWord) -> Option<(Symbol, usize)> {
        let pos = word.key;
        let start = pos.byte;
        let f = word.document.file(self, pos.file)?;
        let path = if pos.side == Side::Base {
            &f.before
        } else {
            &f.path
        };
        let line = f.lines.get(pos.line)?;
        let line_number = pos.side.number(line)?;
        let start_utf16 = line.text.get(..start)?.encode_utf16().count();
        let token = line.text.get(start..)?;
        let length = token
            .chars()
            .take_while(|c| identifier(*c))
            .map(char::len_utf16)
            .sum::<usize>();
        let at = |utf16| Position {
            line: line_number - 1,
            utf16,
        };
        let commit = match pos.side {
            Side::Base => &self.review.base,
            Side::Source => &self.review.head,
        };
        let symbol = Symbol {
            document: DocumentKey {
                revision: Revision::for_review(&self.review, commit),
                path: path.clone(),
            },
            position: at(start_utf16 + line.text.get(start..word.byte)?.encode_utf16().count()),
            range: at(start_utf16)..at(start_utf16 + length),
        };
        let end_byte = start
            + token
                .chars()
                .take_while(|c| identifier(*c))
                .map(char::len_utf8)
                .sum::<usize>();
        Some((symbol, end_byte))
    }

    fn track_word(&mut self, word: CodeWord, point: Point<Pixels>, anchor: Point<Pixels>) -> bool {
        let Some((symbol, end_byte)) = self.symbol_for_word(word) else {
            return false;
        };
        self.hover.reset();
        self.hover.key = Some(word.key);
        self.hover.end_byte = end_byte;
        self.hover.symbol = Some(symbol);
        self.hover.anchor = anchor;
        self.hover.track_pointer(point);
        self.hover.scroll = Some(self.document_scroll().logical_scroll_top());
        true
    }

    pub(super) fn schedule_hover(
        &mut self,
        adapter: LanguageAdapter,
        symbol: Symbol,
        cx: &mut Context<Self>,
    ) {
        let generation = self.hover.generation;
        self.hover.task = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(HOVER_DELAY).await;
            let deadline = cx.background_executor().timer(HOVER_DELAY);
            let Ok(Some(ready)) = view.update(cx, |v, cx| v.server_ready(adapter, cx)) else {
                return;
            };
            let Ok(tools) = ready.recv().await else {
                return;
            };
            let Ok(Some(rx)) = view.update(cx, |v, _| {
                (v.hover.generation == generation).then(|| v.hover.sessions.hover(&tools, symbol))
            }) else {
                return;
            };
            let Ok(reply) = rx.recv().await else { return };
            deadline.await;
            let _ = view.update(cx, |v, cx| {
                if v.hover.generation != generation || v.hover_scrolled() {
                    return;
                }
                match reply {
                    Ok(content) => {
                        v.hover.errors.remove(&adapter);
                        v.hover.content = content;
                    }
                    Err(error) => {
                        v.hover.errors.insert(adapter, error);
                    }
                }
                cx.notify();
            });
        }));
    }

    fn hover_scrolled(&self) -> bool {
        let current = self.document_scroll().logical_scroll_top();
        self.hover.scroll.is_some_and(|top| {
            top.item_ix != current.item_ix || top.offset_in_item != current.offset_in_item
        })
    }
    pub(crate) fn dismiss_scrolled_hover(&mut self, cx: &mut Context<Self>) {
        if let Some(jump) = &self.definition_jump
            && jump.scrolled(self.document_scroll().logical_scroll_top())
        {
            self.definition_jump = None;
            cx.notify();
        }
        if self.hover_scrolled() {
            self.dismiss_hover(cx);
        }
    }
    pub(crate) fn dismiss_hover(&mut self, cx: &mut Context<Self>) -> bool {
        if self.hover.key.is_none() {
            return false;
        }
        self.hover.reset();
        cx.notify();
        true
    }
    pub(crate) fn pointer_left_code(&mut self, point: Point<Pixels>, cx: &mut Context<Self>) {
        if self.hover.link.clicked
            || self.hover.key.is_none()
            || self.hover.pointer == Some(point)
            || self.hover.leave.is_some()
        {
            return;
        }
        if self.hover.content.is_empty() {
            self.dismiss_hover(cx);
        } else {
            self.hover.leave = Some(cx.spawn(async move |view, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let _ = view.update(cx, |v, cx| {
                    v.dismiss_hover(cx);
                });
            }));
        }
    }
}
