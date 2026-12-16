use super::*;

#[derive(Clone, Copy)]
enum NoteAction {
    Edit,
    Copy,
    Open,
    Resolve,
    Delete,
}

impl NoteAction {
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
    pub(crate) fn add_note_button(
        &self,
        at: Point<Pixels>,
        w: &mut Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let p = self.colors;
        let button = button_shape("annotate")
            .debug_selector(|| "Add note".into())
            .h(dp(34.))
            .px_3()
            .gap_2()
            .occlude()
            .on_scroll_wheel(cx.listener(Viewer::scroll_diff_overlay))
            .shadow_md()
            .bg(rgb(p.accent))
            .hover(move |s| s.bg(rgb(p.action_bg(false))))
            .active(move |s| s.bg(rgb(p.action_bg(true))))
            .focus(move |s| s.border_color(rgb(p.text)))
            .child(Symbol::AddNote.icon(p.on_accent))
            .child(label("Add note", p.on_accent).font_weight(FontWeight::SEMIBOLD))
            .on_click(cx.listener(|v, _, w, cx| {
                cx.stop_propagation();
                v.begin_note(w, cx)
            }));
        self.entrance("add-note-entry", w, cx)
            .panel(button, Placement::Selection(at))
    }

    pub(super) fn annotation_block(&self, fi: usize, side: Side, card: impl IntoElement) -> Div {
        let split = self.state.split && !self.review.files[fi].whole();
        row()
            .w_full()
            .min_w_0()
            .bg(rgb(self.colors.bg))
            .when(split && side == Side::Source, |r| {
                r.child(div().w(relative(0.5)).flex_shrink_0())
            })
            .child(
                div()
                    .w(relative(if split { 0.5 } else { 1. }))
                    .min_w_0()
                    .p_2()
                    .child(card),
            )
    }

    pub(super) fn inline_note(&self, i: usize, cx: &Context<Self>) -> impl IntoElement {
        let p = self.colors;
        column()
            .id(("inline-note-card", i))
            .debug_selector(|| format!("inline-note-card-{i}"))
            .bg(rgb(p.layer))
            .rounded(dp(12.))
            .p(dp(12.))
            .gap_1()
            .child(
                label(self.state.notes[i].attributed_comment(), p.text)
                    .id(("inline-note", i))
                    .debug_selector(|| format!("inline-note-{i}"))
                    .text_size(dp(13.))
                    .whitespace_normal(),
            )
            .child(self.note_actions(i, None, cx))
    }

    fn note_actions(&self, i: usize, section: Option<bool>, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.colors;
        let resolved = section.unwrap_or(self.state.notes[i].resolved);
        let interactive =
            resolved == self.state.notes[i].resolved && (section.is_some() || !self.files.enabled);
        let inline = section.is_none();
        let copied = self.copied.contains_key(&Some(i));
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
                format!("Open in {}", self.state.editor),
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
                        if inline && matches!(action, NoteAction::Open) {
                            return None;
                        }
                        let selected = resolved && matches!(action, NoteAction::Resolve);
                        Some(if interactive {
                            icon_button((id, i), title, glyph, selected, p, cx, move |v, w, cx| {
                                action.activate(v, i, inline, w, cx)
                            })
                            .into_any_element()
                        } else {
                            // A shrinking copy has no hit targets or tab stops.
                            row()
                                .size(dp(ICON_BUTTON_SIZE))
                                .justify_center()
                                .rounded_full()
                                .when(selected, |s| s.bg(rgb(p.tint)))
                                .child(glyph.icon(if selected { p.accent } else { p.text }))
                                .into_any_element()
                        })
                    }),
            )
    }

    pub(super) fn notes(&self, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.colors;
        let mut notes = self
            .state
            .notes
            .iter()
            .enumerate()
            .filter(|(_, note)| note.belongs(&self.review, self.session.as_ref()))
            .peekable();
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
            .id("notes-page")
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

        let can_copy = notes.clone().any(|(_, note)| !note.resolved);
        let copied = can_copy && self.copied.contains_key(&None);
        let (hover_surface, hover_ink) = p.copy_hover();
        let copy = row()
            .id("copy-all")
            .group("copy-open-notes")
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
            .border_1()
            .border_color(transparent_black())
            .bg(rgb(if can_copy { p.tint } else { p.panel }))
            .when(can_copy, |r| {
                r.focusable()
                    .tab_stop(true)
                    .cursor_pointer()
                    .focus(move |s| s.border_color(rgb(p.accent)))
                    .hover(move |s| s.bg(rgb(hover_surface)))
                    .on_click(cx.listener(|v, _, _, cx| v.copy_notes(None, cx)))
            })
            .child(
                if copied { Symbol::Check } else { Symbol::Copy }
                    .icon(if can_copy { p.accent } else { p.dim })
                    .when(can_copy, |icon| {
                        icon.group_hover("copy-open-notes", move |s| s.text_color(rgb(hover_ink)))
                    }),
            )
            .child(
                label(
                    if copied { "Copied" } else { "Copy open notes" },
                    if can_copy { p.accent } else { p.dim },
                )
                .when(can_copy, |label| {
                    label.group_hover("copy-open-notes", move |s| s.text_color(rgb(hover_ink)))
                }),
            );
        let resolved_count = notes.clone().filter(|(_, n)| n.resolved).count();
        let frame = std::time::Instant::now();
        let resolved_fraction = |i: usize, resolved| {
            self.note_transfers
                .get(&i)
                .map_or(if resolved { 1. } else { 0. }, |s| s.value_at(frame) as f32)
        };
        let section_progress = notes
            .clone()
            .map(|(i, n)| resolved_fraction(i, n.resolved))
            .fold(0., f32::max);
        // Preserve the panel scroll handle, disclosure animation and editing anchor.
        // Coalesce offscreen runs into spacers using measured heights when available.
        let mut top = self.state.zoom.px(40.);
        let mut cards = |resolved| {
            if resolved {
                top += self.state.zoom.px(48. * section_progress);
            }
            let mut items = Vec::new();
            let mut spacer = px(0.);
            for (i, n) in notes.clone() {
                let fraction = resolved_fraction(i, n.resolved);
                let shown = if resolved { fraction } else { 1. - fraction };
                if shown <= 0. && n.resolved != resolved {
                    continue;
                }
                let size = self
                    .note_sizes
                    .get(&(i, resolved))
                    .map_or(self.state.zoom.px(180.), |s| s.height)
                    * shown;
                let visible = top + size >= viewport.start && top <= viewport.end;
                top += size;
                let editing = self
                    .draft
                    .as_ref()
                    .is_some_and(|(index, _)| *index == Some(i));
                if virtualize && !visible && !editing && !self.note_transfers.contains_key(&i) {
                    spacer += size;
                    continue;
                }
                if spacer > px(0.) {
                    items.push(div().flex_shrink_0().h(spacer).into_any_element());
                    spacer = px(0.);
                }
                items.push(self.note_slot(i, resolved, shown, cx).into_any_element());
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
        let body =
            body.child(inset(copy.into_any_element()))
                .children(open.into_iter().enumerate().map(|(index, item)| {
                    inset(item).when(!has_resolved && index + 1 == count, |s| s.pb_4())
                }));
        if !has_resolved {
            return body;
        }
        let expanded = self.resolved_slide.is_open();
        let progress = self.resolved_slide.value();
        let toggle = control("resolved-notes", false, p)
            .debug_selector(|| "Resolved notes".into())
            .justify_start()
            .gap_2()
            .px_3()
            .h(dp(36.))
            .w_full()
            .child(
                Symbol::Disclosure
                    .icon(p.dim)
                    .with_transformation(Transformation::rotate(percentage(progress * 0.25))),
            )
            .child(heading("Resolved notes").text_size(dp(14.)))
            .child(div().flex_1())
            .child(label(resolved_count.to_string(), p.dim))
            .on_click(cx.listener(move |v, _, _, cx| {
                v.resolved_slide.set(!expanded);
                cx.notify();
            }));
        let disclosure = div()
            .relative()
            .w_full()
            .flex_shrink_0()
            .overflow_hidden()
            .h(dp(48. * section_progress))
            .child(div().absolute().bottom_0().w_full().child(toggle));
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

    fn spaced_note(&self, i: usize, resolved: bool, cx: &Context<Self>) -> Div {
        column()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .pt_3()
            .child(self.note_card(i, resolved, cx))
    }
    fn note_slot(
        &self,
        i: usize,
        resolved: bool,
        fraction: f32,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let key = (i, resolved);
        let height = self
            .note_sizes
            .get(&key)
            .map(|s| s.height)
            .unwrap_or_default();
        // Size both clips from the natural cards, including the gap above each one.
        column()
            .id((
                if resolved {
                    "resolved-note-slot"
                } else {
                    "open-note-slot"
                },
                i,
            ))
            .debug_selector(move || {
                format!("{}-slot-{i}", if resolved { "resolved" } else { "open" })
            })
            .relative()
            .w_full()
            .flex_shrink_0()
            .overflow_hidden()
            .when(fraction < 1., |s| s.h(height * fraction))
            .child(
                column()
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .when(fraction < 1., |s| s.absolute().left_0().top_0())
                    .on_children_prepainted(cx.processor(
                        move |v, bounds: Vec<Bounds<Pixels>>, w, cx| {
                            if let Some(slot) = bounds.first()
                                && !v.note_transfers.contains_key(&i)
                                && v.note_sizes.insert(key, slot.size) != Some(slot.size)
                            {
                                let other = v
                                    .spaced_note(i, !resolved, cx)
                                    .into_any_element()
                                    .layout_as_root(
                                        size(
                                            AvailableSpace::Definite(slot.size.width),
                                            AvailableSpace::MinContent,
                                        ),
                                        w,
                                        cx,
                                    );
                                v.note_sizes.insert((i, !resolved), other);
                                if v.state.notes.len() > 32 {
                                    cx.notify();
                                }
                            }
                        },
                    ))
                    .child(self.spaced_note(i, resolved, cx)),
            )
    }

    fn note_card(&self, i: usize, resolved: bool, cx: &Context<Self>) -> Stateful<Div> {
        let n = &self.state.notes[i];
        let p = self.colors;
        let loc = self.anchors[i];
        let location = n.location(&self.review, loc);
        let (path, a, b) = (location.path, location.first, location.last);
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("File");
        let badge = loc.and_then(|(file, _, _)| file_badge(self.review.files[file].status, p, 12));
        let lines = if a == b {
            format!("Line {a}")
        } else {
            format!("Lines {a}–{b}")
        };
        let interactive = n.resolved == resolved;
        let editing = interactive
            && self.inline_draft.is_none()
            && self
                .draft
                .as_ref()
                .is_some_and(|(index, _)| *index == Some(i));
        column()
            .id(("review-note", i))
            .when(interactive, |card| {
                card.debug_selector(move || format!("review-note-{i}"))
            })
            .w_full()
            .flex_shrink_0()
            .border_1()
            .border_color(transparent_black())
            .when(interactive && loc.is_some() && !editing, |card| {
                card.focusable()
                    .tab_stop(true)
                    .cursor_pointer()
                    .focus(move |s| s.border_color(rgb(p.accent)))
                    .hover(move |s| s.bg(rgb(p.tint)))
                    .on_click(cx.listener(move |v, _, w, cx| {
                        cx.stop_propagation();
                        v.go_to_note(i, w, cx);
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
                        label(name.to_owned(), p.text)
                            .id(("note-title", i))
                            .debug_selector(|| name.to_owned())
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .when_some(badge, |r, icon| {
                        r.child(
                            icon.id(("note-status", i))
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
                    "{lines} · {}{}{}",
                    n.side.label(),
                    if resolved { " · Resolved" } else { "" },
                    if loc.is_none() { " · Outdated" } else { "" }
                ),
                p.dim,
            ))
            .when(editing, |card| {
                card.anchor_scroll(Some(self.editing_card.clone()))
                    .child(self.note_editor(None, cx))
            })
            .when(!editing, |card| {
                card.child(n.attributed_comment())
                    .child(self.note_actions(i, Some(resolved), cx))
            })
    }
}
