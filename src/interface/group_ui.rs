use super::picker_text::PickerText;
use super::*;

struct CloseCopy {
    title: String,
    message: String,
    confirm: &'static str,
}

impl CloseCopy {
    fn for_request(request: &CloseTabs) -> Self {
        Self::for_action(request.menu.mode, request.action, request.count())
    }

    fn for_action(mode: WorkspaceMode, action: CloseAction, count: usize) -> Self {
        match (mode, action, count) {
            (WorkspaceMode::Diff, CloseAction::Others, 1) => Self {
                title: "Close the other group?".into(),
                message: "All files in the other group will return to Unassigned.".into(),
                confirm: action.label(),
            },
            (WorkspaceMode::Diff, CloseAction::Others, _) => Self {
                title: format!("Close the other {count} groups?"),
                message: "All files in the other groups will return to Unassigned.".into(),
                confirm: action.label(),
            },
            (WorkspaceMode::Diff, _, 1) => Self {
                title: "Close group?".into(),
                message: "All files in this group will return to Unassigned.".into(),
                confirm: CloseAction::One.label(),
            },
            (WorkspaceMode::Diff, _, _) => Self {
                title: format!("Close all {count} groups?"),
                message: "All files in these groups will return to Unassigned.".into(),
                confirm: action.label(),
            },
            (WorkspaceMode::File, _, _) => Self {
                title: if action == CloseAction::Others {
                    "Close other tabs?"
                } else {
                    "Close all tabs?"
                }
                .into(),
                message: format!("You are about to close {count} tabs. Are you sure?"),
                confirm: action.label(),
            },
        }
    }
}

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
            .typography_px(Typography::BodySmall.resolve(zoom))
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

    fn close_tabs_panel(
        &self,
        request: &CloseTabs,
        width: Pixels,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let copy = CloseCopy::for_request(request);
        let p = self.colors.for_dialog();
        popup_surface("close-group", p, self.state.zoom)
            .debug_selector(|| "Confirm close group".into())
            .w(width)
            .rounded(dp(28.))
            .p(dp(24.))
            .child(
                label(copy.title, p.text)
                    .debug_selector(|| "Close group title".into())
                    .mb(dp(16.))
                    .typography(Typography::TitleMedium),
            )
            .child(
                label(copy.message, p.dim)
                    .whitespace_normal()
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
                            copy.confirm,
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
        let entrance = self
            .entrance("group-dialog-entry", w, cx)
            .with_scrim(theme::dialog_backdrop());
        let dismiss = self.group_action(Self::dismiss_group_dialog);
        let (panel, placement) = match dialog {
            GroupDialog::Create { error, .. } => (
                self.group_name_panel(error.as_deref(), w, cx, entrance.scale),
                Placement::TopCenter,
            ),
            GroupDialog::Close { request, .. } => {
                let zoom = self.state.zoom;
                let width = zoom.px(380.).min(w.viewport_size().width - zoom.px(16.));
                (
                    self.close_tabs_panel(request, width * entrance.scale, cx),
                    Placement::Center,
                )
            }
        };
        popup_backdrop("group-backdrop")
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

#[cfg(test)]
mod tests {
    use super::{CloseAction, CloseCopy, WorkspaceMode};

    #[test]
    fn tab_menu_confirmation_wording_follows_the_affected_count() {
        use CloseAction::{All, One, Others};
        use WorkspaceMode::{Diff, File};

        let cases = [
            (
                Diff,
                One,
                1,
                "Close group?",
                "All files in this group will return to Unassigned.",
                "Close",
            ),
            (
                Diff,
                All,
                1,
                "Close group?",
                "All files in this group will return to Unassigned.",
                "Close",
            ),
            (
                Diff,
                Others,
                1,
                "Close the other group?",
                "All files in the other group will return to Unassigned.",
                "Close Others",
            ),
            (
                Diff,
                Others,
                3,
                "Close the other 3 groups?",
                "All files in the other groups will return to Unassigned.",
                "Close Others",
            ),
            (
                Diff,
                All,
                4,
                "Close all 4 groups?",
                "All files in these groups will return to Unassigned.",
                "Close All",
            ),
            (
                File,
                Others,
                3,
                "Close other tabs?",
                "You are about to close 3 tabs. Are you sure?",
                "Close Others",
            ),
            (
                File,
                All,
                4,
                "Close all tabs?",
                "You are about to close 4 tabs. Are you sure?",
                "Close All",
            ),
        ];
        for (mode, action, count, title, message, confirm) in cases {
            let copy = CloseCopy::for_action(mode, action, count);
            assert_eq!(
                (copy.title.as_str(), copy.message.as_str(), copy.confirm),
                (title, message, confirm)
            );
        }
    }
}
