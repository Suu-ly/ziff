use super::*;
use std::time::Instant;

#[derive(Clone, Copy)]
struct PanelNote<'a> {
    index: usize,
    note: &'a Note,
    exit: Option<&'a NoteExit>,
}

impl PanelNote<'_> {
    fn anchor(self, viewer: &Viewer) -> Option<crate::annotations::Anchor> {
        self.exit
            .map_or_else(|| viewer.anchors[self.index], |exit| exit.anchor)
    }

    fn interactive(self, resolved: bool) -> bool {
        self.exit.is_none() && self.note.resolved == resolved
    }

    fn fraction(self, viewer: &Viewer, resolved: bool, frame: Instant) -> f32 {
        if let Some(exit) = self.exit {
            return exit.fraction(resolved, frame);
        }
        let Some(transfer) = viewer.note_transfers.get(&self.index) else {
            return if self.note.resolved == resolved {
                1.
            } else {
                0.
            };
        };
        let fraction = transfer.value_at(frame) as f32;
        if resolved { fraction } else { 1. - fraction }
    }

    fn height(self, viewer: &Viewer, resolved: bool) -> Pixels {
        match self.exit {
            Some(exit) => exit.heights[resolved as usize],
            None => viewer
                .note_sizes
                .get(&(self.index, resolved))
                .map(|s| s.height),
        }
        .unwrap_or_else(|| viewer.state.zoom.px(180.))
    }
}

#[derive(Clone, Copy)]
pub(super) struct NoteTarget {
    document: DocumentTarget,
    revision: u64,
    inline: bool,
}

impl NoteTarget {
    pub(super) fn new(viewer: &Viewer, inline: bool) -> Self {
        Self {
            document: viewer.document_target(WorkspaceMode::Diff),
            revision: viewer.note_revision,
            inline,
        }
    }

    fn visible(self, viewer: &Viewer) -> bool {
        self.revision == viewer.note_revision && (self.inline || viewer.page == Page::Notes)
    }

    fn current(self, viewer: &Viewer) -> bool {
        if !self.visible(viewer) {
            return false;
        }
        // The panel operates on saved notes even while a replacement diff loads.
        if self.inline {
            self.document.current(viewer)
        } else {
            self.document.workspace_current(viewer)
        }
    }

    fn can_navigate(self, viewer: &Viewer) -> bool {
        self.document.current(viewer) && viewer.can_navigate_notes()
    }

    pub(super) fn editing(self, viewer: &Viewer) -> bool {
        // The editor remains mounted over the incoming diff for cancellation.
        self.visible(viewer)
            && self.document == viewer.document_target(viewer.mode())
            && !viewer.is_loading(LoadTrigger::Repository)
            && viewer.draft.is_some()
            && viewer.inline_draft.is_some() == self.inline
    }

    fn live(self, viewer: &Viewer, index: usize, resolved: bool) -> bool {
        self.current(viewer)
            && viewer
                .state
                .notes
                .get(index)
                .is_some_and(|note| note.resolved == resolved)
            && viewer.anchors.get(index).is_some()
    }
}

#[derive(Clone, Copy)]
enum NoteAction {
    Edit,
    Copy,
    Open,
    Resolve,
    Delete,
}

impl NoteAction {
    fn enabled(self, viewer: &Viewer, index: usize) -> bool {
        match self {
            Self::Copy | Self::Open => true,
            Self::Edit => viewer.can_edit_notes(),
            // Both operations discard an edit on the affected note. During
            // refresh only Cancel may dismiss the read-only draft.
            Self::Resolve | Self::Delete => {
                viewer.can_navigate_notes()
                    || !matches!(&viewer.draft, Some((Some(i), _)) if *i == index)
            }
        }
    }

    fn activate(
        self,
        viewer: &mut Viewer,
        index: usize,
        inline: bool,
        w: &mut Window,
        cx: &mut Context<Viewer>,
    ) {
        match self {
            Self::Edit => viewer.edit_note(index, inline, w, cx),
            Self::Copy => viewer.copy_notes(Some(index), cx),
            Self::Open => viewer.open_note_file(index, cx),
            Self::Resolve => viewer.resolve_note(index, cx),
            Self::Delete => viewer.delete_note(index, cx),
        }
    }
}

impl Viewer {
    fn live_note(&self, index: usize) -> PanelNote<'_> {
        PanelNote {
            index,
            note: &self.state.notes[index],
            exit: None,
        }
    }

    // Merge exits into the filtered sequence without copying the list or
    // mounting offscreen cards. Exit indices belong to a separate UI namespace.
    fn panel_notes(&self) -> impl Iterator<Item = PanelNote<'_>> + Clone {
        let mut live = self
            .state
            .notes
            .iter()
            .enumerate()
            .filter(|(_, note)| note.belongs(&self.review, self.session.as_ref()))
            .peekable();
        let mut exits = self.note_exits.iter().enumerate().peekable();
        std::iter::from_fn(move || {
            if let Some(&(_, exit)) = exits.peek()
                && live.peek().is_none_or(|(i, _)| exit.before <= *i)
            {
                let (index, exit) = exits.next()?;
                return Some(PanelNote {
                    index,
                    note: &exit.note,
                    exit: Some(exit),
                });
            }
            live.next().map(|(i, _)| self.live_note(i))
        })
    }

    pub(crate) fn add_note_button(
        &self,
        at: Point<Pixels>,
        w: &mut Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let p = self.colors;
        let document = self.document_target(WorkspaceMode::Diff);
        let selection = self.selection;
        let (pressed, pressed_ink) = p.action_colors(true);
        let button = button_shape(("annotate", self.document_layout), p)
            .debug_selector(|| "Add note".into())
            .h(dp(34.))
            .px_3()
            .gap_2()
            .occlude()
            .on_scroll_wheel(cx.listener(Viewer::scroll_diff_overlay))
            .shadow(Elevation::Menu.shadows(self.state.zoom))
            .bg(rgb(p.accent_fill))
            .when_some(p.accent_outline(p.bg), |s, ink| s.border_color(rgb(ink)))
            .text_color(rgb(p.on_accent))
            .hover(hover_style::primary(p))
            .active(move |s| s.bg(rgb(pressed)).text_color(rgb(pressed_ink)))
            .when(p.show_focus, |s| {
                s.focus(move |s| s.border_color(rgb(p.strong_outline())))
            })
            .child(Symbol::AddNote.icon(p.on_accent))
            .child(div().typography(Typography::LabelMedium).child("Add note"))
            .on_click(cx.listener(move |v, _, w, cx| {
                cx.stop_propagation();
                if v.can_edit_notes()
                    && document.current(v)
                    && selection == v.selection
                    && v.inline_draft.is_none()
                {
                    v.begin_note(w, cx)
                }
            }));
        self.entrance("add-note-entry", w, cx)
            .panel(button, Placement::Selection(at))
    }

    pub(super) fn annotation_row(&self, split: bool) -> Div {
        row()
            .relative()
            .w_full()
            .min_w_0()
            .bg(rgb(self.colors.bg))
            .when(split, |r| {
                r.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(relative(0.5))
                        .debug_selector(|| "Note divider".into())
                        .w(self.colors.border_width)
                        .bg(rgb(self.colors.comparison_divider())),
                )
            })
    }

    pub(super) fn annotation_block(&self, row: usize, index: usize, cx: &Context<Self>) -> Div {
        let note = &self.state.notes[index];
        let split = self.split_note(self.rows[row].file(), note);
        self.annotation_row(split)
            .when(split && note.side == Side::Source, |r| {
                r.child(div().w(relative(0.5)).flex_shrink_0())
            })
            .child(
                div()
                    .w(relative(if split { 0.5 } else { 1. }))
                    .min_w_0()
                    .px(dp(FLOATING_INSET))
                    .pt(dp(FLOATING_INSET))
                    .pb(dp(self.note_bottom_inset(row)))
                    .child(self.inline_note(index, cx)),
            )
    }

    fn inline_note(&self, i: usize, cx: &Context<Self>) -> impl IntoElement {
        let p = self.colors;
        column()
            .id(("inline-note-card", i))
            .debug_selector(|| format!("inline-note-card-{i}"))
            .bg(rgb(p.gap_surface()))
            .border(p.border_width)
            .border_color(rgb(p.border))
            .rounded(dp(12.))
            .p(self.state.zoom.px(12.) - p.border_width)
            .gap(dp(NOTE_ACTION_GAP))
            .child(
                label(self.state.notes[i].attributed_comment(), p.text)
                    .id(("inline-note", i))
                    .debug_selector(|| format!("inline-note-{i}"))
                    .typography(Typography::BodyMedium)
                    .whitespace_normal(),
            )
            .child(self.note_actions(self.live_note(i), None, cx))
    }

    fn note_actions(
        &self,
        card: PanelNote<'_>,
        section: Option<bool>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let i = card.index;
        let p = self.colors;
        let resolved = section.unwrap_or(card.note.resolved);
        let interactive = card.interactive(resolved) && (section.is_some() || !self.files.enabled);
        let inline = section.is_none();
        let target = NoteTarget::new(self, inline);
        let copied = card
            .exit
            .map_or_else(|| self.copied.contains_key(&Some(i)), |exit| exit.copied);
        let actions = [
            (NoteAction::Edit, "edit", "Edit".into(), Symbol::Edit),
            (
                NoteAction::Copy,
                "copy",
                if copied { "Copied" } else { "Copy" }.into(),
                if copied { Symbol::Check } else { Symbol::Copy },
            ),
            (
                NoteAction::Open,
                "open-note-file",
                self.active_editor()
                    .map_or_else(String::new, |e| format!("Open in {}", e.name)),
                Symbol::Open,
            ),
            (
                NoteAction::Resolve,
                "resolve",
                if resolved { "Reopen" } else { "Resolve" }.into(),
                if resolved {
                    Symbol::Reopen
                } else {
                    Symbol::Resolve
                },
            ),
            (
                NoteAction::Delete,
                "delete",
                "Delete".into(),
                Symbol::Delete,
            ),
        ];
        row()
            .id((
                if inline {
                    "inline-actions"
                } else {
                    "panel-actions"
                },
                i,
            ))
            .when(interactive, |r| {
                r.debug_selector(move || {
                    format!(
                        "{}-note-actions-{i}",
                        if inline { "inline" } else { "panel" }
                    )
                })
            })
            .gap_1()
            .flex_wrap()
            .children(
                actions
                    .into_iter()
                    .filter_map(|(action, id, title, glyph)| {
                        if matches!(action, NoteAction::Open)
                            && (inline
                                || self.editors.is_empty()
                                || card.note.file_is_deleted(&self.review, card.anchor(self)))
                        {
                            return None;
                        }
                        let selected = resolved && matches!(action, NoteAction::Resolve);
                        let disabled = !target.current(self) || !action.enabled(self, i);
                        Some(if interactive && !disabled {
                            let button = icon_button(
                                (id, i),
                                title,
                                glyph,
                                selected,
                                p,
                                cx,
                                move |v, w, cx| {
                                    if target.live(v, i, resolved) && action.enabled(v, i) {
                                        action.activate(v, i, inline, w, cx)
                                    }
                                },
                            );
                            if inline {
                                self.list_button(button)
                            } else {
                                self.scroll_button(button, &self.notes_scroll)
                                    .into_any_element()
                            }
                        } else if interactive {
                            row()
                                .size(dp(ICON_BUTTON_SIZE))
                                .justify_center()
                                .map(disabled_style::block_parent)
                                .child(disabled_style::icon(glyph, p))
                                .into_any_element()
                        } else {
                            // Keep the original appearance during a transfer or exit.
                            row()
                                .size(dp(ICON_BUTTON_SIZE))
                                .justify_center()
                                .rounded_full()
                                .when(selected, |s| s.bg(rgb(p.tint)))
                                .child(glyph.icon(p.control_text(selected)))
                                .into_any_element()
                        })
                    }),
            )
    }

    pub(super) fn panel_editor_layout(&self, cx: &Context<Self>) -> (Div, Pixels) {
        let zoom = self.state.zoom;
        let height = self.notes_scroll.bounds().size.height;
        let available = height - zoom.px(NOTE_ACTION_GAP + BUTTON_HEIGHT);
        // At high zoom, even one line may not fit above the action row.
        let line = selection_scroll::minimum_note_height(zoom);
        if available < line {
            (self.panel_edit_reveal(row(), cx), height)
        } else {
            (self.panel_edit_reveal(column(), cx), available)
        }
    }

    fn panel_edit_reveal(&self, editor: Div, cx: &Context<Self>) -> Div {
        let revision = self.note_revision;
        if self.reveal_panel_edit != Some(revision) {
            return editor;
        }
        editor.on_children_prepainted(cx.processor(move |v, fields: Vec<Bounds<Pixels>>, w, cx| {
            if v.reveal_panel_edit != Some(revision) || v.note_revision != revision {
                return;
            }
            let (Some(input), Some(actions)) = (fields.first(), fields.last()) else {
                return;
            };
            // Scrolling can replace virtual spacers with measured cards. Finish the
            // initial reveal once that layout settles, then leave scrolling to the user.
            if selection_scroll::scroll_to_reveal(&v.notes_scroll, input.union(actions)) {
                w.defer(cx, |w, _| w.refresh());
            } else {
                v.reveal_panel_edit = None;
            }
        }))
    }

    pub(super) fn notes(&self, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.colors;
        let target = NoteTarget::new(self, false);
        let mut notes = self.panel_notes().peekable();
        let virtualize = notes.clone().nth(32).is_some();
        let scroll = self.notes_scroll.offset().y;
        let height = self
            .notes_scroll
            .bounds()
            .size
            .height
            .max(self.state.zoom.px(540.));
        let viewport = (-scroll - height)..(-scroll + height * 2.);
        let body = column()
            .when(virtualize, |body| {
                body.on_children_prepainted(cx.processor(
                    move |v, _: Vec<Bounds<Pixels>>, _, cx| {
                        if v.notes_scroll.offset().y != scroll {
                            cx.notify();
                        }
                    },
                ))
            })
            .id(("notes-page", self.note_revision))
            .track_scroll(&self.notes_scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .debug_selector(|| "Notes viewport".into());
        if notes.peek().is_none() {
            return body.child(
                column()
                    .flex_1()
                    .px_4()
                    .pb_4()
                    .child(review_state_message(ReviewState::NoNotes, p)),
            );
        }

        const COPY_GROUP: &str = "copy-open-notes";
        let can_copy = target.current(self) && notes.clone().any(|card| card.interactive(false));
        let copied = can_copy && self.copied.contains_key(&None);
        let copy = row()
            .id("copy-all")
            .group(COPY_GROUP)
            .debug_selector(move || {
                if copied {
                    "Copied".into()
                } else {
                    "Copy open notes".into()
                }
            })
            .w_full()
            .h(dp(40.))
            .flex_shrink_0()
            .gap_2()
            .justify_center()
            .rounded_full()
            .border(p.border_width)
            .border_color(transparent_black())
            .when(!can_copy, |r| {
                r.map(disabled_style::filled(p))
                    .child(disabled_style::icon(Symbol::Copy, p))
                    .child(
                        div()
                            .typography(Typography::LabelMedium)
                            .child("Copy open notes"),
                    )
            })
            .when(can_copy, |r| {
                r.bg(rgb(p.tint))
                    .focusable()
                    .tab_stop(true)
                    .cursor_pointer()
                    .map(focus_border(p))
                    .hover(hover_style::tint_background(p))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        if target.current(v) {
                            v.copy_notes(None, cx);
                        }
                    }))
                    .child(
                        if copied { Symbol::Check } else { Symbol::Copy }
                            .icon(p.accent)
                            .group_hover(COPY_GROUP, hover_style::tint_ink(p)),
                    )
                    .child(
                        label(if copied { "Copied" } else { "Copy open notes" }, p.accent)
                            .typography(Typography::LabelMedium)
                            .group_hover(COPY_GROUP, hover_style::tint_ink(p)),
                    )
            });
        let resolved_count = notes.clone().filter(|card| card.interactive(true)).count();
        let frame = cx.background_executor().now();
        let section_progress = notes
            .clone()
            .map(|card| card.fraction(self, true, frame))
            .fold(0., f32::max);
        // Coalesce offscreen runs into spacers using measured heights when available.
        let mut top = self.state.zoom.px(40.);
        let mut cards = |resolved| {
            if resolved {
                top += self.state.zoom.px(48. * section_progress);
            }
            let mut items = Vec::new();
            let mut spacer = px(0.);
            for card in notes.clone() {
                let shown = card.fraction(self, resolved, frame);
                if shown <= 0. && !card.interactive(resolved) {
                    continue;
                }
                let size = card.height(self, resolved) * shown;
                let visible = top + size >= viewport.start && top <= viewport.end;
                top += size;
                let keep_mounted = card.exit.is_none()
                    && (self.note_transfers.contains_key(&card.index)
                        || self
                            .draft
                            .as_ref()
                            .is_some_and(|(index, _)| *index == Some(card.index)));
                if virtualize && !visible && !keep_mounted {
                    spacer += size;
                    continue;
                }
                if spacer > px(0.) {
                    items.push(div().flex_shrink_0().h(spacer).into_any_element());
                    spacer = px(0.);
                }
                let clip = (shown < 1.).then_some(size);
                items.push(self.note_slot(card, resolved, clip, cx).into_any_element());
            }
            if spacer > px(0.) {
                items.push(div().flex_shrink_0().h(spacer).into_any_element());
            }
            items
        };
        // Each open card stays a direct scroll item, including virtual spacers.
        let inset = |item: AnyElement| column().flex_shrink_0().px_4().child(item);
        let has_resolved = resolved_count > 0 || section_progress > 0.;
        let open = cards(false);
        let count = open.len();
        let body = body
            .child(inset(if can_copy {
                self.scroll_button(copy, &self.notes_scroll)
                    .into_any_element()
            } else {
                copy.into_any_element()
            }))
            .children(open.into_iter().enumerate().map(|(index, item)| {
                inset(item).when(!has_resolved && index + 1 == count, |s| s.pb_4())
            }));
        if !has_resolved {
            return body;
        }
        let expanded = self.resolved_slide.is_open();
        let progress = self.resolved_slide.value();
        let enabled = target.current(self);
        let toggle = if enabled {
            control("resolved-notes", false, p).on_click(cx.listener(move |v, _, _, cx| {
                if target.current(v) {
                    v.resolved_slide.set(!expanded);
                    cx.notify();
                }
            }))
        } else {
            button_frame("resolved-notes", p).text_color(p.disabled_text())
        };
        let detail = if enabled {
            Hsla::from(rgb(p.dim))
        } else {
            p.disabled_text()
        };
        let toggle = toggle
            .debug_selector(|| "Resolved notes".into())
            .justify_start()
            .gap_2()
            .px_3()
            .h(dp(36.))
            .w_full()
            .child(
                Symbol::Disclosure
                    .icon(p.dim)
                    .text_color(detail)
                    .with_transformation(Transformation::rotate(percentage(progress * 0.25))),
            )
            .child(
                div()
                    .typography(Typography::LabelLarge)
                    .child("Resolved notes"),
            )
            .child(div().flex_1())
            .child(label(resolved_count.to_string(), p.dim).text_color(detail));
        let disclosure = div()
            .relative()
            .w_full()
            .flex_shrink_0()
            .overflow_hidden()
            .h(dp(48. * section_progress))
            .child(div().absolute().bottom_0().w_full().child(if enabled {
                self.scroll_button(toggle, &self.notes_scroll)
                    .into_any_element()
            } else {
                toggle.into_any_element()
            }));
        let section = inset(disclosure.into_any_element())
            .pb_4()
            .when(progress > 0., |body| {
                let content = column()
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .children(cards(true));
                body.child(
                    column()
                        .relative()
                        .w_full()
                        .min_w_0()
                        .flex_shrink_0()
                        .overflow_hidden()
                        .opacity(progress)
                        .when(progress < 1., |s| s.h(self.resolved_height * progress))
                        .child(
                            column()
                                .w_full()
                                .min_w_0()
                                .when(progress < 1., |s| s.absolute().top_0().left_0())
                                .on_children_prepainted(cx.processor(
                                    |v, bounds: Vec<Bounds<Pixels>>, _, cx| {
                                        if let Some(height) = bounds.first().map(|b| b.size.height)
                                            && height != v.resolved_height
                                        {
                                            v.resolved_height = height;
                                            cx.notify();
                                        }
                                    },
                                ))
                                .child(content),
                        ),
                )
            });
        body.child(section)
    }

    fn spaced_note(&self, card: PanelNote<'_>, resolved: bool, cx: &Context<Self>) -> Div {
        column()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .pt_3()
            .child(self.note_card(card, resolved, cx))
    }

    fn measure_note(
        &mut self,
        key: (usize, bool),
        measured: Size<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (i, resolved) = key;
        if self.note_transfers.contains_key(&i)
            || self.note_sizes.insert(key, measured) == Some(measured)
        {
            return;
        }
        let other = self
            .spaced_note(self.live_note(i), !resolved, cx)
            .into_any_element()
            .layout_as_root(
                size(
                    AvailableSpace::Definite(measured.width),
                    AvailableSpace::MinContent,
                ),
                w,
                cx,
            );
        self.note_sizes.insert((i, !resolved), other);
        if self.state.notes.len() > 32 {
            cx.notify();
        }
    }

    fn note_slot(
        &self,
        card: PanelNote<'_>,
        resolved: bool,
        clip: Option<Pixels>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let i = card.index;
        let key = (i, resolved);
        let revision = self.note_revision;
        let exiting = card.exit.is_some();
        let slot = match (exiting, resolved) {
            (false, false) => "open-slot",
            (false, true) => "resolved-slot",
            (true, false) => "exiting-open-slot",
            (true, true) => "exiting-resolved-slot",
        };
        // Size both clips from the natural cards, including the gap above each one.
        column()
            .id((slot, i))
            .debug_selector(move || format!("{slot}-{i}"))
            .relative()
            .w_full()
            .flex_shrink_0()
            .overflow_hidden()
            .when_some(clip, |s, height| s.h(height))
            .child(
                column()
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .when(clip.is_some(), |s| s.absolute().left_0().top_0())
                    .when(!exiting, |s| {
                        s.on_children_prepainted(cx.processor(
                            move |v, bounds: Vec<Bounds<Pixels>>, w, cx| {
                                if v.note_revision == revision
                                    && let Some(slot) = bounds.first()
                                {
                                    v.measure_note(key, slot.size, w, cx);
                                }
                            },
                        ))
                    })
                    .child(self.spaced_note(card, resolved, cx)),
            )
    }

    fn note_card(&self, item: PanelNote<'_>, resolved: bool, cx: &Context<Self>) -> AnyElement {
        let i = item.index;
        let n = item.note;
        let loc = item.anchor(self);
        let location = n.location(&self.review, loc);
        let (path, a, b) = (location.path, location.first, location.last);
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("File");
        let target_label = if n.whole_file {
            "Whole file".to_owned()
        } else if a == b {
            format!("Line {a} · {}", n.side.label())
        } else {
            format!("Lines {a}–{b} · {}", n.side.label())
        };
        let target = NoteTarget::new(self, false);
        let interactive = item.interactive(resolved);
        let editing = interactive
            && self.inline_draft.is_none()
            && self
                .draft
                .as_ref()
                .is_some_and(|(index, _)| *index == Some(i));
        let linked = interactive && loc.is_some() && !editing;
        let disabled = linked && !target.can_navigate(self);
        let navigable = linked && !disabled;
        let p = if navigable {
            self.colors.for_row(false)
        } else {
            self.colors
        };
        let badge = loc.and_then(|anchor| {
            file_badge(
                self.review.files[anchor.file()].status,
                p,
                FileBadgeStyle::Compact,
            )
        });
        let card = column()
            .id(("review-note", i))
            .when(interactive, |card| {
                card.debug_selector(move || format!("review-note-{i}"))
            })
            .w_full()
            .flex_shrink_0()
            .border(p.border_width)
            .border_color(transparent_black())
            .when(navigable, |card| {
                card.focusable()
                    .tab_stop(true)
                    .cursor_pointer()
                    .map(focus_border(p))
                    .hover(hover_style::row(false, p))
                    .on_click(cx.listener(move |v, _, w, cx| {
                        cx.stop_propagation();
                        if target.live(v, i, resolved) && target.can_navigate(v) {
                            v.go_to_note(i, w, cx);
                        }
                    }))
            })
            .p_3()
            .gap_2()
            .bg(rgb(p.panel))
            .rounded(dp(16.))
            .child(
                row()
                    .w_full()
                    .gap_2()
                    .child(crate::file_icons::image(
                        crate::file_icons::filename_icon(name, p.dark),
                        16.,
                    ))
                    .child(
                        label(name.to_owned(), if disabled { p.dim } else { p.text })
                            .id(("note-title", i))
                            .debug_selector(|| name.to_owned())
                            .min_w_0()
                            .truncate()
                            .typography(Typography::LabelMedium),
                    )
                    .when_some(badge, |r, badge| {
                        r.child(
                            badge
                                .icon
                                .id(("note-status", i))
                                .debug_selector(|| format!("note-status-{i}")),
                        )
                    }),
            )
            .child(
                label(path.display().to_string(), p.dim)
                    .min_w_0()
                    .whitespace_normal(),
            )
            .child(label(
                format!(
                    "{target_label}{}{}",
                    if resolved { " · Resolved" } else { "" },
                    if loc.is_none() { " · Outdated" } else { "" }
                ),
                p.dim,
            ))
            .when(editing, |card| card.child(self.note_editor(None, cx)))
            .when(!editing, |card| {
                card.child(
                    div()
                        .typography(Typography::BodyMedium)
                        .child(n.attributed_comment()),
                )
                .child(self.note_actions(item, Some(resolved), cx))
            });
        if navigable {
            self.scroll_button(card, &self.notes_scroll)
                .into_any_element()
        } else {
            card.into_any_element()
        }
    }
}
