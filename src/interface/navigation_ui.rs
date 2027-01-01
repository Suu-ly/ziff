use super::picker_text::PickerText;
use super::*;
use crate::navigation::{Entry, PickerLayout, TREE_ROW_HEIGHT};

use std::{path::Path, rc::Rc};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct TreeSource {
    pub mode: WorkspaceMode,
    activation: u64,
    revision: TreeRevision,
    listing: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TreeRevision {
    Mounted(u64),
    Incoming(usize),
}

impl TreeSource {
    pub(super) fn current(self, viewer: &Viewer) -> bool {
        self == viewer.tree_source(viewer.mode())
            && (matches!(self.revision, TreeRevision::Incoming(_))
                || !viewer.is_loading(LoadTrigger::Repository))
    }

    fn directory_current(self, viewer: &Viewer, row: usize, folder: &Path, expanded: bool) -> bool {
        self.current(viewer)
            && matches!(
                viewer.tree_for(self.mode).rows().get(row).map(|r| &r.entry),
                Some(Entry::Directory { path, expanded: current, .. })
                    if path == folder && *current == expanded
            )
    }
}

#[derive(Clone)]
pub(super) struct TreeFolder {
    source: TreeSource,
    row: usize,
    pub path: std::path::PathBuf,
    expanded: bool,
}
impl TreeFolder {
    pub fn current(&self, view: &Viewer) -> bool {
        self.source
            .directory_current(view, self.row, &self.path, self.expanded)
    }
}

#[derive(Clone)]
pub(super) struct TreeFile {
    pub source: TreeSource,
    pub index: usize,
    pub path: Rc<Path>,
}

impl TreeFile {
    pub(super) fn current(&self, viewer: &Viewer) -> bool {
        let mode = self.source.mode;
        if !self.source.current(viewer) || viewer.tree_for(mode).visible_row(self.index).is_none() {
            return false;
        }
        let path = match mode {
            WorkspaceMode::Diff => viewer.tree_review().files.get(self.index).map(|f| &f.path),
            WorkspaceMode::File => viewer
                .sidebar_snapshot()
                .entries()
                .get(self.index)
                .map(|e| &e.path),
        };
        path.is_some_and(|p| p == &*self.path)
    }
}

const INDENT: f32 = 8.;
// Each virtual row owns just its segments. Skip the parts covered by the
// row highlight while keeping the other branches visible on tree hover.
fn indent_guides(ix: usize, depth: usize, p: Palette) -> Div {
    div()
        .absolute()
        .inset_0()
        .invisible()
        .group_hover("file-tree", |s| s.visible())
        .child(
            div()
                .relative()
                .size_full()
                .group_hover("tree-row", |s| s.invisible())
                .children((0..depth).map(|level| {
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(dp((level as f32 + 0.5) * INDENT))
                        .w(p.border_width)
                        .bg(rgb(p.tree_guide()))
                        .debug_selector(|| format!("tree-guide-{ix}-{level}"))
                })),
        )
}

impl Viewer {
    fn current_tree_mut(&mut self) -> &mut crate::navigation::FileTree {
        if self.files.enabled {
            &mut self.sidebar_snapshot_mut().tree
        } else if let Some(next) = &mut self.incoming {
            &mut next.tree
        } else {
            &mut self.tree
        }
    }

    // Keep focus on the tree when the virtual list unmounts the focused row.
    pub(super) fn sync_tree_focus(&mut self, w: &Window) {
        if !self.tree_focus.is_focused(w) {
            self.current_tree_mut().keyboard_row = None;
            return;
        }
        let tree = self.tree_for(self.mode());
        if tree.keyboard_row.is_some() || tree.rows().is_empty() {
            return;
        }
        if self.files.enabled {
            self.sidebar_snapshot_mut().reveal_active_file();
        } else if let Some(id) = self
            .incoming
            .as_ref()
            .map_or(self.active_file, |next| next.selected)
            && let Some(file) = self.tree_review().files.get(id)
        {
            let path = file.path.clone();
            self.current_tree_mut().reveal(id, &path);
        }
        let tree = self.current_tree_mut();
        let row = tree.take_reveal_row().unwrap_or(0);
        tree.keyboard_row = Some(row);
        self.tree_scroll().scroll_to_item(row, ScrollStrategy::Top);
    }

    pub(super) fn tree_tab_stop(&self, cx: &Context<Self>) -> Stateful<Div> {
        let source = self.tree_source(self.mode());
        // A separate stop leaves pointer clicks on files and folders unchanged.
        div()
            .id("tree-keyboard")
            .absolute()
            .size_0()
            .track_focus(&self.tree_focus)
            .on_key_down(cx.listener(move |v, e: &KeyDownEvent, w, cx| {
                if !source.current(v) || !v.tree_focus.is_focused(w) || v.group_dialog.is_some() {
                    return;
                }
                let stroke = &e.keystroke;
                let shift = stroke.modifiers.shift;
                if stroke.modifiers
                    != (Modifiers {
                        shift,
                        ..Default::default()
                    })
                {
                    return;
                }
                if v.tree_key(&stroke.key, shift, cx) {
                    cx.notify();
                    w.prevent_default();
                    cx.stop_propagation();
                }
            }))
    }

    fn tree_key(&mut self, key: &str, shift: bool, cx: &mut Context<Self>) -> bool {
        let tree = self.tree_for(self.mode());
        let Some(index) = tree.keyboard_row else {
            return false;
        };
        if key == "enter"
            && let Entry::File(file) = tree.rows()[index].entry
        {
            if self.files.enabled {
                let path = self.sidebar_snapshot().entries()[file].path.clone();
                let mode = if shift {
                    crate::snapshot::OpenMode::Permanent
                } else {
                    crate::snapshot::OpenMode::Preview
                };
                self.open_snapshot_from(&path, mode, SelectionOrigin::TreeClick, cx);
            } else if !shift {
                self.select_tree_file(file, SelectionOrigin::TreeClick, cx);
            } else {
                return false;
            }
            return true;
        }
        if !shift && let Some(row) = self.current_tree_mut().move_keyboard_row(key) {
            self.tree_scroll().scroll_to_item(row, ScrollStrategy::Top);
            return true;
        }
        false
    }

    // Run before the virtual list consumes its pending scroll request. Use
    // this frame's viewport (including Filters), excluding the final row gap.
    pub(super) fn tree_reveal(&self, row: usize) -> impl IntoElement {
        let scroll = self.tree_scroll().clone();
        let height = self.state.zoom.px(TREE_ROW_HEIGHT);
        canvas(
            move |viewport, _, _| {
                let top = height * row + scroll.offset().y;
                if top < px(0.) || top + height > viewport.size.height {
                    scroll.scroll_to_item(row, ScrollStrategy::Center);
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }

    fn tree_source(&self, mode: WorkspaceMode) -> TreeSource {
        // A refresh can start and finish without replacing the mounted tree.
        let revision = match &self.incoming {
            Some(next) if mode == WorkspaceMode::Diff || next.snapshot.is_some() => {
                TreeRevision::Incoming(self.comparison_id())
            }
            _ => TreeRevision::Mounted(self.mounted_revision),
        };
        TreeSource {
            mode,
            activation: self.workspace_activation,
            revision,
            listing: if mode == WorkspaceMode::File {
                self.sidebar_snapshot().generation
            } else {
                0
            },
        }
    }

    pub(super) fn file_tree(
        &self,
        mode: WorkspaceMode,
        w: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        if mode != self.mode() {
            return self.outgoing_tree(mode, w, cx).into_any_element();
        }
        let source = self.tree_source(mode);
        let mut list = gpui_component::v_virtual_list(
            cx.entity(),
            SharedString::from(format!(
                "tree-{mode:?}-{}-{:?}-{}",
                source.activation, source.revision, source.listing
            )),
            self.tree_for(mode).row_sizes.clone(),
            move |v, range, w, cx| range.map(|ix| v.tree_item(mode, ix, w, cx)).collect(),
        )
        .track_scroll(self.tree_scroll_for(mode))
        .w_full()
        .min_w_0()
        .overflow_x_hidden()
        .flex_1()
        .min_h_0();
        // GPUI otherwise translates a purely horizontal wheel event into vertical movement.
        list.style().restrict_scroll_to_axis = Some(true);
        list.into_any_element()
    }

    // Don't attach a second virtual list to the departing tree's scroll handle.
    // Its fixed-height rows can be positioned directly from the previous viewport.
    fn outgoing_tree(&self, mode: WorkspaceMode, w: &Window, cx: &Context<Self>) -> Div {
        let scroll = self.tree_scroll_for(mode);
        let height = self.state.zoom.px(TREE_ROW_HEIGHT);
        let offset = -scroll.offset().y;
        let start = (offset / height).floor() as usize;
        let end = ((offset + scroll.bounds().size.height) / height).ceil() as usize;
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .children(
                (start..end.min(self.tree_for(mode).rows().len())).map(|ix| {
                    div()
                        .absolute()
                        .w_full()
                        .top(height * ix as f32 - offset)
                        .child(self.tree_item(mode, ix, w, cx))
                }),
            )
    }

    // Shape the label at its final flex width. GPUI 0.2 caches a no-wrap
    // text measurement made at intrinsic width, which can clip the ellipsis.
    pub(crate) fn fit_filename(
        full: &ShapedLine,
        mut run: TextRun,
        width: Pixels,
        w: &Window,
    ) -> ShapedLine {
        if full.width <= width {
            return full.clone();
        }
        let suffix = "…";
        run.len = suffix.len();
        let shape = |text, run| {
            w.text_system()
                .shape_line(text, full.font_size, &[run], None)
        };
        let ellipsis = shape(suffix.into(), run.clone());
        if width < ellipsis.width {
            run.len = 0;
            return shape("".into(), run);
        }
        let end = full
            .index_for_x((width - ellipsis.width).max(px(0.)))
            .unwrap_or(0);
        let text: SharedString = format!("{}{suffix}", &full.text[..end]).into();
        run.len = text.len();
        shape(text, run)
    }

    pub(crate) fn fit_definition(
        full: &ShapedLine,
        mut run: TextRun,
        width: Pixels,
        w: &Window,
    ) -> ShapedLine {
        use unicode_segmentation::UnicodeSegmentation;
        if full.width <= width {
            return full.clone();
        }
        let mut shape = |text: SharedString| {
            run.len = text.len();
            w.text_system()
                .shape_line(text, full.font_size, std::slice::from_ref(&run), None)
        };
        let ellipsis = shape("…".into());
        if width < ellipsis.width {
            return shape("".into());
        }
        let start = full
            .index_for_x(full.width - width + ellipsis.width)
            .unwrap_or(0);
        for (i, _) in full
            .text
            .grapheme_indices(true)
            .filter(|(i, _)| *i >= start)
        {
            let line = shape(format!("…{}", &full.text[i..]).into());
            if line.width <= width {
                return line;
            }
        }
        ellipsis
    }

    pub(super) fn definition_label(&self, title: &str, scale: f32, color: u32, w: &Window) -> Div {
        let style = Typography::BodyCompact.at_rem(w.rem_size() * scale);
        self.measured_label(title, style, color, Self::fit_definition, w)
    }

    pub(super) fn fitted_label(&self, name: &str, role: Typography, color: u32, w: &Window) -> Div {
        self.measured_label(
            name,
            role.at_rem(w.rem_size()),
            color,
            Self::fit_filename,
            w,
        )
    }

    fn measured_label(
        &self,
        name: &str,
        style: typography::Metrics<Pixels>,
        color: u32,
        fit: fn(&ShapedLine, TextRun, Pixels, &Window) -> ShapedLine,
        w: &Window,
    ) -> Div {
        let name = SharedString::from(name.to_owned());
        let mut run = w.text_style().to_run(name.len());
        run.font.family = self.state.interface_font.family().into();
        run.font.weight = style.weight;
        run.color = rgb(color).into();
        let full = w
            .text_system()
            .shape_line(name, style.size, std::slice::from_ref(&run), None);
        div()
            .flex()
            .w(full.width.ceil())
            .h(dp(20.))
            .min_w_0()
            .overflow_hidden()
            .child(
                canvas(
                    move |bounds, w, _| fit(&full, run.clone(), bounds.size.width, w),
                    move |bounds, line, w, cx| {
                        // The label can have a taller slot than its line box.
                        let origin =
                            point(bounds.left(), bounds.center().y - style.line_height * 0.5);
                        let _ = line.paint(origin, style.line_height, w, cx);
                    },
                )
                .h_full()
                .flex_1()
                .min_w_0(),
            )
    }
    fn tree_item(
        &self,
        mode: WorkspaceMode,
        ix: usize,
        w: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let source = self.tree_source(mode);
        let tree_row = &self.tree_for(mode).rows()[ix];
        let active = match &tree_row.entry {
            Entry::Directory { .. } => false,
            Entry::File(i) if mode == WorkspaceMode::File => self
                .sidebar_snapshot()
                .tab()
                .is_some_and(|t| t.path == self.sidebar_snapshot().entries()[*i].path),
            Entry::File(i) => {
                self.incoming
                    .as_ref()
                    .map_or(self.active_file, |next| next.selected)
                    == Some(*i)
            }
        };
        let p = self.colors.for_row(active);
        let focused = p.show_focus
            && mode == self.mode()
            && self.tree_focus.is_focused(w)
            && self.tree_for(mode).keyboard_row == Some(ix);
        let base = row()
            .group("tree-row")
            .w_full()
            .min_w_0()
            .h(dp(TREE_ROW_HEIGHT))
            .rounded(dp(10.))
            .px(dp(10.))
            .gap_2()
            .when(active, |s| s.bg(rgb(p.tint)))
            .when(focused, |s| {
                s.relative().child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(dp(10.))
                        .border(p.border_width)
                        .border_color(rgb(p.focus_ring()))
                        .debug_selector(|| "Tree focus".into()),
                )
            })
            .hover(hover_style::row(active, p))
            .cursor_pointer();
        // Only the name column clips. Counters are independent of depth and sidebar width.
        let name_column = div().flex_1().min_w_0().h_full().overflow_hidden();
        let branch = row()
            .relative()
            .w_full()
            .h_full()
            .gap_2()
            .pl(dp(tree_row.depth as f32 * INDENT))
            .when(!active && tree_row.depth > 0, |s| {
                s.child(indent_guides(ix, tree_row.depth, p))
            });
        match &tree_row.entry {
            Entry::Directory {
                path,
                label: directory,
                expanded,
                counts,
            } => {
                let folder = path.clone();
                let was_expanded = *expanded;
                let hint = path.to_string_lossy().into_owned();
                base.id(SharedString::from(format!("dir-{}", path.display())))
                    .debug_selector(|| format!("folder-{}", path.display()))
                    .capture_any_mouse_down(self.folder_secondary_click(
                        TreeFolder {
                            source,
                            row: ix,
                            path: path.clone(),
                            expanded: *expanded,
                        },
                        cx,
                    ))
                    .child(
                        name_column.child(
                            branch
                                .child(
                                    if *expanded {
                                        Symbol::FolderOpen
                                    } else {
                                        Symbol::FolderClosed
                                    }
                                    .icon(p.dim),
                                )
                                .child(
                                    self.fitted_label(directory, Typography::LabelMedium, p.dim, w)
                                        .flex_1()
                                        .debug_selector(|| format!("folder-name-{ix}")),
                                ),
                        ),
                    )
                    .when(
                        mode == WorkspaceMode::Diff && self.state.show_folder_line_counts,
                        |r| {
                            r.child(
                                label(format!("+{}  −{}", counts.added, counts.removed), p.dim)
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .debug_selector(|| format!("folder-counts-{ix}")),
                            )
                        },
                    )
                    .hover_tooltip(hint)
                    .on_click(cx.listener(move |v, _, _, cx| {
                        if !source.directory_current(v, ix, &folder, was_expanded) {
                            return;
                        }
                        v.current_tree_mut().toggle(&folder);
                        cx.notify();
                    }))
                    .into_any_element()
            }
            Entry::File(fi) => {
                let fi = *fi;
                let filename =
                    |name: &str| self.fitted_label(name, Typography::BodyCompact, p.text, w);
                if mode == WorkspaceMode::File {
                    let entry = &self.sidebar_snapshot().entries()[fi];
                    let target = TreeFile {
                        source,
                        index: fi,
                        path: Rc::from(entry.path.as_path()),
                    };
                    let hint = entry.path.display().to_string();
                    return base
                        .id(("tracked", fi))
                        .debug_selector(|| format!("tracked-{fi}"))
                        .capture_any_mouse_down(self.tree_secondary_click(target.clone(), cx))
                        .child(
                            name_column.child(
                                branch
                                    .child(crate::file_icons::image(
                                        crate::file_icons::filename_icon(&entry.name(), p.dark),
                                        12.,
                                    ))
                                    .child(
                                        filename(&entry.name())
                                            .debug_selector(move || format!("tracked-name-{fi}")),
                                    ),
                            ),
                        )
                        .hover_tooltip(hint)
                        .on_click(cx.listener(move |v, e: &ClickEvent, w, cx| {
                            if !target.current(v) {
                                return;
                            }
                            v.open_snapshot_from(
                                &target.path,
                                if e.modifiers().shift || e.click_count() > 1 {
                                    crate::snapshot::OpenMode::Permanent
                                } else {
                                    crate::snapshot::OpenMode::Preview
                                },
                                SelectionOrigin::TreeClick,
                                cx,
                            );
                            w.focus(&v.focus);
                        }))
                        .into_any_element();
                }
                let f = &self.tree_review().files[fi];
                let target = TreeFile {
                    source,
                    index: fi,
                    path: Rc::from(f.path.as_path()),
                };
                base.id(("file", fi))
                    .debug_selector(|| format!("sidebar-{fi}"))
                    .capture_any_mouse_down(self.tree_secondary_click(target.clone(), cx))
                    .child(
                        name_column.child(
                            branch
                                .child(crate::file_icons::icon(f, p.dark, 12.))
                                .child(
                                    filename(f.name())
                                        .id(("sidebar-name", fi))
                                        .debug_selector(|| format!("sidebar-name-{fi}")),
                                )
                                .when_some(file_badge(f.status, p, 12), |s, badge| {
                                    s.child(
                                        badge
                                            .with_tooltip(("sidebar-status", fi))
                                            .debug_selector(|| format!("sidebar-status-{fi}")),
                                    )
                                }),
                        ),
                    )
                    .when(f.status != 'D' && !f.binary, |s| {
                        s.child(
                            row()
                                .id(("counts", fi))
                                .debug_selector(|| format!("counts-{fi}"))
                                .flex_shrink_0()
                                .gap_1()
                                .child(label(
                                    format!("+{}", f.counts(self.state.show_whitespace).0),
                                    p.addition().ink,
                                ))
                                .child(label(
                                    format!("−{}", f.counts(self.state.show_whitespace).1),
                                    p.deletion().ink,
                                )),
                        )
                    })
                    .hover_tooltip(f.path.display().to_string())
                    .on_click(cx.listener(move |v, _, _, cx| {
                        if target.current(v) {
                            v.select_tree_file(fi, SelectionOrigin::TreeClick, cx)
                        }
                    }))
                    .into_any_element()
            }
        }
    }
    fn picker_row(
        &self,
        ix: usize,
        panel_width: Pixels,
        text: &PickerText,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let zoom = self.state.zoom;
        let width = panel_width - zoom.px(40.); // Two 8 px margins and 12 px insets.
        let picker = self.picker.as_ref().unwrap();
        let id = picker.results[ix];
        let disabled = picker.disabled(id);
        let highlighted = !disabled && ix == picker.selected;
        let p = self.colors.for_dialog().for_row(highlighted);
        let regular = |value: String, color, max| {
            text.prepare(text.label(value, color).fit(max), w).element()
        };
        let title = |value: String, max| {
            text.prepare(
                text.styled_label(value, p.text, Typography::LabelMedium)
                    .fit(max),
                w,
            )
            .element()
        };
        let version = picker.version;
        let source = (picker.kind == PickerKind::Files).then(|| self.tree_source(self.mode()));
        let mut tooltip = None;
        let (prefix, contents) = match picker.kind {
            PickerKind::External => {
                const GAP: f32 = 8.;
                let choice = &picker.requests[id];
                let repo = choice.target.repo.clone();
                let available = width - zoom.px(GAP);
                let repo_width = text.prepare(text.label(repo.clone(), p.dim), w).width();
                // Leave room for both parts even when either one is very long.
                let limit = available - repo_width.min(available * 0.4);
                let primary = text.label(choice.label.clone(), p.text);
                let label = text.prepare(primary.fit(limit), w);
                let remaining = available - label.width();
                if label.truncated(&choice.label) || repo_width > remaining {
                    tooltip = Some((
                        format!("{}  {repo}", choice.label),
                        "Full review label".into(),
                    ));
                }
                (
                    "review-choice",
                    row()
                        .gap(dp(GAP))
                        .child(
                            label
                                .element()
                                .debug_selector(|| format!("Review {}", choice.label)),
                        )
                        .child(
                            regular(repo, p.dim, remaining)
                                .debug_selector(|| format!("Repository {}", choice.target.repo)),
                        ),
                )
            }
            PickerKind::Branch(side) => {
                let branch = &picker.branches[id];
                tooltip = Some((
                    branch.name.clone(),
                    format!("Full branch name {}", branch.name),
                ));
                let current = if picker.incoming_branches.is_some() {
                    side.is_current_branch(&self.review, branch)
                } else {
                    picker.current_revision == Some(id)
                };
                let (icon, kind) = if branch.remote {
                    (Symbol::Cloud, "remote")
                } else {
                    (Symbol::Branch, "local")
                };
                (
                    "ref",
                    row()
                        .gap_2()
                        .min_w_0()
                        .w_full()
                        .child(
                            icon.icon(p.dim)
                                .debug_selector(|| format!("{kind} ref {}", branch.name)),
                        )
                        .child(
                            regular(
                                branch.name.clone(),
                                p.text,
                                width - zoom.px(if current { 48. } else { 24. }),
                            )
                            .flex_1(),
                        )
                        .when(current, |r| {
                            r.child(
                                Symbol::Check
                                    .icon(p.accent)
                                    .debug_selector(|| format!("current ref {}", branch.name)),
                            )
                        }),
                )
            }
            PickerKind::Files if self.files.enabled => {
                let entry = &self.sidebar_snapshot().entries()[id];
                let name = entry.name().into_owned();
                (
                    "quick-file",
                    column()
                        .min_w_0()
                        .child(
                            row()
                                .gap_2()
                                .child(crate::file_icons::image(
                                    crate::file_icons::filename_icon(&name, p.dark),
                                    12.,
                                ))
                                .child(regular(name, p.text, width - zoom.px(20.))),
                        )
                        .child(regular(entry.path.display().to_string(), p.dim, width)),
                )
            }
            PickerKind::Files => {
                let file = &self.tree_review().files[id];
                let badge = file_badge(file.status, p, 12);
                let reserved = zoom.px(if badge.is_some() { 40. } else { 20. });
                let path = if file.status == 'R' {
                    format!("{} → {}", file.before.display(), file.path.display())
                } else {
                    file.path.display().to_string()
                };
                (
                    "quick-file",
                    column()
                        .min_w_0()
                        .child(
                            row()
                                .gap_2()
                                .child(crate::file_icons::icon(file, p.dark, 12.))
                                .child(title(file.name().to_owned(), width - reserved))
                                .when_some(badge, |r, badge| r.child(badge.icon)),
                        )
                        .child(regular(path, p.dim, width)),
                )
            }
            PickerKind::Commit(side) if picker.worktree_row() == Some(id) => {
                let selected = side.pin(self.display_pins()) == Some(crate::git::WORKTREE);
                let (counts, count_width) = match picker.line_counts(id) {
                    None => (div().size(dp(16.)).child(spinner(p.dim, 16)), zoom.px(16.)),
                    ready => text.line_counts(ready, p, highlighted, w),
                };
                let reserved = count_width + zoom.px(if selected { 56. } else { 32. });
                (
                    "worktree",
                    row()
                        .w_full()
                        .gap_2()
                        .when(selected, |r| r.child(Symbol::Check.icon(p.accent)))
                        .child(Symbol::UncommittedChanges.icon(p.dim))
                        .child(div().flex_1().min_w_0().child(title(
                            crate::git::WORKTREE_LABEL.to_owned(),
                            width - reserved,
                        )))
                        .child(counts.debug_selector(|| "Uncommitted counts".into())),
                )
            }
            PickerKind::Commit(_)
                if picker.actions.latest == Some(id) || picker.actions.auto == Some(id) =>
            {
                let selected = picker.current_revision == Some(id);
                let (prefix, label, lines) = if picker.actions.auto == Some(id) {
                    let lines = if self.review.empty_base {
                        ["Compares the first commit", "with an empty tree."]
                    } else {
                        [
                            "Always compares the source commit",
                            "with the one before it.",
                        ]
                    };
                    ("auto", "Auto", lines)
                } else {
                    (
                        "latest",
                        "Latest",
                        [
                            "Always use the latest available commit.",
                            "Selecting a commit below will pin it.",
                        ],
                    )
                };
                let (detail, overflow) = text.action_detail(lines, p.dim, width, w);
                tooltip = overflow.map(|value| (value.to_string(), format!("{label} description")));
                let heading = row()
                    .gap_2()
                    .when(selected, |r| r.child(Symbol::Check.icon(p.accent)))
                    .child(title(label.into(), width - zoom.px(24.)));
                (prefix, column().min_w_0().child(heading).child(detail))
            }
            PickerKind::Commit(_) => {
                let commit = &picker.commits[id];
                let selected = picker.current_revision == Some(id);
                let fixed = |value: String, color| text.prepare(text.label(value, color), w);
                let sha = fixed(commit.sha[..7].to_string(), p.dim);
                let date = fixed(commit.date.clone(), p.dim);
                let (counts, count_width) =
                    text.line_counts(picker.line_counts(id), p, highlighted, w);
                let author_width = width - sha.width() - date.width() - count_width - zoom.px(24.);
                let meta = row()
                    .gap_2()
                    .min_w_0()
                    .overflow_hidden()
                    .child(sha.element())
                    .child(regular(commit.author.clone(), p.dim, author_width))
                    .child(date.element())
                    .child(counts);
                (
                    "commit",
                    column()
                        .min_w_0()
                        .child(
                            row()
                                .gap_2()
                                .when(selected, |r| r.child(Symbol::Check.icon(p.accent)))
                                .child(title(
                                    commit.subject.clone(),
                                    if selected {
                                        width - zoom.px(24.)
                                    } else {
                                        width
                                    },
                                )),
                        )
                        .child(meta),
                )
            }
        };
        div().w_full().px(dp(8.)).child(
            column()
                .id((prefix, id))
                .debug_selector(move || match prefix {
                    "latest" | "auto" => format!("{prefix}-0"),
                    _ => format!("{prefix}-{id}"),
                })
                .w_full()
                .min_w_0()
                .px_3()
                .h_full()
                .justify_center()
                .rounded(dp(10.))
                .when(disabled, |s| s.opacity(0.46))
                .when(!disabled, |s| {
                    s.cursor_pointer().hover(hover_style::row(highlighted, p))
                })
                .when(highlighted, |s| s.bg(rgb(p.tint)))
                .child(contents)
                .when_some(tooltip, |row, (name, selector)| {
                    tooltip_ui::picker_tooltip(row, name, selector)
                })
                .on_click(cx.listener(move |v, _, w, cx| {
                    if source.is_none_or(|s| s.current(v))
                        && v.picker
                            .as_ref()
                            .is_some_and(|p| p.version == version && p.results.get(ix) == Some(&id))
                    {
                        v.choose_result(id, w, cx);
                    }
                })),
        )
    }
    fn picker_results(
        &self,
        layout: PickerLayout,
        notice: Option<Div>,
        render_row: impl Fn(usize) -> Div,
        cx: &Context<Self>,
    ) -> Div {
        let picker = self.picker.as_ref().expect("open picker");
        let version = picker.version;
        let visible = picker.prepare_viewport(layout);
        // Bottom padding scrolls with the rows. Position each visible row from
        // the same origin to avoid cumulative rounding during scale-in.
        let content = div()
            .relative()
            .w_full()
            .h(layout.content_height(picker.results.len()))
            .flex_shrink_0()
            .children(notice)
            .children(visible.clone().map(|ix| {
                render_row(ix)
                    .absolute()
                    .top(layout.row_top(ix))
                    .h(layout.row_height)
            }))
            .when(matches!(picker.kind, PickerKind::Commit(_)), |list| {
                list.on_children_prepainted(cx.processor(move |v, _, _, cx| {
                    if v.picker.as_ref().is_some_and(|p| p.version == version) {
                        v.load_visible_counts(visible.clone(), cx);
                    }
                }))
            });
        column()
            .relative()
            .debug_selector(|| "Picker viewport".into())
            .h(layout.viewport)
            .flex_shrink_0()
            .child(
                column()
                    .id(("picker-results", version.session))
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&picker.scroll)
                    .child(content.id(("picker-page", version.results))),
            )
            .child(TrackStyle::RoundedBottom(POPUP_RADIUS).scrollbar(
                "picker-bar",
                &picker.scroll,
                self.colors.for_dialog(),
            ))
    }

    fn picker_input(&self, field: &Entity<InputState>, cx: &App) -> Input {
        let picker = self.picker.as_ref().expect("open picker");
        let zoom = self.state.zoom;
        borderless_input(field, cx)
            .when(picker.show_discovery_spinner(), |s| {
                s.pr(dp(INPUT_INSET + 24.))
            })
            .typography_px(Typography::BodySmall.resolve(zoom))
            .w_full()
            .bg(transparent_black())
    }

    pub(super) fn quick_picker(&self, w: &mut Window, cx: &Context<Self>) -> impl IntoElement {
        let picker = self.picker.as_ref().expect("open picker");
        let p = self.colors.for_dialog();
        let kind = picker.kind;
        let session = picker.version.session;
        let external = (kind == PickerKind::External).then(|| {
            self.integration
                .as_ref()
                .expect("external picker")
                .ui
                .as_ref()
        });
        let style = external.map(|ui| ui.modal_style());
        let field_height = style.as_ref().map_or(36., |s| s.field_height);
        let button_width = style.as_ref().map_or(0., |s| s.trailing_width);
        let entrance = self.entrance(
            (
                "picker-entry",
                kind.segment()
                    .unwrap_or(if external.is_some() { 5 } else { 4 }),
            ),
            w,
            cx,
        );
        let width = self
            .state
            .zoom
            .px(match kind {
                PickerKind::Branch(_) => 600.,
                PickerKind::External => style.as_ref().unwrap().width,
                PickerKind::Commit(_) => 480.,
                PickerKind::Files => 544.,
            })
            .min(w.viewport_size().width - self.state.zoom.px(16.));
        let trigger = kind.segment().map(|i| self.branch_bounds[i].get());
        let popup_top = trigger.map_or(self.state.zoom.px(64.), |b| {
            b.bottom() + self.state.zoom.px(4.)
        });
        let available =
            (w.viewport_size().height - popup_top - self.state.zoom.px(field_height + 12.))
                .max(self.state.zoom.px(0.));
        let zoom = self.state.zoom;
        let row_height = (zoom.px(kind.row_height()) * w.scale_factor()).round() / w.scale_factor();
        let bottom_padding = zoom.px(8.);
        let text = PickerText::new(self, entrance.scale, w);
        let (field, hint) = match kind {
            PickerKind::Branch(_) => (&self.ui.branches, "Find a branch"),
            PickerKind::Commit(_) => (&self.ui.commits, "Find a commit by message, author, or SHA"),
            PickerKind::Files => (&self.ui.quick, "Find a file"),
            PickerKind::External => (&self.ui.quick, style.as_ref().unwrap().hint),
        };
        let placeholder = field
            .read(cx)
            .value()
            .is_empty()
            .then(|| text.placeholder(hint, p.dim, width - zoom.px(button_width), w));
        let progress = self
            .review_busy()
            .then(|| self.load_progress())
            .flatten()
            .map(|(message, token)| {
                let (text, height) = text.message(message, None, width - zoom.px(88.), p, w);
                let height = height.max(zoom.px(BUTTON_HEIGHT + 8.));
                let cancel = button(
                    ("cancel-review", session),
                    "Cancel",
                    false,
                    p,
                    cx,
                    move |v, w, cx| v.cancel_load(&token, w, cx),
                )
                .debug_selector(|| "Cancel review".into());
                let content = row()
                    .w_full()
                    .h(height * entrance.scale)
                    .pr(dp(12.))
                    .child(text.flex_1().min_w_0())
                    .child(div().pb(dp(8.)).child(cancel));
                (content, height)
            });
        let message = if let Some(error) = &picker.review_error {
            Some(text.message(error, Some(Severity::Error), width, p, w))
        } else if picker.loading_history || external.is_some() {
            None
        } else if let Some(message) = picker.history_message.as_ref() {
            let severity = if picker.commits.is_empty() {
                Some(Severity::Error)
            } else if self.review.default_branch.is_none() {
                Some(Severity::Warning)
            } else {
                None
            };
            Some(text.message(message, severity, width, p, w))
        } else if let Some(message) = &picker.branch_warning {
            Some(text.message(message, Some(Severity::Warning), width, p, w))
        } else if picker.results.is_empty() {
            let message = match kind {
                PickerKind::Branch(_) if picker.show_discovery_spinner() => {
                    "Checking remote branches…"
                }
                PickerKind::Branch(_) => "No matching branches",
                PickerKind::Commit(_) => "No matching commits",
                PickerKind::Files if self.files.enabled && self.sidebar_snapshot().listing => {
                    "Loading files…"
                }
                PickerKind::Files if self.files.enabled => "No matching files",
                PickerKind::Files => "No matching changed files",
                PickerKind::External => unreachable!(),
            };
            Some(text.message(message, None, width, p, w))
        } else {
            None
        };
        // Revision notices stay fixed. External errors share the choices' scroll
        // origin and contribute to both the scroll extent and row positions.
        let (fixed, scrolling) = if external.is_some() {
            (None, message)
        } else {
            (message, None)
        };
        let fixed_height = fixed.as_ref().map_or(px(0.), |(_, h)| *h);
        let notice_height = scrolling.as_ref().map_or(px(0.), |(_, h)| *h);
        let rows_height = if picker.results.is_empty() {
            px(0.)
        } else {
            row_height * picker.results.len() + bottom_padding
        };
        let list_height = progress
            .as_ref()
            .map_or(notice_height + rows_height, |(_, height)| *height)
            .min(row_height * 8 + bottom_padding)
            .min((available - fixed_height).max(px(0.)));
        let height = if picker.loading_history {
            zoom.px(360.).min(available + zoom.px(36.))
        } else {
            zoom.px(field_height) + fixed_height + list_height
        };
        let placement = trigger
            .map_or(Placement::TopCenter, Placement::Control)
            .prepare(size(width, height), w);
        let layout = PickerLayout {
            notice_height: notice_height * entrance.scale,
            row_height: row_height * entrance.scale,
            bottom_padding: bottom_padding * entrance.scale,
            viewport: list_height * entrance.scale,
        };
        let title = external.map_or("", |ui| ui.command().label);
        // Integrations can add their own submit button. Give those controls the
        // same lifetime as the choices they submit, including a new input value.
        let popup_id = if external.is_some() {
            ElementId::from(SharedString::from(format!(
                "review-picker-{session}-{}",
                picker.version.results
            )))
        } else {
            ElementId::from(("quick-picker", session))
        };
        let popup = popup_surface(popup_id, p, zoom)
            .debug_selector(move || {
                match kind {
                    PickerKind::Branch(_) => "Branch picker",
                    PickerKind::Commit(_) => "Commit picker",
                    PickerKind::Files => "Quick Open",
                    PickerKind::External => title,
                }
                .into()
            })
            .key_context("FilePicker")
            .w(width * entrance.scale)
            .h(height * entrance.scale)
            .capture_key_down(cx.listener(move |v, e: &KeyDownEvent, w, cx| {
                if v.review_busy() {
                    w.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                let Some(picker) = v.picker.as_mut().filter(|p| p.version.session == session)
                else {
                    return;
                };
                match e.keystroke.key.as_str() {
                    "up" | "down" if picker.pending.is_some() => picker
                        .pending
                        .as_mut()
                        .unwrap()
                        .steps
                        .push(if e.keystroke.key == "up" { -1 } else { 1 }),
                    "enter" if picker.kind == PickerKind::External => v.submit_review(None, cx),
                    "enter" if picker.pending.is_some() => {
                        picker.pending.as_mut().unwrap().enter = true
                    }
                    "up" => picker.step(-1),
                    "down" => picker.step(1),
                    "enter" => {
                        if let Some(&fi) = picker.results.get(picker.selected) {
                            v.choose_result(fi, w, cx)
                        }
                    }
                    "escape" => v.dismiss_picker(w, cx),
                    _ => return,
                }
                v.popup_keys.consume(&e.keystroke);
                w.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }));
        let results = if let Some((progress, _)) = progress {
            Some(progress)
        } else if !picker.loading_history && list_height > px(0.) {
            Some(self.picker_results(
                layout,
                scrolling.map(|(element, _)| element),
                |ix| self.picker_row(ix, width, &text, w, cx),
                cx,
            ))
        } else {
            None
        };
        let popup = if let Some(ui) = external {
            ui.modal(crate::integration::ReviewModal {
                host: crate::integration::ReviewHost {
                    viewer: cx.weak_entity(),
                    picker: Some(picker.version),
                },
                colors: p,
                surface: popup,
                input: self.picker_input(field, cx),
                placeholder,
                separator: scroll_separator(
                    &picker.edge,
                    picker.scroll.clone(),
                    p.border,
                    p.border_width,
                )
                .bottom_0()
                .into_any_element(),
                results,
                busy: self.review_busy(),
                can_submit: self.review_link(None, cx).is_some(),
            })
        } else {
            popup
                .child(
                    div()
                        .id("picker-search")
                        .relative()
                        .debug_selector(|| "Picker search".into())
                        .w_full()
                        .h(dp(field_height))
                        .flex_shrink_0()
                        .child(
                            // Keep the real editor, cursor and IME in one coordinate
                            // system if typing begins during the first 150 ms.
                            self.picker_input(field, cx),
                        )
                        .children(placeholder)
                        .when(picker.show_discovery_spinner(), |s| {
                            s.child(
                                div()
                                    .absolute()
                                    .top(dp(10.))
                                    .right(dp(INPUT_INSET))
                                    .size(dp(16.))
                                    .debug_selector(|| "Branch discovery spinner".into())
                                    .child(spinner(p.dim, 16)),
                            )
                        })
                        .child(
                            scroll_separator(
                                &picker.edge,
                                picker.scroll.clone(),
                                p.border,
                                p.border_width,
                            )
                            .bottom_0(),
                        ),
                )
                .when(picker.loading_history, |s| {
                    s.child(
                        row().flex_1().w_full().justify_center().child(
                            div()
                                .debug_selector(|| "Commit history spinner".into())
                                .child(spinner(p.dim, 24)),
                        ),
                    )
                })
                .children(fixed.map(|(element, _)| element))
                .children(results)
        };
        let entrance = entrance.with_scrim(p.picker_backdrop(trigger.is_some()));
        if let Some(anchor) = trigger {
            // Observe the press without covering the controls underneath. The
            // trigger's own click toggles the picker, so do not dismiss it twice.
            let dropdown =
                popup.on_mouse_down_out(cx.listener(move |v, event: &MouseDownEvent, w, cx| {
                    if !anchor.contains(&event.position)
                        && v.picker
                            .as_ref()
                            .is_some_and(|p| p.version.session == session)
                    {
                        v.dismiss_picker(w, cx);
                    }
                }));
            return entrance.panel(dropdown, placement).into_any_element();
        }
        popup_backdrop("quick-backdrop")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v, _, w, cx| {
                    if v.review_busy()
                        || v.picker
                            .as_ref()
                            .is_none_or(|p| p.version.session != session)
                    {
                        w.prevent_default();
                        cx.stop_propagation();
                        return;
                    }
                    v.dismiss_picker(w, cx);
                    cx.stop_propagation()
                }),
            )
            .child(entrance.panel(popup, placement))
            .into_any_element()
    }
}
