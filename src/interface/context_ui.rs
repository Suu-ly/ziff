use super::*;
use crate::editor::EditorTarget;

#[derive(Clone, Copy)]
pub(super) struct DiffLocation {
    pub file: usize,
    pub side: Side,
    pub line: usize,
}

impl DiffLocation {
    pub(super) fn header(file: usize, status: char) -> Self {
        Self {
            file,
            side: if status == 'D' {
                Side::Base
            } else {
                Side::Source
            },
            line: 1,
        }
    }

    pub(super) fn secondary_click(
        self,
        cx: &Context<Viewer>,
    ) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        self.secondary_click_at(None, cx)
    }

    pub(super) fn secondary_click_at(
        self,
        code: Option<(usize, TextLayout)>,
        cx: &Context<Viewer>,
    ) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |viewer, event: &MouseDownEvent, w, cx| {
            if event.button == MouseButton::Right
                || (event.button == MouseButton::Left && event.modifiers.control)
            {
                w.prevent_default();
                cx.stop_propagation();
                let word = code
                    .as_ref()
                    .filter(|_| self.side == Side::Source)
                    .and_then(|(line, layout)| {
                        viewer.code_word_at(
                            Pos {
                                file: self.file,
                                side: self.side,
                                line: *line,
                                byte: 0,
                            },
                            layout,
                            event.position,
                        )
                    })
                    .filter(|word| viewer.can_define(*word, cx));
                viewer.open_diff_menu(self, word, event.position, w, cx);
            }
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    Definition,
    Open,
    Path,
    Find,
    Note,
    Copy,
}

pub(crate) struct DiffMenu {
    pub(crate) target: EditorTarget,
    word: Option<CodeWord>,
    items: Vec<Item>,
    position: Point<Pixels>,
    text: Option<String>,
    note_range: Option<(Pos, Pos)>,
    selected: usize,
    focus: FocusHandle,
    return_focus: Option<FocusHandle>,
}

impl DiffMenu {
    fn enabled(&self, item: Item) -> bool {
        item != Item::Note || self.note_range.is_some()
    }

    fn navigate(&mut self, delta: isize) {
        let items = &self.items;
        loop {
            self.selected =
                (self.selected as isize + delta).rem_euclid(items.len() as isize) as usize;
            if self.enabled(items[self.selected]) {
                break;
            }
        }
    }
}

impl Viewer {
    fn open_diff_menu(
        &mut self,
        location: DiffLocation,
        word: Option<CodeWord>,
        position: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.selected_code().filter(|text| !text.is_empty());
        let note_range = if self.files.enabled {
            None
        } else if self.selected_diff.is_some() {
            self.selected_diff
                .and_then(|file| self.file_selection_range(file))
        } else {
            self.selection
        };
        let mut items = if text.is_none() {
            vec![Item::Open, Item::Path]
        } else if self.files.enabled {
            vec![Item::Find]
        } else {
            vec![Item::Find, Item::Note]
        };
        if word.is_some() {
            items.push(Item::Definition);
        }
        if text.is_some() {
            items.push(Item::Copy);
        }
        let focus = cx.focus_handle();
        let return_focus = w.focused(cx);
        self.selection_drag = None;
        self.cancel_definition();
        self.hover.reset();
        self.diff_menu = Some(DiffMenu {
            word,
            target: EditorTarget::from_review(
                &self.review,
                self.code_file(location.file),
                location.side == Side::Base,
                location.line,
            ),
            items,
            position,
            text,
            note_range,
            selected: 0,
            focus: focus.clone(),
            return_focus,
        });
        w.focus(&focus);
        cx.notify();
    }

    fn take_diff_menu(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Option<DiffMenu> {
        let menu = self.diff_menu.take()?;
        w.focus(menu.return_focus.as_ref().unwrap_or(&self.focus));
        cx.notify();
        Some(menu)
    }

    pub(crate) fn dismiss_diff_menu(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.take_diff_menu(w, cx);
    }

    fn perform_menu_item(&mut self, item: Item, w: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.take_diff_menu(w, cx) else {
            return;
        };
        match item {
            Item::Definition => {
                if let Some(word) = menu.word {
                    self.go_to_word(word, menu.position, w, cx);
                }
            }
            Item::Open => self.open_target(menu.target, cx),
            Item::Path => {
                cx.write_to_clipboard(ClipboardItem::new_string(
                    menu.target.path.to_string_lossy().into_owned(),
                ));
            }
            Item::Find => self.show_find(menu.text, w, cx),
            Item::Note => {
                if let Some(range) = menu.note_range {
                    self.begin_range_note(range, w, cx);
                }
            }
            Item::Copy => {
                if let Some(text) = menu.text {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
            }
        }
    }

    pub(super) fn context_overlay(
        &self,
        menu: &DiffMenu,
        w: &mut Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let p = self.colors;
        let panel = column()
            .id("diff-context-menu")
            .debug_selector(|| "Diff context menu".into())
            .track_focus(&menu.focus)
            .w(dp(240.))
            .max_w_full()
            .p(dp(4.))
            .rounded(dp(12.))
            .bg(rgb(p.layer))
            .shadow_lg()
            .occlude()
            .capture_key_down(cx.listener(|v, event: &KeyDownEvent, w, cx| {
                let Some(menu) = &mut v.diff_menu else { return };
                match event.keystroke.key.as_str() {
                    "down" => menu.navigate(1),
                    "up" => menu.navigate(-1),
                    "enter" | "space" => {
                        let item = menu.items[menu.selected];
                        v.perform_menu_item(item, w, cx);
                    }
                    "escape" => {
                        v.take_diff_menu(w, cx);
                    }
                    _ => return,
                }
                w.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }))
            .children(menu.items.iter().copied().enumerate().map(|(i, item)| {
                let (title, symbol) = match item {
                    Item::Definition => ("Go to Definition", Symbol::SourceCode),
                    Item::Open => ("Open in Editor", Symbol::Open),
                    Item::Path => ("Copy File Path", Symbol::Copy),
                    Item::Find => ("Find", Symbol::Find),
                    Item::Note => ("Add Note", Symbol::AddNote),
                    Item::Copy => ("Copy", Symbol::Copy),
                };
                let hint = match item {
                    Item::Find => self.state.shortcuts.hint(Shortcut::Find),
                    Item::Copy => "⌘C".into(),
                    _ => String::new(),
                };
                let enabled = menu.enabled(item);
                row()
                    .id(("context-item", i))
                    .debug_selector(move || format!("Context {title}"))
                    .h(dp(40.))
                    .px_3()
                    .gap_2()
                    .rounded(dp(8.))
                    .when(menu.selected == i, |r| r.bg(rgb(p.tint)))
                    .child(symbol.icon(p.dim))
                    .child(label(title, if enabled { p.text } else { p.dim }))
                    .child(div().flex_1())
                    .child(
                        label(hint.clone(), p.dim)
                            .debug_selector(move || format!("Shortcut {hint}")),
                    )
                    .when(!enabled, |r| {
                        r.tooltip(|w, cx| {
                            gpui_component::tooltip::Tooltip::new(
                                "Select a range on one side to add a note",
                            )
                            .build(w, cx)
                        })
                    })
                    .when(enabled, |r| {
                        r.cursor_pointer()
                            .on_hover(cx.listener(move |v, over, _, cx| {
                                if *over && let Some(menu) = &mut v.diff_menu {
                                    menu.selected = i;
                                    cx.notify();
                                }
                            }))
                            .on_click(cx.listener(move |v, _, w, cx| {
                                cx.stop_propagation();
                                v.perform_menu_item(item, w, cx);
                            }))
                    })
            }));
        div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_any_mouse_down(cx.listener(|v, _, w, cx| {
                        v.take_diff_menu(w, cx);
                        w.prevent_default();
                        cx.stop_propagation();
                    })),
            )
            .child(self.entrance("context-entry", w, cx).panel(
                panel,
                Placement::Pointer {
                    at: menu.position,
                    margin: self.state.zoom.px(4.),
                },
            ))
    }
}
