//! The shared installation decides whether to announce a missing tool. Only
//! the window requesting it should display a notice or own a dismissal timer.
use super::*;
use crate::lsp::{LanguageAdapter, Tools, install::Status};
use std::collections::VecDeque;

const DISPLAY_TIME: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Hidden,
    Showing,
    Exiting,
}

#[derive(Clone, Copy)]
pub(crate) struct ServerToast {
    pub adapter: LanguageAdapter,
    pub progress: f32,
    pub exiting: bool,
}

pub(crate) struct WarningToast {
    pub id: usize,
    pub message: SharedString,
    pub progress: f32,
    pub exiting: bool,
}

struct ToastClock {
    remaining: Duration,
    timer: Option<(Instant, Task<()>)>,
    hovered: bool,
    phase: Phase,
    slide: Slide,
}

impl Default for ToastClock {
    fn default() -> Self {
        Self {
            remaining: DISPLAY_TIME,
            timer: None,
            hovered: false,
            phase: Phase::Hidden,
            slide: Slide::toast(),
        }
    }
}

impl ToastClock {
    fn refresh(&mut self, now: Instant) {
        // Dropping the task cancels its deadline. A hovered toast starts the
        // new countdown only after the pointer leaves.
        self.timer = None;
        self.remaining = DISPLAY_TIME;
        if self.phase == Phase::Exiting {
            self.phase = Phase::Showing;
            self.slide.set_at(true, now);
        }
    }

    fn dismiss(&mut self, now: Instant) {
        self.timer = None;
        self.hovered = false;
        self.phase = Phase::Exiting;
        self.slide.set_at(false, now);
    }

    fn finished(&self, now: Instant, animate: bool) -> bool {
        self.phase == Phase::Exiting && (!animate || !self.slide.moving_at(now))
    }

    fn tick(
        &mut self,
        blocked: bool,
        animate: bool,
        cx: &mut Context<Viewer>,
        expire: impl FnOnce(&mut Viewer, &mut Context<Viewer>) + 'static,
    ) -> Option<f32> {
        let now = cx.background_executor().now();
        if self.phase == Phase::Exiting {
            return Some(self.slide.value_at(now) as f32);
        }
        if blocked || self.hovered {
            if let Some((start, _)) = self.timer.take() {
                self.remaining = self.remaining.saturating_sub(now.duration_since(start));
            }
            if blocked {
                self.phase = Phase::Hidden;
                self.hovered = false;
                return None;
            }
        } else if self.timer.is_none() {
            let delay = cx.background_executor().timer(self.remaining);
            let task = cx.spawn(async move |view, cx| {
                delay.await;
                let _ = view.update(cx, |v, cx| {
                    expire(v, cx);
                    cx.notify();
                });
            });
            self.timer = Some((now, task));
        }
        self.phase = Phase::Showing;
        self.slide.set_at(true, now);
        if !animate {
            self.slide.finish();
        }
        Some(self.slide.value_at(now) as f32)
    }
}

#[derive(Default)]
pub(crate) struct ServerNotices {
    checking: HashSet<LanguageAdapter>,
    queue: VecDeque<LanguageAdapter>,
    clock: ToastClock,
    pub(crate) reveal: Option<LanguageAdapter>,
}

impl ServerNotices {
    #[cfg(test)]
    pub(crate) fn current(&self) -> Option<LanguageAdapter> {
        self.queue.front().copied()
    }

    pub(crate) fn dismiss(&mut self, adapter: LanguageAdapter, cx: &Context<Viewer>) {
        if self.queue.front() != Some(&adapter) {
            self.queue.retain(|a| *a != adapter);
            return;
        }
        match self.clock.phase {
            Phase::Hidden => self.advance(),
            Phase::Showing => self.clock.dismiss(cx.background_executor().now()),
            Phase::Exiting => {}
        }
    }

    fn announce(&mut self, adapter: LanguageAdapter, now: Instant) {
        if self.queue.front() == Some(&adapter) {
            self.clock.refresh(now);
        } else if !self.queue.contains(&adapter) {
            self.queue.push_back(adapter);
        }
    }

    fn advance(&mut self) {
        self.queue.pop_front();
        self.clock = ToastClock::default();
    }

    pub(crate) fn hover(&mut self, adapter: LanguageAdapter, over: bool) {
        if self.clock.phase == Phase::Showing && self.queue.front() == Some(&adapter) {
            self.clock.hovered = over;
        }
    }

    pub(crate) fn visible(
        &mut self,
        blocked: bool,
        animate: bool,
        cx: &mut Context<Viewer>,
    ) -> Option<ServerToast> {
        if self.clock.finished(cx.background_executor().now(), animate) {
            self.advance();
        }
        let adapter = *self.queue.front()?;
        let progress = self.clock.tick(blocked, animate, cx, move |v, cx| {
            v.server_notices.dismiss(adapter, cx)
        })?;
        Some(ServerToast {
            adapter,
            progress,
            exiting: self.clock.phase == Phase::Exiting,
        })
    }
}

#[derive(Default)]
pub(crate) struct Warnings {
    next: usize,
    messages: std::collections::BTreeMap<usize, (SharedString, ToastClock)>,
}

impl Warnings {
    // The exact text identifies a warning. Its numeric handle only
    // determines stack order and stays fixed through refresh and reversal.
    fn show(&mut self, message: SharedString, now: Instant) {
        if let Some((_, clock)) = self
            .messages
            .values_mut()
            .find(|(text, _)| text == &message)
        {
            clock.refresh(now);
        } else {
            self.next += 1;
            self.messages
                .insert(self.next, (message, ToastClock::default()));
        }
    }

    #[cfg(test)]
    pub(crate) fn ids(&self) -> Vec<usize> {
        self.messages.keys().copied().collect()
    }

    pub(crate) fn hover(&mut self, id: usize, over: bool) {
        if let Some((_, clock)) = self.messages.get_mut(&id) {
            clock.hovered = over;
        }
    }

    pub(crate) fn frames(&mut self, animate: bool, cx: &mut Context<Viewer>) -> Vec<WarningToast> {
        let now = cx.background_executor().now();
        self.messages.retain(|_, (_, c)| !c.finished(now, animate));
        self.messages
            .iter_mut()
            .map(|(&id, (message, clock))| {
                let progress = clock
                    .tick(false, animate, cx, move |v, cx| {
                        if let Some((_, clock)) = v.warnings.messages.get_mut(&id) {
                            clock.dismiss(cx.background_executor().now());
                        }
                    })
                    .unwrap();
                WarningToast {
                    id,
                    message: message.clone(),
                    progress,
                    exiting: clock.phase == Phase::Exiting,
                }
            })
            .collect()
    }
}

impl Viewer {
    pub(crate) fn warn(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.warnings
            .show(message.into(), cx.background_executor().now());
        cx.notify();
    }
}

impl Viewer {
    pub(crate) fn server_ready(
        &mut self,
        adapter: LanguageAdapter,
        cx: &mut Context<Self>,
    ) -> Option<async_channel::Receiver<Tools>> {
        let server = &self.language_servers[&adapter];
        if matches!(
            server.read(cx).status,
            Status::Available | Status::Installing(_)
        ) {
            self.server_notices.checking.insert(adapter);
        }
        server.update(cx, |s, cx| s.ready(cx))
    }

    pub(super) fn update_server_notice(
        &mut self,
        adapter: LanguageAdapter,
        cx: &mut Context<Self>,
    ) {
        let server = &self.language_servers[&adapter];
        if !matches!(server.read(cx).status, Status::Missing) {
            self.server_notices.dismiss(adapter, cx);
        }
        if matches!(server.read(cx).status, Status::Installing(_)) {
            return;
        }
        if self.server_notices.checking.remove(&adapter)
            && server.update(cx, |s, _| s.claim_missing_notice())
        {
            self.server_notices
                .announce(adapter, cx.background_executor().now());
        }
    }

    pub(crate) fn reveal_server(
        &mut self,
        adapter: LanguageAdapter,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.server_notices.dismiss(adapter, cx);
        self.open_panel(Page::Settings, w, cx);
        self.server_notices.reveal = Some(adapter);
    }
}
