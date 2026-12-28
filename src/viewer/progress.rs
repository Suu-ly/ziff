use super::*;
use crate::operation::Operation;
use std::sync::Weak;

pub(super) struct LoadProgress {
    token: Weak<()>,
    message: &'static str,
    toast: Option<usize>,
    _updates: Task<()>,
    _delay: Option<Task<()>>,
}

impl Viewer {
    pub(super) fn track_progress(
        &mut self,
        op: &mut Operation,
        token: Weak<()>,
        cx: &mut Context<Self>,
    ) {
        self.clear_progress();
        let messages = op.track();
        let updates = cx.spawn(async move |view, cx| {
            while let Ok(message) = messages.recv().await {
                let _ = view.update(cx, |v, cx| {
                    if let Some(progress) = &mut v.progress {
                        progress.message = message;
                        if let Some(id) = progress.toast {
                            v.toasts.update_progress(id, message);
                        }
                        cx.notify();
                    }
                });
            }
        });
        let inline = self.review_busy();
        let delay = (!inline).then(|| {
            let timer = cx.background_executor().timer(Duration::from_millis(150));
            cx.spawn(async move |view, cx| {
                timer.await;
                let _ = view.update(cx, |v, cx| {
                    if let Some(progress) = &mut v.progress {
                        progress.toast = Some(
                            v.toasts
                                .insert(ToastKind::LoadProgress, progress.message.into()),
                        );
                        cx.notify();
                    }
                });
            })
        });
        self.progress = Some(LoadProgress {
            token,
            message: if inline {
                "Checking your account…"
            } else {
                "Preparing the diff…"
            },
            toast: None,
            _updates: updates,
            _delay: delay,
        });
    }

    pub(crate) fn load_progress(&self) -> Option<(&'static str, Weak<()>)> {
        self.progress.as_ref().map(|p| (p.message, p.token.clone()))
    }

    pub(super) fn clear_progress(&mut self) {
        if let Some(id) = self.progress.take().and_then(|p| p.toast) {
            self.toasts.remove_progress(id);
        }
    }

    pub(crate) fn cancel_load(&mut self, token: &Weak<()>, w: &mut Window, cx: &mut Context<Self>) {
        if !self
            .progress
            .as_ref()
            .is_some_and(|p| p.token.ptr_eq(token))
        {
            return;
        }
        self.clear_progress();
        if self.review_load.take().is_some() {
            if self
                .picker
                .as_ref()
                .is_some_and(|p| p.kind == PickerKind::External)
            {
                self.ui.quick.update(cx, |input, cx| input.focus(w, cx));
            }
        } else if self.comparison_owner.take().is_some() {
            self.generation += 1;
            self.pending = None;
            if self.incoming.take().is_some() {
                self.refresh_file_picker(cx);
            }
            self.schedule_highlights(cx);
        }
        cx.notify();
    }
}
