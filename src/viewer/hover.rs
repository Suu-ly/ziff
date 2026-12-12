use super::*;
use crate::hover::{self, Block, Position, Request, Revision, Sessions};

#[derive(Default)]
pub(crate) struct HoverState {
    warmed: Option<(Revision, PathBuf)>,
    warm_task: Option<Task<()>>,
    pub error: Option<String>,
    sessions: Sessions,
    key: Option<Pos>,
    pointer: Option<Point<Pixels>>,
    pub anchor: Point<Pixels>,
    pub content: Vec<Block>,
    pub generation: u64,
    scroll: Option<ListOffset>,
    task: Option<Task<()>>,
    leave: Option<Task<()>>,
}

impl HoverState {
    pub fn reset(&mut self) {
        self.key = None;
        self.generation += 1;
        self.task = None;
        self.leave = None;
        self.scroll = None;
        self.content.clear();
        self.pointer = None;
    }
    pub fn accept_revision(&mut self, review: &Review) {
        self.reset();
        self.sessions
            .retain(&review.root, [&review.head, &review.base]);
    }
    pub fn track_pointer(&mut self, point: Point<Pixels>) {
        self.pointer = Some(point);
        self.leave = None;
    }
}

impl Viewer {
    pub(super) fn server_changed(&mut self, cx: &mut Context<Self>) {
        if matches!(
            self.language_server.read(cx).status,
            hover::install::Status::Ready(_)
        ) {
            self.warm_active_hover(cx);
        } else if !matches!(
            self.language_server.read(cx).status,
            hover::install::Status::Installing(_)
        ) {
            self.hover.reset();
            self.hover.warmed = None;
            self.hover.warm_task = None;
            self.hover.error = None;
            self.hover.sessions = Sessions::default();
        }
        cx.notify();
    }

    fn active_hover_document(&self) -> Option<(Revision, PathBuf)> {
        let (path, commit) = if self.files.enabled {
            self.files.text()?;
            (&self.files.tab()?.path, &self.review.head)
        } else {
            let file = self.review.files.get(self.active_file?)?;
            if file.binary {
                return None;
            }
            if file.status == 'D' || (file.status == 'R' && hover::language(&file.path).is_none()) {
                (&file.before, &self.review.base)
            } else {
                (&file.path, &self.review.head)
            }
        };
        hover::language(path)?;
        Some((
            Revision {
                repo: self.review.root.clone(),
                commit: commit.clone(),
            },
            path.clone(),
        ))
    }

    pub(super) fn warm_active_hover(&mut self, cx: &mut Context<Self>) {
        let Some(document) = self.active_hover_document() else {
            return;
        };
        self.language_server.update(cx, |s, cx| s.on_first_use(cx));
        let hover::install::Status::Ready(tools) = &self.language_server.read(cx).status else {
            return;
        };
        if self.hover.warmed.as_ref() == Some(&document) {
            return;
        }
        self.hover.warmed = Some(document.clone());
        let (revision, path) = document;
        let rx = self.hover.sessions.request(
            revision,
            tools,
            Request {
                path,
                position: None,
                symbol: None,
            },
        );
        self.hover.warm_task = Some(cx.spawn(async move |_, _| {
            let _ = rx.recv().await;
        }));
    }
    pub(crate) fn hover_code(
        &mut self,
        pos: Pos,
        layout: &TextLayout,
        point: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.selection_drag.is_some() || self.picker.is_some() || self.diff_menu.is_some() {
            return;
        }
        let f = self.code_file(pos.file);
        let path = if pos.side == Side::Base {
            &f.before
        } else {
            &f.path
        };
        if hover::language(path).is_none() {
            return;
        }
        let line = &f.lines[pos.line];
        let Ok(byte) = layout.index_for_position(point) else {
            return;
        };
        let byte = line.text.floor_char_boundary(byte.min(line.text.len()));
        let identifier = |c: char| c == '$' || unicode_ident::is_xid_continue(c);
        if !line.text[byte..].chars().next().is_some_and(identifier) {
            return;
        }
        let start = line.text[..byte].trim_end_matches(identifier).len();
        let key = Pos { byte: start, ..pos };
        if self.hover.key == Some(key) {
            self.hover.track_pointer(point);
            return;
        }
        let Some(line_number) = pos.side.number(line) else {
            return;
        };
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
        let request = Request {
            path: path.clone(),
            position: Some(at(
                start_utf16 + line.text[start..byte].encode_utf16().count()
            )),
            symbol: Some(at(start_utf16)..at(start_utf16 + length)),
        };
        let commit = match pos.side {
            Side::Base => &self.review.base,
            Side::Source => &self.review.head,
        };
        let revision = Revision {
            repo: self.review.root.clone(),
            commit: commit.clone(),
        };
        let Some(ready) = self.language_server.update(cx, |s, cx| s.ready(cx)) else {
            return;
        };
        let glyph = layout.position_for_index(byte).unwrap_or(point);
        let anchor = gpui::point(point.x, glyph.y + layout.line_height());
        self.hover.reset();
        self.hover.key = Some(key);
        self.hover.anchor = anchor;
        self.hover.track_pointer(point);
        self.hover.scroll = Some(self.document_scroll().logical_scroll_top());
        let generation = self.hover.generation;
        self.hover.task = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(75))
                .await;
            let display_deadline = cx.background_executor().timer(Duration::from_millis(75));
            let Ok(tools) = ready.recv().await else {
                return;
            };
            let Ok(Some(rx)) = view.update(cx, |v, _| {
                (v.hover.generation == generation)
                    .then(|| v.hover.sessions.request(revision, &tools, request))
            }) else {
                return;
            };
            let text = match rx.recv().await {
                Ok(Ok(Some(text))) => text,
                Ok(Err(error)) => {
                    let _ = view.update(cx, |v, cx| {
                        if v.hover.generation == generation {
                            v.hover.error = Some(format!("Hover unavailable: {error}"));
                            cx.notify();
                        }
                    });
                    return;
                }
                _ => return,
            };
            let content = cx
                .background_executor()
                .spawn(async move { hover::blocks(&text) })
                .await;
            display_deadline.await;
            let _ = view.update(cx, |v, cx| {
                if v.hover.generation == generation && !v.hover_scrolled() {
                    v.hover.error = None;
                    v.hover.content = content;
                    cx.notify();
                }
            });
        }));
        cx.notify();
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
        if self.hover.key.is_none()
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
