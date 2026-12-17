use super::*;
use crate::editor::EditorTarget;
use crate::git::{File, Review};
use crate::whitespace::{Cells, WhitespaceDiff};

#[derive(Clone, Copy)]
pub(super) struct DiffLocation {
    pub document: DocumentTarget,
    pub file: usize,
    pub side: Side,
    /// Original patch indices for the visible row. Headers have neither.
    pub cells: Cells,
}

impl DiffLocation {
    pub(super) fn header(view: &Viewer, file: usize, status: char) -> Self {
        Self {
            document: view.document_target(WorkspaceMode::Diff),
            file,
            side: if status == 'D' {
                Side::Base
            } else {
                Side::Source
            },
            cells: (None, None),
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
        layout: Option<TextLayout>,
        cx: &Context<Viewer>,
    ) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        secondary_click(cx, move |viewer, position, w, cx| {
            let Some(target) = self.document_target(viewer) else {
                return;
            };
            let word = layout
                .as_ref()
                .filter(|_| self.side == Side::Source)
                .and_then(|layout| {
                    viewer.code_word_at(
                        self.document,
                        Pos {
                            file: self.file,
                            side: self.side,
                            line: self.cells.1?,
                            byte: 0,
                        },
                        layout,
                        position,
                    )
                })
                .filter(|word| viewer.can_define(*word, cx));
            viewer.open_diff_menu(
                target,
                MenuOrigin::Document(self.document, word),
                position,
                w,
                cx,
            );
        })
    }

    fn document_target(self, viewer: &Viewer) -> Option<MenuTarget> {
        let file = self.document.file(viewer, self.file)?;
        for index in [self.cells.0, self.cells.1].into_iter().flatten() {
            file.lines.get(index)?;
        }
        let review = &viewer.review;
        if viewer.files.enabled {
            let line = self
                .cells
                .1
                .and_then(|i| file.lines.get(i)?.new)
                .unwrap_or(1);
            return Some(MenuTarget::source(review, &file.path, line));
        }
        Some(self.diff_target(review, file, viewer.projection(self.file)))
    }

    fn diff_target(
        self,
        review: &Review,
        file: &File,
        projection: Option<&WhitespaceDiff>,
    ) -> MenuTarget {
        let row = match self.side {
            Side::Base => self.cells.0,
            Side::Source => self.cells.1,
        };
        let line = row
            .and_then(|i| self.side.number(file.lines.get(i)?))
            .unwrap_or(1);
        MenuTarget {
            editor: EditorTarget::from_review(review, file, self.side == Side::Base, line),
            file_view: (file.status != 'D').then(|| FileDestination {
                path: file.path.clone(),
                line: self
                    .cells
                    .1
                    .and_then(|i| file.lines.get(i)?.new)
                    .or_else(|| paired_source_line(file, projection, self.cells.0?)),
            }),
        }
    }
}

// Unified replacements use the same alignment as split rows. A pure deletion
// falls back to the closest surviving row, preferring the next on a tie.
fn paired_source_line(
    file: &File,
    projection: Option<&WhitespaceDiff>,
    row: usize,
) -> Option<usize> {
    let (at, count) = if let Some(diff) = projection {
        (
            diff.split
                .iter()
                .position(|(_, cells)| cells.0 == Some(row))?,
            diff.split.len(),
        )
    } else {
        // The first occupied cell of each raw pair follows patch order.
        (
            file.paired
                .binary_search_by_key(&Some(row), |(a, b)| a.or(*b))
                .ok()?,
            file.paired.len(),
        )
    };
    let source = |i: usize| {
        let cells = match projection {
            Some(diff) => diff.split.get(i)?.1,
            None => *file.paired.get(i)?,
        };
        file.lines.get(cells.1?)?.new
    };
    (0..count).find_map(|distance| {
        source(at + distance).or_else(|| at.checked_sub(distance).and_then(source))
    })
}

fn secondary_click(
    cx: &Context<Viewer>,
    open: impl Fn(&mut Viewer, Point<Pixels>, &mut Window, &mut Context<Viewer>) + 'static,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |viewer, event: &MouseDownEvent, w, cx| {
        if event.button == MouseButton::Right
            || (event.button == MouseButton::Left && event.modifiers.control)
        {
            w.prevent_default();
            cx.stop_propagation();
            open(viewer, event.position, w, cx);
        }
    })
}

struct MenuTarget {
    editor: EditorTarget,
    file_view: Option<FileDestination>,
}

impl MenuTarget {
    fn source(review: &Review, path: &std::path::Path, line: usize) -> Self {
        Self {
            editor: EditorTarget::source_file(review, path, line),
            file_view: None,
        }
    }
}

enum MenuOrigin {
    Document(DocumentTarget, Option<CodeWord>),
    Tree(navigation_ui::TreeFile),
}

impl MenuOrigin {
    fn current(&self, view: &Viewer) -> bool {
        match self {
            Self::Document(document, _) => document.current(view),
            Self::Tree(file) => file.current(view),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    Definition,
    Open,
    Path,
    FileView,
    Find,
    Note,
    Copy,
}

pub(crate) struct DiffMenu {
    pub(crate) target: EditorTarget,
    file_view: Option<FileDestination>,
    origin: MenuOrigin,
    items: Vec<Item>,
    position: Point<Pixels>,
    text: Option<String>,
    note_range: Option<(Pos, Pos)>,
    selected: usize,
    focus: FocusHandle,
    return_focus: Option<FocusHandle>,
}

impl DiffMenu {
    fn enabled(&self, item: Item, can_edit_notes: bool) -> bool {
        item != Item::Note || (can_edit_notes && self.note_range.is_some())
    }

    fn navigate(&mut self, delta: isize, can_edit_notes: bool) {
        let items = &self.items;
        loop {
            self.selected =
                (self.selected as isize + delta).rem_euclid(items.len() as isize) as usize;
            if self.enabled(items[self.selected], can_edit_notes) {
                break;
            }
        }
    }
}

impl Viewer {
    pub(super) fn tree_secondary_click(
        &self,
        file: navigation_ui::TreeFile,
        cx: &Context<Self>,
    ) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        secondary_click(cx, move |viewer, position, w, cx| {
            if !file.current(viewer) {
                return;
            }
            let index = file.index;
            let target = match file.source.mode {
                WorkspaceMode::Diff => {
                    let review = viewer.tree_review();
                    let Some(file) = review.files.get(index) else {
                        return;
                    };
                    DiffLocation::header(viewer, index, file.status).diff_target(review, file, None)
                }
                WorkspaceMode::File => {
                    let Some(entry) = viewer.sidebar_snapshot().entries().get(index) else {
                        return;
                    };
                    let review = viewer
                        .incoming
                        .as_ref()
                        .filter(|next| next.snapshot.is_some())
                        .map_or(&viewer.review, |next| &next.review);
                    MenuTarget::source(review, &entry.path, 1)
                }
            };
            viewer.open_diff_menu(target, MenuOrigin::Tree(file.clone()), position, w, cx);
        })
    }

    fn open_diff_menu(
        &mut self,
        target: MenuTarget,
        origin: MenuOrigin,
        position: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (word, text) = match &origin {
            MenuOrigin::Document(_, word) => {
                (*word, self.selected_code().filter(|s| !s.is_empty()))
            }
            MenuOrigin::Tree(_) => (None, None),
        };
        let note_range = if text.is_none() || self.files.enabled {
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
        if text.is_none() && target.file_view.is_some() {
            items.push(Item::FileView);
        }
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
            origin,
            target: target.editor,
            file_view: target.file_view,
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

    pub(super) fn dismiss_stale_menu(&mut self, w: &mut Window) {
        if let Some(menu) = &self.diff_menu
            && !menu.origin.current(self)
        {
            if menu.focus.is_focused(w) {
                w.focus(&self.focus);
            }
            self.diff_menu = None;
        }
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
        if !menu.origin.current(self)
            || !menu.items.contains(&item)
            || !menu.enabled(item, self.can_edit_notes())
        {
            return;
        }
        match item {
            Item::Definition => {
                if let MenuOrigin::Document(_, Some(word)) = menu.origin {
                    self.go_to_word(word, menu.position, w, cx);
                }
            }
            Item::Open => self.open_target(menu.target, cx),
            Item::FileView => {
                if let Some(destination) = menu.file_view {
                    self.open_in_file_view(destination, w, cx);
                }
            }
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
        let keys = menu.focus.clone();
        let backdrop = menu.focus.clone();
        let panel = column()
            .id(&menu.focus)
            .debug_selector(|| "Diff context menu".into())
            .track_focus(&menu.focus)
            .w(dp(240.))
            .max_w_full()
            .p(dp(4.))
            .rounded(dp(12.))
            .bg(rgb(p.layer))
            .shadow_lg()
            .occlude()
            .capture_key_down(cx.listener(move |v, event: &KeyDownEvent, w, cx| {
                let can_edit_notes = v.can_edit_notes();
                let Some(menu) = v.diff_menu.as_mut().filter(|menu| menu.focus == keys) else {
                    return;
                };
                match event.keystroke.key.as_str() {
                    "down" => menu.navigate(1, can_edit_notes),
                    "up" => menu.navigate(-1, can_edit_notes),
                    "enter" | "space" => {
                        let Some(&item) = menu.items.get(menu.selected) else {
                            return;
                        };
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
                    Item::FileView => ("Open in File View", Symbol::File),
                    Item::Find => ("Find", Symbol::Find),
                    Item::Note => ("Add Note", Symbol::AddNote),
                    Item::Copy => ("Copy", Symbol::Copy),
                };
                let hint = match item {
                    Item::Find => self.state.shortcuts.hint(Shortcut::Find),
                    Item::Copy => "⌘C".into(),
                    _ => String::new(),
                };
                let enabled = menu.enabled(item, self.can_edit_notes());
                let hover = menu.focus.clone();
                let click = menu.focus.clone();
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
                        let reason = if self.can_edit_notes() {
                            "Select a range on one side to add a note"
                        } else {
                            "Wait for the refresh to finish to add a note"
                        };
                        r.tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(reason).build(w, cx)
                        })
                    })
                    .when(enabled, |r| {
                        r.cursor_pointer()
                            .on_hover(cx.listener(move |v, over, _, cx| {
                                if *over
                                    && let Some(menu) = &mut v.diff_menu
                                    && menu.focus == hover
                                    && menu.items.get(i) == Some(&item)
                                {
                                    menu.selected = i;
                                    cx.notify();
                                }
                            }))
                            .on_click(cx.listener(move |v, _, w, cx| {
                                cx.stop_propagation();
                                if v.diff_menu.as_ref().is_some_and(|m| m.focus == click) {
                                    v.perform_menu_item(item, w, cx);
                                }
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
                    .on_any_mouse_down(cx.listener(move |v, _, w, cx| {
                        if v.diff_menu.as_ref().is_some_and(|m| m.focus == backdrop) {
                            v.take_diff_menu(w, cx);
                        }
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
