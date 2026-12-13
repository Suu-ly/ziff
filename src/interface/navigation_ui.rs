use super::*;
use crate::navigation::{Entry, TREE_ROW_HEIGHT};

const INDENT: f32 = 8.;

// Each virtual row owns just its segments. Skip the parts covered by the
// row highlight while keeping the other branches visible on tree hover.
fn indent_guides(ix: usize, depth: usize, color: u32) -> Div {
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
                        .w(dp(1.))
                        .bg(rgb(color))
                        .debug_selector(|| format!("tree-guide-{ix}-{level}"))
                })),
        )
}

impl Viewer {
    pub(super) fn file_tree(&self, cx: &Context<Self>) -> impl IntoElement {
        let mut list = gpui_component::v_virtual_list(
            cx.entity(),
            if self.files.enabled {
                "snapshot-tree"
            } else {
                "changed-file-tree"
            },
            self.displayed_tree().row_sizes.clone(),
            |v, range, w, cx| range.map(|ix| v.tree_item(ix, w, cx)).collect(),
        )
        .track_scroll(self.tree_scroll())
        .w_full()
        .min_w_0()
        .overflow_x_hidden()
        .flex_1()
        .min_h_0();
        // GPUI otherwise translates a purely horizontal wheel event into vertical movement.
        list.style().restrict_scroll_to_axis = Some(true);
        list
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

    pub(super) fn definition_label(&self, title: &str, w: &Window) -> Div {
        let style = TextStyle {
            color: rgb(self.colors.text).into(),
            ..w.text_style()
        };
        self.measured_label(title, px(12.), style, Self::fit_definition, w)
    }

    pub(super) fn fitted_label(&self, name: &str, size: Pixels, w: &Window) -> Div {
        let style = TextStyle {
            color: rgb(self.colors.text).into(),
            ..w.text_style()
        };
        self.styled_fitted_label(name, size, style, w)
    }

    pub(super) fn styled_fitted_label(
        &self,
        name: &str,
        size: Pixels,
        style: TextStyle,
        w: &Window,
    ) -> Div {
        self.measured_label(name, size, style, Self::fit_filename, w)
    }

    fn measured_label(
        &self,
        name: &str,
        size: Pixels,
        style: TextStyle,
        fit: fn(&ShapedLine, TextRun, Pixels, &Window) -> ShapedLine,
        w: &Window,
    ) -> Div {
        let size = size * self.state.zoom.factor();
        let name = SharedString::from(name.to_owned());
        let mut run = style.to_run(name.len());
        run.font.family = self.state.interface_font.family().into();
        let full = w
            .text_system()
            .shape_line(name.clone(), size, std::slice::from_ref(&run), None);
        div()
            .flex()
            .w(full.width.ceil())
            .h(dp(20.))
            .min_w_0()
            .overflow_hidden()
            .child(
                canvas(
                    move |bounds, w, _| fit(&full, run.clone(), bounds.size.width, w),
                    |bounds, line, w, cx| {
                        let _ = line.paint(bounds.origin, bounds.size.height, w, cx);
                    },
                )
                .h_full()
                .flex_1()
                .min_w_0(),
            )
    }
    fn tree_item(&self, ix: usize, w: &Window, cx: &Context<Self>) -> AnyElement {
        let tree_row = &self.displayed_tree().rows()[ix];
        let p = self.colors;
        let active = match &tree_row.entry {
            Entry::Directory { .. } => false,
            Entry::File(i) if self.files.enabled => self
                .files
                .tab()
                .is_some_and(|t| t.path == self.files.entries()[*i].path),
            Entry::File(i) => self.active_file == Some(*i),
        };
        let base = row()
            .group("tree-row")
            .w_full()
            .min_w_0()
            .h(dp(TREE_ROW_HEIGHT))
            .rounded(dp(10.))
            .pl(dp(10.))
            .pr_2()
            .gap_2()
            .when(active, |s| s.bg(rgb(p.tint)))
            .hover(move |s| s.bg(rgb(if active { p.tint } else { p.layer })))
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
                s.child(indent_guides(ix, tree_row.depth, p.tree_guide()))
            });
        match &tree_row.entry {
            Entry::Directory {
                path,
                label: directory,
                expanded,
                counts,
            } => {
                let folder = path.clone();
                let hint = path.to_string_lossy().into_owned();
                let style = TextStyle {
                    color: rgb(p.dim).into(),
                    font_weight: FontWeight::MEDIUM,
                    ..w.text_style()
                };
                base.id(SharedString::from(format!("dir-{}", path.display())))
                    .debug_selector(|| format!("folder-{}", path.display()))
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
                                    self.styled_fitted_label(directory, px(12.), style, w)
                                        .flex_1()
                                        .debug_selector(|| format!("folder-name-{ix}")),
                                ),
                        ),
                    )
                    .when(
                        !self.files.enabled && self.state.show_folder_line_counts,
                        |r| {
                            r.child(
                                label(format!("+{}  −{}", counts.added, counts.removed), p.dim)
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .debug_selector(|| format!("folder-counts-{ix}")),
                            )
                        },
                    )
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                    })
                    .on_click(cx.listener(move |v, _, _, cx| {
                        if v.files.enabled {
                            v.files.tree.toggle(&folder);
                        } else {
                            v.tree.toggle(&folder);
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            }
            Entry::File(fi) => {
                let fi = *fi;
                if self.files.enabled {
                    let entry = &self.files.entries()[fi];
                    let path = entry.path.clone();
                    let hint = path.display().to_string();
                    return base
                        .id(("tracked", fi))
                        .debug_selector(|| format!("tracked-{fi}"))
                        .child(
                            name_column.child(
                                branch
                                    .child(crate::file_icons::image(
                                        crate::file_icons::filename_icon(&entry.name(), p.dark),
                                        12.,
                                    ))
                                    .child(
                                        self.fitted_label(&entry.name(), px(13.), w)
                                            .debug_selector(move || format!("tracked-name-{fi}")),
                                    ),
                            ),
                        )
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                        })
                        .on_click(cx.listener(move |v, e: &ClickEvent, w, cx| {
                            v.open_snapshot_file(&path, e.modifiers().shift, cx);
                            w.focus(&v.focus);
                        }))
                        .into_any_element();
                }
                let f = &self.review.files[fi];
                let hint = paths_tooltip(f);
                base.id(("file", fi))
                    .debug_selector(|| format!("sidebar-{fi}"))
                    .child(
                        name_column.child(
                            branch
                                .child(crate::file_icons::icon(f, p.dark, 12.))
                                .child(
                                    self.fitted_label(f.name(), px(13.), w)
                                        .id(("sidebar-name", fi))
                                        .debug_selector(|| format!("sidebar-name-{fi}")),
                                )
                                .when_some(file_badge(f.status, p, 12), |s, icon| {
                                    s.child(
                                        icon.id(("sidebar-status", fi))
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
                                    p.plus,
                                ))
                                .child(label(
                                    format!("−{}", f.counts(self.state.show_whitespace).1),
                                    p.minus,
                                )),
                        )
                    })
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                    })
                    .on_click(cx.listener(move |v, _, _, cx| v.jump(fi, None, cx)))
                    .into_any_element()
            }
        }
    }
    fn picker_row(&self, ix: usize, w: &Window, cx: &Context<Self>) -> AnyElement {
        let picker = self.picker.as_ref().unwrap();
        let length = picker.results.len();
        let id = picker.results[ix];
        let p = self.colors;
        let (prefix, contents) = match picker.kind {
            PickerKind::Branch(side) => {
                let branch = &self.review.refs[id];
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
                        .child(self.fitted_label(&branch.name, px(12.), w).flex_1())
                        .when(branch.name == side.name(&self.review), |r| {
                            r.child(
                                Symbol::Check
                                    .icon(p.accent)
                                    .debug_selector(|| format!("current ref {}", branch.name)),
                            )
                        }),
                )
            }
            PickerKind::Files if self.files.enabled => {
                let entry = &self.files.entries()[id];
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
                                .child(label(name, p.text).truncate()),
                        )
                        .child(label(entry.path.display().to_string(), p.dim).truncate()),
                )
            }
            PickerKind::Files => {
                let file = &self.review.files[id];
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
                                .child(
                                    label(file.name().to_owned(), p.text)
                                        .min_w_0()
                                        .truncate()
                                        .font_weight(FontWeight::MEDIUM),
                                )
                                .when_some(file_badge(file.status, p, 12), |r, b| r.child(b)),
                        )
                        .child(label(path, p.dim).truncate()),
                )
            }
            PickerKind::Commit(side) => {
                let choice = picker.commit_choice(id);
                let commit = choice.commit;
                let selected = side.pin(&self.review.pins) == choice.pinned_sha;
                let mut meta = row()
                    .gap_2()
                    .min_w_0()
                    .child(label(commit.sha[..7].to_string(), p.dim).flex_shrink_0())
                    .child(label(commit.author.clone(), p.dim).min_w_0().truncate())
                    .child(label(commit.date.clone(), p.dim).flex_shrink_0());
                meta = match picker.counts.get(&choice.index) {
                    Some(Some((added, removed))) => meta
                        .child(label(format!("+{added}"), p.plus).flex_shrink_0())
                        .child(label(format!("−{removed}"), p.minus).flex_shrink_0()),
                    Some(None) => meta.child(label("Counts unavailable", p.dim)),
                    None => meta.child(label("…", p.dim)),
                };
                let title = if choice.pinned_sha.is_none() {
                    format!("Latest · {}", commit.subject)
                } else {
                    commit.subject.clone()
                };
                (
                    if choice.pinned_sha.is_none() {
                        "latest"
                    } else {
                        "commit"
                    },
                    column()
                        .min_w_0()
                        .child(
                            row()
                                .gap_2()
                                .when(selected, |r| r.child(Symbol::Check.icon(p.accent)))
                                .child(
                                    label(title, p.text)
                                        .min_w_0()
                                        .truncate()
                                        .font_weight(FontWeight::MEDIUM),
                                ),
                        )
                        .child(meta),
                )
            }
        };
        div()
            .w_full()
            .px(dp(8.))
            .when(ix == 0, |s| s.pt(dp(8.)))
            .when(ix + 1 == length, |s| s.pb(dp(8.)))
            .child(
                column()
                    .id((prefix, id))
                    .debug_selector(move || format!("{prefix}-{id}"))
                    .w_full()
                    .min_w_0()
                    .px_3()
                    .h(dp(picker.kind.row_height()))
                    .justify_center()
                    .rounded(dp(10.))
                    .cursor_pointer()
                    .when(ix == picker.selected, |s| s.bg(rgb(p.tint)))
                    .hover(move |s| s.bg(rgb(p.layer)))
                    .child(contents)
                    .when(matches!(picker.kind, PickerKind::Branch(_)), |row| {
                        let name = self.review.refs[id].name.clone();
                        row.tooltip(move |w, cx| {
                            let name = name.clone();
                            gpui_component::tooltip::Tooltip::element(move |w, _| {
                                div()
                                    .max_w(w.viewport_size().width - w.rem_size() * 3.)
                                    .debug_selector(|| format!("Full branch name {name}"))
                                    .child(name.clone())
                            })
                            .build(w, cx)
                        })
                    })
                    .on_click(cx.listener(move |v, _, w, cx| v.choose_result(id, w, cx))),
            )
            .into_any_element()
    }
    pub(super) fn quick_picker(&self, w: &Window, cx: &Context<Self>) -> impl IntoElement {
        let picker = self.picker.as_ref().expect("open picker");
        let p = self.colors;
        let kind = picker.kind;
        let width = self
            .state
            .zoom
            .px(match kind {
                PickerKind::Branch(_) => 600.,
                PickerKind::Commit(_) => 480.,
                PickerKind::Files => 544.,
            })
            .min(w.viewport_size().width - self.state.zoom.px(16.));
        let trigger = kind.segment().map(|i| self.branch_bounds[i].get());
        let popup_top = trigger.map_or(self.state.zoom.px(64.), |b| {
            b.bottom() + self.state.zoom.px(4.)
        });
        let available = (w.viewport_size().height - popup_top - self.state.zoom.px(36. + 12.))
            .max(self.state.zoom.px(0.));
        let list_height = (self.state.zoom.px(kind.row_height()) * picker.results.len().min(8)
            + self.state.zoom.px(16.))
        .min(available);
        let results = gpui_component::v_virtual_list(
            cx.entity(),
            "picker-results",
            picker.row_sizes.clone(),
            |v, range, w, cx| {
                v.load_visible_counts(range.clone(), cx);
                range.map(|ix| v.picker_row(ix, w, cx)).collect()
            },
        )
        .track_scroll(&picker.scroll)
        .w_full()
        .h(list_height)
        .flex_shrink_0();
        let popup = popup_surface("quick-picker", p)
            .debug_selector(move || {
                match kind {
                    PickerKind::Branch(_) => "Branch picker",
                    PickerKind::Commit(_) => "Commit picker",
                    PickerKind::Files => "Quick Open",
                }
                .into()
            })
            .key_context("FilePicker")
            .w(width)
            .capture_key_down(cx.listener(|v, e: &KeyDownEvent, w, cx| {
                let Some(picker) = v.picker.as_mut() else {
                    return;
                };
                match e.keystroke.key.as_str() {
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
                w.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                div()
                    .id("picker-search")
                    .relative()
                    .debug_selector(|| "Picker search".into())
                    .w_full()
                    .h(dp(36.))
                    .flex_shrink_0()
                    .child(
                        input(
                            match kind {
                                PickerKind::Branch(_) => &self.ui.branches,
                                PickerKind::Commit(_) => &self.ui.commits,
                                PickerKind::Files => &self.ui.quick,
                            },
                            p,
                            w,
                            cx,
                        )
                        .w_full()
                        .border_0()
                        .bg(rgb(p.panel))
                        .rounded_t(dp(20.))
                        .rounded_b(dp(0.)),
                    )
                    .child(
                        scroll_separator(&picker.edge, picker.scroll.base_handle().clone(), p)
                            .bottom_0(),
                    ),
            )
            .when(picker.loading_history, |s| {
                let height = self
                    .state
                    .zoom
                    .px(360.)
                    .min(available + self.state.zoom.px(36.));
                s.h(height).child(
                    row().flex_1().w_full().justify_center().child(
                        div()
                            .debug_selector(|| "Commit history spinner".into())
                            .child(spinner(p.dim, 24)),
                    ),
                )
            })
            .when(
                !picker.loading_history
                    && (picker.results.is_empty() || picker.history_message.is_some()),
                |s| {
                    s.child(
                        label(
                            picker.history_message.clone().unwrap_or_else(|| {
                                match kind {
                                    PickerKind::Branch(_) => "No matching branches",
                                    PickerKind::Commit(_) => "No matching commits",
                                    PickerKind::Files
                                        if self.files.enabled && self.files.listing =>
                                    {
                                        "Loading files…"
                                    }
                                    PickerKind::Files if self.files.enabled => "No matching files",
                                    PickerKind::Files => "No matching changed files",
                                }
                                .into()
                            }),
                            p.dim,
                        )
                        .p(dp(8.)),
                    )
                },
            )
            .when(!picker.loading_history && !picker.results.is_empty(), |s| {
                s.child(
                    column()
                        .relative()
                        .h(list_height)
                        .flex_shrink_0()
                        .child(results)
                        .child(scrollbar::area(
                            "picker-bar",
                            picker.scroll.base_handle(),
                            p,
                        )),
                )
            });
        let popup = if let Some(trigger) = trigger {
            let left = trigger
                .left()
                .min(w.viewport_size().width - width - self.state.zoom.px(8.))
                .max(self.state.zoom.px(8.));
            popup.absolute().left(left).top(popup_top)
        } else {
            popup
        };
        popup_backdrop("quick-backdrop")
            .when(trigger.is_some(), |s| {
                s.bg(black().opacity(if p.dark { 0.25 } else { 0.12 }))
            })
            .when(trigger.is_none(), |s| {
                s.pt(dp(64.)).bg(black().opacity(0.24))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v, event: &MouseDownEvent, w, cx| {
                    let segment = [
                        PickerKind::Branch(RefSide::Source),
                        PickerKind::Commit(RefSide::Source),
                        PickerKind::Branch(RefSide::Target),
                        PickerKind::Commit(RefSide::Target),
                    ]
                    .into_iter()
                    .find(|k| {
                        trigger.is_some()
                            && v.branch_bounds[k.segment().unwrap()]
                                .get()
                                .contains(&event.position)
                    });
                    if let Some(next) = segment {
                        v.pick_revision(next, w, cx);
                    } else {
                        v.dismiss_picker(w, cx);
                    }
                    cx.stop_propagation()
                }),
            )
            .child(popup)
    }
}
