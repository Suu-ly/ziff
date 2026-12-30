use super::picker_text::PickerText;
use super::*;

impl Viewer {
    // GPUI can deliver a release to the previous frame after another dialog opens.
    fn group_action(
        &self,
        action: fn(&mut Viewer, &mut Window, &mut Context<Viewer>),
    ) -> impl Fn(&mut Viewer, &mut Window, &mut Context<Viewer>) + use<> {
        let dialog = self.group_dialog.clone().expect("open group dialog");
        let version = self.groups.version;
        move |v, w, cx| {
            if v.groups.version == version
                && v.group_dialog
                    .as_ref()
                    .is_some_and(|current| std::rc::Rc::ptr_eq(current, &dialog))
            {
                action(v, w, cx);
            }
        }
    }

    fn group_name_panel(
        &self,
        error: Option<&str>,
        w: &mut Window,
        cx: &Context<Self>,
        scale: f32,
    ) -> Stateful<Div> {
        let p = self.colors.for_dialog();
        let zoom = self.state.zoom;
        let width = zoom.px(600.).min(w.viewport_size().width - zoom.px(16.));
        let text = PickerText::new(self, scale, w);
        let message = error.map(|message| {
            let (body, height) = text.message(message, Some(Severity::Error), width, p, w);
            body.debug_selector(|| "Group name error".into())
                .h(height * scale)
                .flex_shrink_0()
        });
        let field = &self.ui.quick;
        let name = field.read(cx).value();
        let placeholder = name
            .is_empty()
            .then(|| text.placeholder("Group name", p.dim, width - zoom.px(40.), w));
        let input = borderless_input(field, cx)
            .w_full()
            .min_h(dp(48.))
            .max_h(dp(48.))
            .pr(dp(56.))
            .text_size(zoom.px(INPUT_TEXT_SIZE))
            .line_height(zoom.px(18.))
            .bg(rgb(p.surface(Surface::Dialog)))
            .rounded_t(dp(24.))
            .rounded_b(dp(if error.is_some() { 0. } else { 24. }));
        let submit = if name.trim().is_empty() {
            button_frame("group-submit", p).child(disabled_style::icon(Symbol::Check, p))
        } else {
            let submit = self.group_action(Self::confirm_group);
            control("group-submit", false, p)
                .child(Symbol::Check.icon_at(p.text, 16))
                .on_click(cx.listener(move |v, _, w, cx| submit(v, w, cx)))
        };
        let entry = div()
            .relative()
            .w_full()
            .flex_shrink_0()
            .h(dp(48.))
            .child(input)
            .children(placeholder)
            .child(
                submit
                    .absolute()
                    .right(dp(4.))
                    .top(dp(4.))
                    .size(dp(40.))
                    .debug_selector(|| "Create group".into())
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default()),
            );
        popup_surface("new-group", p, zoom)
            .debug_selector(|| "New group".into())
            .rounded(dp(24.))
            .w(width * scale)
            .child(entry)
            .children(message)
    }

    fn close_group_panel(&self, width: Pixels, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.colors.for_dialog();
        popup_surface("close-group", p, self.state.zoom)
            .debug_selector(|| "Confirm close group".into())
            .w(width)
            .rounded(dp(28.))
            .p(dp(24.))
            .child(
                label("Close group?", p.text)
                    .debug_selector(|| "Close group title".into())
                    .mb(dp(16.))
                    .text_size(dp(15.))
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                label("All files in this group will return to Unassigned.", p.dim)
                    .debug_selector(|| "Close group body".into())
                    .mb(dp(24.)),
            )
            .child(
                row()
                    .debug_selector(|| "Close group actions".into())
                    .justify_end()
                    .gap_2()
                    .child(
                        button(
                            "cancel-group-close",
                            "Cancel",
                            false,
                            p,
                            cx,
                            self.group_action(Self::dismiss_group_dialog),
                        )
                        .track_focus(&self.group_cancel_focus),
                    )
                    .child(
                        button(
                            "confirm-group-close",
                            "Close",
                            true,
                            p,
                            cx,
                            self.group_action(Self::confirm_group),
                        )
                        .track_focus(&self.group_confirm_focus),
                    ),
            )
    }

    pub(super) fn group_overlay(
        &self,
        dialog: &GroupDialog,
        w: &mut Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let entrance = self.entrance("group-dialog-entry", w, cx);
        let dismiss = self.group_action(Self::dismiss_group_dialog);
        let (panel, placement) = match dialog {
            GroupDialog::Create { error, .. } => (
                self.group_name_panel(error.as_deref(), w, cx, entrance.scale),
                Placement::TopCenter,
            ),
            GroupDialog::Close { .. } => {
                let zoom = self.state.zoom;
                let width = zoom.px(380.).min(w.viewport_size().width - zoom.px(16.));
                (
                    self.close_group_panel(width * entrance.scale, cx),
                    Placement::Center,
                )
            }
        };
        popup_backdrop("group-backdrop")
            .bg(theme::dialog_backdrop().opacity(entrance.opacity))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v, _, w, cx| {
                    cx.stop_propagation();
                    dismiss(v, w, cx);
                }),
            )
            .child(entrance.panel(panel, placement))
    }
}
