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

pub(crate) struct ServerNotices {
    checking: HashSet<LanguageAdapter>,
    queue: VecDeque<LanguageAdapter>,
    remaining: Duration,
    timer: Option<(Instant, Task<()>)>,
    hovered: bool,
    phase: Phase,
    slide: Slide,
    pub(crate) reveal: Option<LanguageAdapter>,
}

impl ServerNotices {
    #[cfg(test)]
    pub(crate) fn current(&self) -> Option<LanguageAdapter> {
        self.queue.front().copied()
    }

    pub(super) fn new() -> Self {
        Self {
            checking: HashSet::new(),
            queue: VecDeque::new(),
            remaining: DISPLAY_TIME,
            timer: None,
            hovered: false,
            phase: Phase::Hidden,
            slide: Slide::toast(),
            reveal: None,
        }
    }

    pub(crate) fn dismiss(&mut self, adapter: LanguageAdapter, cx: &Context<Viewer>) {
        if self.queue.front() != Some(&adapter) {
            self.queue.retain(|a| *a != adapter);
            return;
        }
        match self.phase {
            Phase::Hidden => self.advance(),
            Phase::Showing => {
                self.timer = None;
                self.hovered = false;
                self.phase = Phase::Exiting;
                self.slide.set_at(false, cx.background_executor().now());
            }
            Phase::Exiting => {}
        }
    }

    fn advance(&mut self) {
        self.queue.pop_front();
        self.remaining = DISPLAY_TIME;
        self.phase = Phase::Hidden;
        self.slide = Slide::toast();
    }

    pub(crate) fn hover(&mut self, adapter: LanguageAdapter, over: bool) {
        if self.phase == Phase::Showing && self.queue.front() == Some(&adapter) {
            self.hovered = over;
        }
    }

    fn frame(&self, now: Instant) -> Option<ServerToast> {
        Some(ServerToast {
            adapter: *self.queue.front()?,
            progress: self.slide.value_at(now) as f32,
            exiting: self.phase == Phase::Exiting,
        })
    }

    pub(crate) fn visible(
        &mut self,
        blocked: bool,
        animate: bool,
        cx: &mut Context<Viewer>,
    ) -> Option<ServerToast> {
        let now = cx.background_executor().now();
        // Opening Settings blocks new notices, but the previous one still slides out.
        if self.phase == Phase::Exiting {
            if animate && self.slide.moving_at(now) {
                return self.frame(now);
            }
            self.advance();
        }
        let adapter = *self.queue.front()?;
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
                    v.server_notices.dismiss(adapter, cx);
                    cx.notify();
                });
            });
            self.timer = Some((now, task));
        }
        // A paused timer or temporarily hidden notice resumes the same entrance.
        self.phase = Phase::Showing;
        self.slide.set_at(true, now);
        if !animate {
            self.slide.finish();
        }
        self.frame(now)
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
            self.server_notices.queue.push_back(adapter);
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
