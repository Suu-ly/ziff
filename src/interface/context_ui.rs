use super::*;
use crate::editor::EditorTarget;
use crate::git::{File, Review};
use crate::groups::{Group, Subject, UNASSIGNED};
use crate::whitespace::{Cells, WhitespaceDiff};

pub(super) const MENU_OUTER_RADIUS: f32 = 16.;
pub(super) const MENU_ITEM_RADIUS: f32 = 12.;
pub(super) const MENU_ROW_HEIGHT: f32 = 40.;

pub(super) fn menu_row(id: impl Into<ElementId>) -> Stateful<Div> {
    row()
        .id(id)
        .h(dp(MENU_ROW_HEIGHT))
        .flex_shrink_0()
        .px_3()
        .gap_2()
        .rounded(dp(MENU_ITEM_RADIUS))
}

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
                .and_then(|layout| {
                    viewer.code_word_at(
                        self.document,
                        Pos {
                            file: self.file,
                            side: self.side,
                            line: match self.side {
                                Side::Base => self.cells.0?,
                                Side::Source => self.cells.1?,
                            },
                            byte: 0,
                        },
                        layout,
                        position,
                    )
                })
                .filter(|word| viewer.can_define(*word, cx));
            viewer.open_diff_menu(
                target,
                MenuOrigin::Document(self.document, word, self.file),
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
        let line = self
            .cells
            .1
            .or(self.cells.0)
            .and_then(|row| file.source_line_at(row, projection));
        let Some(editor) = EditorTarget::from_review(review, file, line.unwrap_or(1)) else {
            return MenuTarget::path_only(&file.path);
        };
        MenuTarget {
            path: match self.side {
                Side::Base => file.before.clone(),
                Side::Source => file.path.clone(),
            },
            editor: Some(editor),
            file_view: Some(FileDestination {
                path: file.path.clone(),
                line,
            }),
        }
    }
}

pub(super) fn secondary_click<T: 'static>(
    cx: &Context<T>,
    open: impl Fn(&mut T, Point<Pixels>, &mut Window, &mut Context<T>) + 'static,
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

pub(crate) struct MenuTarget {
    pub(crate) path: std::path::PathBuf,
    pub(crate) editor: Option<EditorTarget>,
    file_view: Option<FileDestination>,
}

impl MenuTarget {
    fn path_only(path: &std::path::Path) -> Self {
        Self {
            path: path.to_owned(),
            editor: None,
            file_view: None,
        }
    }

    fn source(review: &Review, path: &std::path::Path, line: usize) -> Self {
        Self {
            editor: Some(EditorTarget::source_file(review, path, line)),
            ..Self::path_only(path)
        }
    }
}

enum MenuOrigin {
    Tab(TabMenu),
    Document(DocumentTarget, Option<CodeWord>, usize),
    FileHeader(DocumentTarget),
    Folder(navigation_ui::TreeFolder),
    Tree(navigation_ui::TreeFile),
}

impl MenuOrigin {
    fn subject(&self) -> Option<Subject> {
        match self {
            Self::Document(_, _, index) => Some(Subject::File(*index)),
            Self::FileHeader(_) | Self::Tab(_) => None,
            Self::Tree(file) => Some(Subject::File(file.index)),
            Self::Folder(dir) => Some(Subject::Folder(dir.path.clone())),
        }
    }

    fn current(&self, view: &Viewer) -> bool {
        match self {
            Self::Document(document, _, _) | Self::FileHeader(document) => document.current(view),
            Self::Tab(tab) => tab.current(view),
            Self::Folder(folder) => folder.current(view),
            Self::Tree(file) => file.current(view),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    Close(CloseAction),
    AddGroup,
    RemoveGroup,
    Definition,
    Open,
    Path,
    FileView,
    RevealAll,
    Find,
    Note,
    Copy,
}

struct MenuContent {
    origin: MenuOrigin,
    target: Option<MenuTarget>,
    items: Vec<Item>,
    text: Option<String>,
    note_range: Option<(Pos, Pos)>,
}

pub(crate) struct DiffMenu {
    pub(crate) target: Option<MenuTarget>,
    origin: MenuOrigin,
    items: Vec<Item>,
    position: Point<Pixels>,
    text: Option<String>,
    note_range: Option<(Pos, Pos)>,
    selected: usize,
    group_version: u64,
    submenu: Option<usize>,
    submenu_scroll: ScrollHandle,
    focus: FocusHandle,
    return_focus: Option<FocusHandle>,
}

struct MenuLayout {
    width: Pixels,
    submenu_width: Pixels,
    margin: Pixels,
    main: Point<Pixels>,
    submenu: Point<Pixels>,
}

struct GroupChoice<'a> {
    menu: &'a DiffMenu,
    text: &'a picker_text::PickerText,
    colors: Palette,
    width: Pixels,
    index: usize,
    group: Option<&'a Group>,
}

impl DiffMenu {
    // Keep the menus at their natural widths until the pair no longer fits.
    fn layout(&self, viewport: Size<Pixels>, zoom: crate::zoom::Zoom) -> MenuLayout {
        let margin = zoom.px(4.);
        let has_submenu = self.items.contains(&Item::AddGroup);
        let available = (viewport.width - margin * 2.).max(px(0.));
        let overlap = zoom.px(4.).min(available * 0.5);
        let main = zoom.px(240.);
        let sub = zoom.px(192.);
        let width = main.min(if has_submenu {
            (available + overlap) * (main / (main + sub))
        } else {
            available
        });
        let submenu_width = sub.min(available + overlap - width);
        let extension = submenu_width - overlap;
        let height = zoom.px(8. + MENU_ROW_HEIGHT * self.items.len() as f32);
        let top = self
            .position
            .y
            .min(viewport.height - margin - height)
            .max(margin);
        let left = self
            .position
            .x
            .min(viewport.width - margin - width)
            .max(margin);
        let right_limit = viewport.width - margin - width - extension;
        let (x, submenu_x) = if !has_submenu {
            (left, left)
        } else if left <= right_limit || left + width * 0.5 < viewport.width * 0.5 {
            let x = left.min(right_limit);
            (x, x + width - overlap)
        } else {
            let x = left.max(margin + extension);
            (x, x - extension)
        };
        MenuLayout {
            margin,
            width,
            submenu_width,
            main: point(x, top),
            submenu: point(
                submenu_x,
                top + zoom.px(MENU_ROW_HEIGHT * self.selected as f32),
            ),
        }
    }

    fn enabled(&self, item: Item, can_edit_notes: bool) -> bool {
        match item {
            Item::Close(action) => {
                matches!(&self.origin, MenuOrigin::Tab(tab) if tab.count(action) != 0)
            }
            Item::Note => can_edit_notes && self.note_range.is_some(),
            _ => true,
        }
    }

    fn navigate(&mut self, delta: isize, can_edit_notes: bool) {
        let items = &self.items;
        for _ in 0..items.len() {
            self.selected =
                (self.selected as isize + delta).rem_euclid(items.len() as isize) as usize;
            if self.enabled(items[self.selected], can_edit_notes) {
                break;
            }
        }
    }
}

impl Viewer {
    pub(super) fn file_header_secondary_click(
        document: DocumentTarget,
        cx: &Context<Self>,
    ) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        secondary_click(cx, move |viewer, position, w, cx| {
            if !document.current(viewer) {
                return;
            }
            let Some(tab) = viewer.files.tab() else {
                return;
            };
            let target = if tab.can_open_in_editor() {
                MenuTarget::source(&viewer.review, &tab.path, 1)
            } else {
                MenuTarget::path_only(&tab.path)
            };
            viewer.open_diff_menu(target, MenuOrigin::FileHeader(document), position, w, cx);
        })
    }

    pub(super) fn folder_secondary_click(
        &self,
        folder: navigation_ui::TreeFolder,
        cx: &Context<Self>,
    ) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        secondary_click(cx, move |viewer, position, w, cx| {
            if !folder.current(viewer) {
                return;
            }
            let target = MenuTarget::path_only(&folder.path);
            viewer.open_diff_menu(target, MenuOrigin::Folder(folder.clone()), position, w, cx);
        })
    }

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
            MenuOrigin::Document(_, word, _) => {
                (*word, self.selected_code().filter(|s| !s.is_empty()))
            }
            _ => (None, None),
        };
        let note_range = if text.is_none() || self.files.enabled {
            None
        } else if self.selected_diff.is_some() {
            self.selected_diff
                .and_then(|file| self.file_selection_range(file))
        } else {
            self.selection
        };
        let mut items = if text.is_none() && !self.editors.is_empty() && target.editor.is_some() {
            vec![Item::Open, Item::Path]
        } else if text.is_none() {
            vec![Item::Path]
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
        if !self.files.enabled
            && self.incoming.is_none()
            && let Some(Subject::File(file)) = origin.subject()
            && self.has_hidden_lines(file)
        {
            items.push(Item::RevealAll);
        }
        if !self.files.enabled && self.can_edit_groups() {
            items.push(Item::AddGroup);
            if self.groups.active() != UNASSIGNED {
                items.push(Item::RemoveGroup);
            }
        }
        if text.is_some() {
            items.push(Item::Copy);
        }
        self.show_context_menu(
            MenuContent {
                origin,
                target: Some(target),
                items,
                text,
                note_range,
            },
            position,
            w,
            cx,
        );
    }

    pub(crate) fn open_tab_menu(
        &mut self,
        id: crate::snapshot::TabId,
        position: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = TabMenu::new(self, id) else {
            return;
        };
        let items = [CloseAction::One, CloseAction::Others, CloseAction::All]
            .into_iter()
            .map(Item::Close)
            .collect();
        self.show_context_menu(
            MenuContent {
                origin: MenuOrigin::Tab(tab),
                target: None,
                items,
                text: None,
                note_range: None,
            },
            position,
            w,
            cx,
        );
    }

    fn show_context_menu(
        &mut self,
        content: MenuContent,
        position: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let MenuContent {
            origin,
            target,
            items,
            text,
            note_range,
        } = content;
        let focus = cx.focus_handle();
        let return_focus = w.focused(cx);
        self.selection_drag = None;
        self.cancel_definition();
        self.hover.reset();
        let mut menu = DiffMenu {
            origin,
            target,
            items,
            position,
            text,
            note_range,
            selected: 0,
            group_version: self.groups.version,
            submenu: None,
            submenu_scroll: ScrollHandle::new(),
            focus: focus.clone(),
            return_focus,
        };
        if !menu.enabled(menu.items[0], self.can_edit_notes()) {
            menu.navigate(1, self.can_edit_notes());
        }
        self.diff_menu = Some(menu);
        w.focus(&focus);
        cx.notify();
    }

    pub(super) fn dismiss_stale_menu(&mut self, w: &mut Window) {
        if let Some(menu) = &self.diff_menu
            && (!menu.origin.current(self)
                || (menu.items.contains(&Item::AddGroup)
                    && menu.group_version != self.groups.version))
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

    pub(super) fn escape_diff_menu(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self
            .diff_menu
            .as_mut()
            .and_then(|menu| menu.submenu.take())
            .is_some()
        {
            cx.notify();
        } else {
            self.dismiss_diff_menu(w, cx);
        }
    }

    fn perform_menu_item(&mut self, item: Item, w: &mut Window, cx: &mut Context<Self>) {
        if item == Item::AddGroup {
            if let Some(menu) = self.diff_menu.as_mut()
                && let Some(i) = menu.items.iter().position(|&entry| entry == item)
            {
                menu.selected = i;
                menu.submenu = Some(0);
                menu.submenu_scroll.scroll_to_item(0);
                cx.notify();
            }
            return;
        }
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
            Item::Close(action) => {
                if let MenuOrigin::Tab(tab) = menu.origin {
                    self.request_tab_close(tab.request(action), w, cx);
                }
            }
            Item::AddGroup => unreachable!(),
            Item::RemoveGroup => {
                if self.valid_group_menu(&menu)
                    && let Some(subject) = menu.origin.subject()
                {
                    self.assign_group(subject, UNASSIGNED, cx)
                }
            }
            Item::Definition => {
                if let MenuOrigin::Document(_, Some(word), _) = menu.origin {
                    self.go_to_word(word, menu.position, w, cx);
                }
            }
            Item::Open => {
                if let Some(editor) = menu.target.and_then(|t| t.editor) {
                    self.open_target(editor, cx);
                }
            }
            Item::RevealAll => {
                if let Some(Subject::File(file)) = menu.origin.subject() {
                    self.reveal_all_lines(file, cx);
                }
            }
            Item::FileView => {
                if let Some(destination) = menu.target.and_then(|t| t.file_view) {
                    self.open_in_file_view(destination, w, cx);
                }
            }
            Item::Path => {
                if let Some(target) = menu.target {
                    self.copy_file_path(target.path, cx)
                }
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
        let p = self.colors.for_menu();
        let keys = menu.focus.clone();
        let backdrop = menu.focus.clone();
        let layout = menu.layout(w.viewport_size(), self.state.zoom);
        let entrance = self.entrance("context-entry", w, cx);
        let panel = column()
            .id(&menu.focus)
            .debug_selector(|| "Diff context menu".into())
            .track_focus(&menu.focus)
            .w(layout.width * entrance.scale)
            .max_w_full()
            .p(dp(4.))
            .bg(rgb(p.surface(Surface::Menu)))
            .occlude()
            .capture_key_down(cx.listener(move |v, event: &KeyDownEvent, w, cx| {
                let can_edit_notes = v.can_edit_notes();
                let Some(menu) = v.diff_menu.as_mut().filter(|menu| menu.focus == keys) else {
                    return;
                };
                match (event.keystroke.key.as_str(), menu.submenu) {
                    ("left", Some(_)) => menu.submenu = None,
                    (key @ ("down" | "up"), Some(i)) => {
                        let count = v.groups.data.named.len() + 1;
                        let index = if key == "down" {
                            (i + 1) % count
                        } else {
                            (i + count - 1) % count
                        };
                        menu.submenu = Some(index);
                        // Index zero is fixed above the scrolling children.
                        if let Some(row) = index.checked_sub(1) {
                            menu.submenu_scroll.scroll_to_item(row);
                        }
                    }
                    ("enter" | "space", Some(index)) => v.pick_group(index, w, cx),
                    ("right", None) if menu.items[menu.selected] == Item::AddGroup => {
                        v.perform_menu_item(Item::AddGroup, w, cx)
                    }
                    ("down", _) => menu.navigate(1, can_edit_notes),
                    ("up", _) => menu.navigate(-1, can_edit_notes),
                    ("enter" | "space", _) => {
                        let Some(&item) = menu.items.get(menu.selected) else {
                            return;
                        };
                        v.perform_menu_item(item, w, cx);
                    }
                    ("escape", _) => v.escape_diff_menu(w, cx),
                    _ => return,
                }
                v.popup_keys.consume(&event.keystroke);
                w.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }))
            .children(menu.items.iter().copied().enumerate().map(|(i, item)| {
                let (title, symbol) = match item {
                    Item::Close(action) => (action.label(), Symbol::Close),
                    Item::AddGroup => ("Add to group", Symbol::CategoryPlus),
                    Item::RemoveGroup => ("Remove from group", Symbol::Close),
                    Item::Definition => ("Go to Definition", Symbol::SourceCode),
                    Item::Open => ("Open in Editor", Symbol::Open),
                    Item::Path => ("Copy File Path", Symbol::Copy),
                    Item::FileView => ("Open in File View", Symbol::FileImport),
                    Item::RevealAll => ("Reveal all lines", Symbol::Eye),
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
                let selected = menu.selected == i;
                let p = p.for_row(selected);
                let hover = menu.focus.clone();
                let click = menu.focus.clone();
                menu_row(("context-item", i))
                    .when(selected, |r| r.bg(rgb(p.tint)))
                    .debug_selector(move || format!("Context {title}"))
                    .child(symbol.icon(p.dim))
                    .child(label(title, if enabled { p.text } else { p.dim }))
                    .child(div().flex_1())
                    .child(
                        label(hint.clone(), p.dim)
                            .debug_selector(move || format!("Shortcut {hint}")),
                    )
                    .when(item == Item::AddGroup, |r| {
                        r.child(Symbol::Disclosure.icon(p.dim))
                    })
                    .when(!enabled && item == Item::Note, |r| {
                        let reason = if self.can_edit_notes() {
                            "Select a range on one side to add a note"
                        } else {
                            "Wait for the refresh to finish to add a note"
                        };
                        r.hover_tooltip(reason)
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
                                    menu.submenu = (item == Item::AddGroup).then_some(0);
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
        let panel = panel
            .rounded(dp(MENU_OUTER_RADIUS))
            .shadow(Elevation::Floating.shadows(self.state.zoom));
        let submenu = menu
            .submenu
            .map(|_| self.group_submenu(menu, &layout, w, cx));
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
            .child(entrance.panel(
                panel,
                Placement::Pointer {
                    at: layout.main,
                    margin: layout.margin,
                },
            ))
            .children(submenu)
    }
}

impl Viewer {
    fn valid_group_menu(&self, menu: &DiffMenu) -> bool {
        self.can_edit_groups()
            && !self.files.enabled
            && menu.group_version == self.groups.version
            && menu.origin.current(self)
    }

    fn pick_group(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.take_diff_menu(w, cx) else {
            return;
        };
        if !self.valid_group_menu(&menu) || menu.submenu.is_none() {
            return;
        }
        let Some(subject) = menu.origin.subject() else {
            return;
        };
        if index == 0 {
            self.open_group_dialog(
                GroupDialog::Create {
                    subject,
                    error: None,
                },
                w,
                cx,
            )
        } else if let Some(group) = self.groups.data.named.get(index - 1) {
            self.assign_group(subject, group.id, cx)
        }
    }

    fn group_choice(
        &self,
        choice: GroupChoice<'_>,
        w: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let GroupChoice {
            menu,
            text,
            colors,
            width,
            index,
            group,
        } = choice;
        let selected = menu.submenu == Some(index);
        let p = colors.for_row(selected);
        let hover = menu.focus.clone();
        let click = menu.focus.clone();
        let name = group.map_or("New group", |group| group.name.as_str());
        let title = name.to_owned();
        let checked = group.is_some_and(|group| group.id == self.groups.active());
        // Section and row padding, leading icon, gaps, and optional check.
        let leading = if group.is_some() { 12. } else { 16. };
        let reserved = 8. + 24. + leading + 8. + if checked { 24. } else { 0. };
        let label = text.prepare(
            text.label(title.clone(), p.text)
                .fit(width - self.state.zoom.px(reserved)),
            w,
        );
        let hint = label.truncated(name).then(|| title.clone());
        menu_row(("choose-group", index))
            .when(selected, |r| r.bg(rgb(p.tint)))
            .debug_selector(move || format!("Group choice {title}"))
            .w_full()
            .cursor_pointer()
            .child(match group {
                None => Symbol::Plus.icon(p.dim).into_any_element(),
                Some(group) => file_tabs::group_dot(group.id, p).into_any_element(),
            })
            .child(
                row().flex_1().min_w_0().overflow_hidden().child(
                    label
                        .element()
                        .debug_selector(move || format!("Group label {index}")),
                ),
            )
            .when_some(hint, |r, hint| r.hover_tooltip(hint))
            .when(checked, |r| r.child(Symbol::Check.icon(p.dim)))
            .on_hover(cx.listener(move |v, over, _, cx| {
                if *over
                    && let Some(m) = &mut v.diff_menu
                    && m.focus == hover
                    && m.submenu.is_some()
                {
                    m.submenu = Some(index);
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |v, _, w, cx| {
                cx.stop_propagation();
                if v.diff_menu.as_ref().is_some_and(|m| m.focus == click) {
                    v.pick_group(index, w, cx);
                }
            }))
    }

    fn group_submenu(
        &self,
        menu: &DiffMenu,
        layout: &MenuLayout,
        w: &mut Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = self.colors.for_menu();
        let zoom = self.state.zoom;
        let entrance = self.entrance("group-submenu-entry", w, cx);
        let margin = layout.margin;
        let groups = &self.groups.data.named;
        let text = picker_text::PickerText::new(self, entrance.scale, w);
        let choice = |index, group| {
            self.group_choice(
                GroupChoice {
                    menu,
                    text: &text,
                    colors: p,
                    width: layout.submenu_width,
                    index,
                    group,
                },
                w,
                cx,
            )
        };
        let outer = dp(MENU_OUTER_RADIUS);
        let inner = dp(GROUP_INNER_RADIUS);
        let pinned = column()
            .debug_selector(|| "Group submenu header".into())
            .flex_shrink_0()
            .p(dp(4.))
            .bg(rgb(p.surface(Surface::Menu)))
            .child(choice(0, None));
        let panel = column()
            .id("group-submenu")
            .debug_selector(|| "Group submenu".into())
            .w(layout.submenu_width * entrance.scale)
            .occlude()
            .gap(dp(2.))
            .child(
                entrance.surface(
                    pinned
                        .rounded_t(outer)
                        .rounded_b(if groups.is_empty() { outer } else { inner })
                        .shadow(Elevation::Floating.shadows(zoom)),
                ),
            )
            .when(!groups.is_empty(), |panel| {
                let available = w.viewport_size().height - margin * 2. - zoom.px(48. + 2.);
                let height = zoom
                    .px(8. + MENU_ROW_HEIGHT * groups.len() as f32)
                    .min(available.max(px(0.)));
                let list = column()
                    .id("group-submenu-list")
                    .debug_selector(|| "Group submenu list".into())
                    .h(height * entrance.scale)
                    .p(dp(4.))
                    .bg(rgb(p.surface(Surface::Menu)))
                    .overflow_y_scroll()
                    .track_scroll(&menu.submenu_scroll)
                    .children(
                        groups
                            .iter()
                            .enumerate()
                            .map(|(i, group)| choice(i + 1, Some(group))),
                    );
                panel.child(
                    entrance.surface(
                        list.rounded_t(inner)
                            .rounded_b(outer)
                            .shadow(Elevation::Floating.shadows(zoom)),
                    ),
                )
            });
        entrance.panel(
            panel,
            Placement::Pointer {
                at: layout.submenu,
                margin,
            },
        )
    }
}
