use super::*;
use crate::lsp::{
    DocumentKey, HoverContent, HoverService, LanguageAdapter, Position, Revision, ServerRegistry,
    Symbol, install::Status,
};

pub(super) const HOVER_DELAY: Duration = Duration::from_millis(75);

#[derive(Clone, Copy)]
pub(crate) struct CodeWord {
    key: Pos,
    byte: usize,
    adapter: LanguageAdapter,
}

pub(crate) struct CodePointer {
    pub pos: Pos,
    pub point: Point<Pixels>,
    pub command: bool,
    pub click: bool,
}

#[derive(Default)]
pub(crate) struct HoverState {
    warmed: Option<DocumentKey>,
    warm_task: Option<Task<()>>,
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
    pub fn accept_revision(&mut self, review: &Review) {
        self.reset();
        self.warm_task = None;
        self.warmed = None;
        self.sessions
            .retain(&review.root, [&review.head, &review.base]);
    }
    pub fn track_pointer(&mut self, point: Point<Pixels>) {
        self.pointer = Some(point);
        self.leave = None;
    }
}

impl Viewer {
    pub(super) fn server_changed(&mut self, adapter: LanguageAdapter, cx: &mut Context<Self>) {
        if matches!(
            self.language_servers[&adapter].read(cx).status,
            Status::Removed | Status::Failed(_)
        ) {
            self.hover.sessions.remove(adapter);
            if self
                .hover
                .symbol
                .as_ref()
                .is_some_and(|symbol| symbol.document.adapter() == Some(adapter))
            {
                self.hover.reset();
            }
            if self
                .hover
                .warmed
                .as_ref()
                .is_some_and(|d| d.adapter() == Some(adapter))
            {
                self.hover.warmed = None;
                self.hover.warm_task = None;
            }
            self.hover.errors.remove(&adapter);
        }
        cx.notify();
    }

    fn active_hover_document(&self) -> Option<DocumentKey> {
        let (path, commit) = if self.files.enabled {
            self.files.text()?;
            (&self.files.tab()?.path, &self.review.head)
        } else {
            let file = self.review.files.get(self.active_file?)?;
            if file.binary {
                return None;
            }
            if file.status == 'D'
                || (file.status == 'R' && LanguageAdapter::detect(&file.path).is_none())
            {
                (&file.before, &self.review.base)
            } else {
                (&file.path, &self.review.head)
            }
        };
        LanguageAdapter::detect(path)?;
        Some(DocumentKey {
            revision: Revision {
                repo: self.review.root.clone(),
                commit: commit.clone(),
            },
            path: path.clone(),
        })
    }

    pub(super) fn warm_active_hover(&mut self, cx: &mut Context<Self>) {
        let document = self.active_hover_document();
        if self.hover.warmed == document {
            return;
        }
        self.hover.warm_task = None;
        self.hover.warmed = document.clone();
        let Some(document) = document else { return };
        let Some(adapter) = document.adapter() else {
            return;
        };
        self.hover.warm_task = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let Ok(Some(ready)) = view.update(cx, |v, cx| {
                if v.active_hover_document().as_ref() != Some(&document) {
                    return None;
                }
                v.language_servers[&adapter].update(cx, |s, cx| s.ready(cx))
            }) else {
                return;
            };
            let Ok(tools) = ready.recv().await else {
                return;
            };
            let Ok(Some(rx)) = view.update(cx, |v, _| {
                (v.active_hover_document().as_ref() == Some(&document))
                    .then(|| v.hover.sessions.warm(&tools, document))
            }) else {
                return;
            };
            if let Ok(Err(error)) = rx.recv().await {
                let _ = view.update(cx, |v, cx| {
                    v.hover.warmed = None;
                    v.hover.errors.insert(adapter, error);
                    cx.notify();
                });
            }
        }));
    }
    pub(crate) fn hover_code(
        &mut self,
        pointer: CodePointer,
        layout: &TextLayout,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let CodePointer {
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
        if click {
            self.definition_jump = None;
        }
        let Some(word) = self.code_word_at(pos, layout, point) else {
            return;
        };
        if self.hover.key != Some(word.key) {
            let glyph = layout.position_for_index(word.byte).unwrap_or(point);
            let anchor = gpui::point(point.x, glyph.y + layout.line_height());
            self.track_word(word, point, anchor);
            if (!command || pos.side != Side::Source)
                && let Some(symbol) = self.hover.symbol.clone()
            {
                self.schedule_hover(word.adapter, symbol, cx);
            }
            cx.notify();
        } else {
            self.hover.track_pointer(point);
        }
        if command && pos.side == Side::Source {
            self.preview_definition(w, cx);
            if click {
                self.follow_definition(w, cx);
            }
        }
    }

    pub(crate) fn code_word_at(
        &self,
        pos: Pos,
        layout: &TextLayout,
        point: Point<Pixels>,
    ) -> Option<CodeWord> {
        let f = self.code_file(pos.file);
        let path = if pos.side == Side::Base {
            &f.before
        } else {
            &f.path
        };
        let (adapter, _) = LanguageAdapter::detect(path)?;
        let line = &f.lines[pos.line];
        let byte = layout.index_for_position(point).ok()?;
        let byte = line.text.floor_char_boundary(byte.min(line.text.len()));
        let identifier = |c: char| c == '$' || unicode_ident::is_xid_continue(c);
        if !line.text[byte..].chars().next().is_some_and(identifier) {
            return None;
        }
        let start = line.text[..byte].trim_end_matches(identifier).len();
        let key = Pos { byte: start, ..pos };
        Some(CodeWord { key, byte, adapter })
    }

    pub(crate) fn can_define(&self, word: CodeWord, cx: &App) -> bool {
        word.key.side == Side::Source
            && !matches!(
                self.language_servers[&word.adapter].read(cx).status,
                Status::Removed | Status::Failed(_)
            )
    }

    pub(crate) fn go_to_word(
        &mut self,
        word: CodeWord,
        point: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.track_word(word, point, point);
        self.preview_definition(w, cx);
        self.follow_definition(w, cx);
    }

    fn track_word(&mut self, word: CodeWord, point: Point<Pixels>, anchor: Point<Pixels>) {
        let CodeWord { key, byte, .. } = word;
        let pos = key;
        let start = key.byte;
        let f = self.code_file(pos.file);
        let path = if pos.side == Side::Base {
            &f.before
        } else {
            &f.path
        };
        let line = &f.lines[pos.line];
        let Some(line_number) = pos.side.number(line) else {
            return;
        };
        let identifier = |c: char| c == '$' || unicode_ident::is_xid_continue(c);
        let start_utf16 = line.text[..start].encode_utf16().count();
        let token = &line.text[start..];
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
                revision: Revision {
                    repo: self.review.root.clone(),
                    commit: commit.clone(),
                },
                path: path.clone(),
            },
            position: at(start_utf16 + line.text[start..byte].encode_utf16().count()),
            range: at(start_utf16)..at(start_utf16 + length),
        };
        let end_byte = start
            + token
                .chars()
                .take_while(|c| identifier(*c))
                .map(char::len_utf8)
                .sum::<usize>();
        self.hover.reset();
        self.hover.key = Some(key);
        self.hover.end_byte = end_byte;
        self.hover.symbol = Some(symbol);
        self.hover.anchor = anchor;
        self.hover.track_pointer(point);
        self.hover.scroll = Some(self.document_scroll().logical_scroll_top());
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
            let Ok(Some(ready)) = view.update(cx, |v, cx| {
                v.language_servers[&adapter].update(cx, |s, cx| s.ready(cx))
            }) else {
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
