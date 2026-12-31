//! Window-local toasts. Only the window starting an installation owns its notices.
use super::*;
use crate::lsp::{LanguageAdapter, Tools, install::Status};
use std::collections::VecDeque;

const DISPLAY_TIME: Duration = Duration::from_secs(8);

// The same operation can be started by a click or an automatic refresh.
// Carry the origin with the operation until its result arrives.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToastOrigin {
    UserAction,
    Background,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Hidden,
    Showing,
    Exiting,
}

#[derive(Clone, Copy)]
pub(crate) struct ServerToast {
    pub adapter: LanguageAdapter,
    pub message: ServerMessage,
    pub progress: f32,
    pub exiting: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ServerMessage {
    Installing,
    Installed,
    Missing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToastKind {
    Error,
    Warning,
    Success,
    Definition,
    DefinitionProgress,
    LoadProgress,
    Filter,
    Indentation,
    RemoteUpdate,
    RestoreError,
}

impl ToastKind {
    fn duration(self) -> Option<Duration> {
        match self {
            Self::Error
            | Self::RestoreError
            | Self::Filter
            | Self::Indentation
            | Self::DefinitionProgress
            | Self::LoadProgress => None,
            Self::Warning | Self::RemoteUpdate => Some(DISPLAY_TIME),
            Self::Success => Some(Duration::from_secs(4)),
            Self::Definition => Some(Duration::from_secs(3)),
        }
    }
}

pub(crate) struct ToastFrame {
    pub flash: Option<f32>,
    pub kind: ToastKind,
    pub id: usize,
    pub message: SharedString,
    pub progress: f32,
    pub exiting: bool,
}

struct ToastClock {
    remaining: Option<Duration>,
    timer: Option<(Instant, Task<()>)>,
    hovered: bool,
    phase: Phase,
    slide: Slide,
}

impl Default for ToastClock {
    fn default() -> Self {
        Self {
            remaining: Some(DISPLAY_TIME),
            timer: None,
            hovered: false,
            phase: Phase::Hidden,
            slide: Slide::toast(),
        }
    }
}

impl ToastClock {
    fn refresh(&mut self, now: Instant, duration: Option<Duration>) {
        // Dropping the task cancels its deadline. A hovered toast starts the
        // new countdown only after the pointer leaves.
        self.timer = None;
        self.remaining = duration;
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
                self.remaining = self
                    .remaining
                    .map(|d| d.saturating_sub(now.duration_since(start)));
            }
            if blocked {
                self.phase = Phase::Hidden;
                self.hovered = false;
                return None;
            }
        } else if self.timer.is_none()
            && let Some(remaining) = self.remaining
        {
            let delay = cx.background_executor().timer(remaining);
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

enum RequestPhase {
    Checking,
    Installing,
}

#[derive(Default)]
pub(crate) struct ServerNotices {
    // Progress can continue after the toast expires or the user opens Settings.
    requests: HashMap<LanguageAdapter, RequestPhase>,
    queue: VecDeque<(LanguageAdapter, ServerMessage)>,
    clock: ToastClock,
    pub(crate) reveal: Option<LanguageAdapter>,
}

impl ServerNotices {
    pub(crate) fn requested(&mut self, adapter: LanguageAdapter) {
        self.requests.insert(adapter, RequestPhase::Checking);
    }

    pub(crate) fn current(&self) -> Option<LanguageAdapter> {
        self.queue.front().map(|&(adapter, _)| adapter)
    }

    pub(crate) fn dismiss(&mut self, adapter: LanguageAdapter, cx: &Context<Viewer>) {
        if self.current() != Some(adapter) {
            self.queue.retain(|&(a, _)| a != adapter);
            return;
        }
        match self.clock.phase {
            Phase::Hidden => self.advance(),
            Phase::Showing => self.clock.dismiss(cx.background_executor().now()),
            Phase::Exiting => {}
        }
    }

    fn started(&mut self, adapter: LanguageAdapter) {
        if let Some(phase @ RequestPhase::Checking) = self.requests.get_mut(&adapter) {
            *phase = RequestPhase::Installing;
            self.queue.push_back((adapter, ServerMessage::Installing));
        }
    }

    fn ready(&mut self, adapter: LanguageAdapter, cx: &Context<Viewer>) {
        if let Some((_, message)) = self.queue.iter_mut().find(|(a, _)| *a == adapter) {
            match message {
                ServerMessage::Installing => *message = ServerMessage::Installed,
                ServerMessage::Missing => self.dismiss(adapter, cx),
                ServerMessage::Installed => {}
            }
        }
    }

    fn unavailable(&mut self, adapter: LanguageAdapter, now: Instant) {
        if let Some((_, message)) = self.queue.iter_mut().find(|(a, _)| *a == adapter) {
            *message = ServerMessage::Missing;
            if self.current() == Some(adapter) {
                self.clock.refresh(now, Some(DISPLAY_TIME));
            }
        } else {
            self.queue.push_back((adapter, ServerMessage::Missing));
        }
    }

    fn advance(&mut self) {
        self.queue.pop_front();
        self.clock = ToastClock::default();
    }

    pub(crate) fn hover(&mut self, adapter: LanguageAdapter, over: bool) {
        if self.clock.phase == Phase::Showing && self.current() == Some(adapter) {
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
        let &(adapter, message) = self.queue.front()?;
        let progress = self.clock.tick(blocked, animate, cx, move |v, cx| {
            v.server_notices.dismiss(adapter, cx)
        })?;
        Some(ServerToast {
            adapter,
            message,
            progress,
            exiting: self.clock.phase == Phase::Exiting,
        })
    }
}

struct Flash {
    start: Instant,
    initial: f32,
}

impl Flash {
    // Rise for 54 ms and fade for 246 ms. Rapid repeats pick up the current tint.
    fn intensity(&self, now: Instant) -> Option<f32> {
        let elapsed = now.saturating_duration_since(self.start);
        if elapsed >= Duration::from_millis(300) {
            return None;
        }
        let ms = elapsed.as_secs_f32() * 1000.;
        Some(if ms < 54. {
            self.initial + (1. - self.initial) * ms / 54.
        } else {
            (300. - ms) / 246.
        })
    }
}

#[derive(PartialEq)]
pub(super) enum SuccessTarget {
    File(PathBuf),
    Commit(SharedString),
}

struct Toast {
    flash: Option<Flash>,
    kind: ToastKind,
    message: SharedString,
    target: Option<SuccessTarget>,
    clock: ToastClock,
}

impl Toast {
    fn refresh(&mut self, message: SharedString, origin: ToastOrigin, now: Instant) {
        if self.message != message {
            // Different definition results can occupy the same card.
            self.message = message;
            self.flash = None;
        } else if origin == ToastOrigin::UserAction && self.clock.phase != Phase::Hidden {
            let initial = self
                .flash
                .as_ref()
                .and_then(|flash| flash.intensity(now))
                .unwrap_or_default();
            self.flash = Some(Flash {
                start: now,
                initial,
            });
        }
        self.clock.refresh(now, self.kind.duration());
    }
}

// Refresh creates a new request even if the compared revisions haven't changed.
// Only copy the comparison identity when a new warning is needed.
struct IndentationComparison {
    root: PathBuf,
    source: String,
    target: String,
    head: String,
    base: String,
}

impl IndentationComparison {
    fn matches(&self, review: &Review) -> bool {
        self.root == review.root
            && self.source == review.source
            && self.target == review.target
            && self.head == review.head
            && self.base == review.base
    }
}

#[derive(Default)]
pub(crate) struct Toasts {
    next: usize,
    messages: std::collections::BTreeMap<usize, Toast>,
    definition_progress: Option<usize>,
    filter_message: Option<SharedString>,
    indentation: Option<IndentationComparison>,
}

impl Toasts {
    pub(super) fn update_progress(&mut self, id: usize, message: &'static str) {
        if let Some(toast) = self.messages.get_mut(&id) {
            toast.message = message.into();
        }
    }

    pub(super) fn remove_progress(&mut self, id: usize) {
        self.messages.remove(&id);
    }

    pub(super) fn insert(&mut self, kind: ToastKind, message: SharedString) -> usize {
        self.insert_with_target(kind, message, None)
    }

    fn insert_with_target(
        &mut self,
        kind: ToastKind,
        message: SharedString,
        target: Option<SuccessTarget>,
    ) -> usize {
        self.next += 1;
        let clock = ToastClock {
            remaining: kind.duration(),
            ..Default::default()
        };
        self.messages.insert(
            self.next,
            Toast {
                flash: None,
                kind,
                message,
                target,
                clock,
            },
        );
        self.next
    }

    pub(super) fn success(&mut self, message: SharedString, target: SuccessTarget, now: Instant) {
        if let Some((&id, toast)) = self
            .messages
            .iter_mut()
            .find(|(_, t)| t.kind == ToastKind::Success && t.message == message)
        {
            if toast.target.as_ref() == Some(&target) {
                toast.refresh(message, ToastOrigin::UserAction, now);
                return;
            }
            // Remove even an exiting card before the new one enters. Dropping
            // its clock also cancels the old target's expiry timer.
            self.messages.remove(&id);
        }
        self.insert_with_target(ToastKind::Success, message, Some(target));
    }

    // Autosaves have no UI clock. A repeated failure leaves the card alone.
    pub(super) fn background_error(&mut self, message: &str) {
        if self.messages.values().any(|t| {
            t.kind == ToastKind::Error
                && t.message.as_ref() == message
                && t.clock.phase != Phase::Exiting
        }) {
            return;
        }
        self.insert(ToastKind::Error, message.to_owned().into());
    }

    pub(super) fn show(
        &mut self,
        kind: ToastKind,
        message: SharedString,
        origin: ToastOrigin,
        now: Instant,
    ) {
        // Definition results replace one another. Independent warnings stack.
        if let Some(toast) = self
            .messages
            .values_mut()
            .find(|t| t.kind == kind && (kind == ToastKind::Definition || t.message == message))
        {
            toast.refresh(message, origin, now);
        } else {
            self.insert(kind, message);
        }
    }

    pub(super) fn clear_remote_update(&mut self) {
        self.messages
            .retain(|_, t| t.kind != ToastKind::RemoteUpdate);
    }

    pub(super) fn clear_restore_error(&mut self) {
        self.messages
            .retain(|_, t| t.kind != ToastKind::RestoreError);
    }

    pub(super) fn restore_error(&mut self, message: String) {
        self.clear_restore_error();
        self.insert(ToastKind::RestoreError, message.into());
    }

    pub(crate) fn showing(&self, id: usize, kind: ToastKind) -> bool {
        self.messages
            .get(&id)
            .is_some_and(|t| t.kind == kind && t.clock.phase == Phase::Showing)
    }

    pub(super) fn clear_definition(&mut self) {
        self.messages.retain(|_, t| t.kind != ToastKind::Definition);
    }

    pub(super) fn begin_definition(&mut self) {
        // Keep the previous result in place until the new result or progress
        // replaces it. A fast retry can then flash the existing card.
        self.sync_definition_progress(None);
    }

    // Keep the same card through server updates and destination loading.
    // Remember its id after dismissal so a later update cannot reopen it.
    fn sync_definition_progress(&mut self, message: Option<String>) {
        match (self.definition_progress, message) {
            (None, Some(message)) => {
                self.clear_definition();
                self.definition_progress =
                    Some(self.insert(ToastKind::DefinitionProgress, message.into()));
            }
            (Some(id), Some(message)) => {
                if let Some(toast) = self.messages.get_mut(&id)
                    && toast.message.as_ref() != message
                {
                    toast.message = message.into();
                }
            }
            (Some(id), None) => {
                self.messages.remove(&id);
                self.definition_progress = None;
            }
            (None, None) => {}
        }
    }

    pub(crate) fn definition(&self) -> Option<&str> {
        self.messages
            .values()
            .find(|t| t.kind == ToastKind::Definition && t.clock.phase != Phase::Exiting)
            .map(|t| t.message.as_ref())
    }

    // A filter warning belongs to the field whenever the field is visible.
    pub(crate) fn sync_filter(&mut self, message: Option<&str>) {
        // Remember the current warning even after its toast has been dismissed.
        if self.filter_message.as_ref().map(AsRef::as_ref) == message {
            return;
        }
        self.messages.retain(|_, t| t.kind != ToastKind::Filter);
        self.filter_message = message.map(|text| text.to_owned().into());
        if let Some(message) = self.filter_message.clone() {
            self.insert(ToastKind::Filter, message);
        }
    }

    // Dismissing removes the card but keeps the affected comparison until the
    // condition clears. Merely switching views doesn't reset the warning.
    fn sync_indentation(&mut self, affected: Option<&Review>) {
        match (&self.indentation, affected) {
            (None, None) => return,
            (Some(previous), Some(review)) if previous.matches(review) => return,
            _ => {}
        }
        self.messages
            .retain(|_, t| t.kind != ToastKind::Indentation);
        self.indentation = affected.map(|review| IndentationComparison {
            root: review.root.clone(),
            source: review.source.clone(),
            target: review.target.clone(),
            head: review.head.clone(),
            base: review.base.clone(),
        });
        if affected.is_some() {
            self.insert(
                ToastKind::Indentation,
                "Python or YAML indentation changes are hidden.".into(),
            );
        }
    }

    #[cfg(test)]
    pub(crate) fn ids(&self) -> Vec<usize> {
        self.messages.keys().copied().collect()
    }

    pub(crate) fn hover(&mut self, id: usize, over: bool) {
        if let Some(toast) = self.messages.get_mut(&id) {
            toast.clock.hovered = over;
        }
    }

    pub(crate) fn dismiss(&mut self, id: usize, now: Instant) {
        if let Some(toast) = self.messages.get_mut(&id) {
            toast.clock.dismiss(now);
        }
    }

    fn frames(&mut self, viewer: ToastVisibility, cx: &mut Context<Viewer>) -> Vec<ToastFrame> {
        let now = cx.background_executor().now();
        self.messages
            .retain(|_, t| !t.clock.finished(now, viewer.animate));
        self.messages
            .iter_mut()
            .filter(|(_, t)| t.kind != ToastKind::Indentation || viewer.indentation)
            .map(|(&id, toast)| {
                let progress = toast
                    .clock
                    .tick(false, viewer.animate, cx, move |v, cx| {
                        v.toasts.dismiss(id, cx.background_executor().now());
                    })
                    .unwrap();
                let flash = toast.flash.as_ref().and_then(|f| f.intensity(now));
                if !viewer.animate || flash.is_none() {
                    toast.flash = None;
                }
                ToastFrame {
                    flash: flash.filter(|_| viewer.animate),
                    id,
                    kind: toast.kind,
                    message: toast.message.clone(),
                    progress,
                    exiting: toast.clock.phase == Phase::Exiting,
                }
            })
            .collect()
    }
}

struct ToastVisibility {
    animate: bool,
    indentation: bool,
}

impl Viewer {
    pub(crate) fn review_toasts(&mut self, cx: &mut Context<Self>) -> Vec<ToastFrame> {
        self.toasts
            .sync_definition_progress(self.definition_message(cx));
        let filter_warning =
            !self.filter_error.is_empty() && (!self.filters_open || self.files.enabled);
        self.toasts
            .sync_filter(filter_warning.then_some(self.filter_error.as_str()));

        let ready = self.tree_ready()
            || (self.incoming.is_none() && !self.is_loading(LoadTrigger::Repository));
        if ready {
            let (review, hidden) = self
                .incoming
                .as_ref()
                .map_or((&self.review, self.hidden_indentation), |next| {
                    (&next.review, next.hidden_indentation)
                });
            self.toasts
                .sync_indentation((hidden && !self.state.show_whitespace).then_some(review));
        }
        self.toasts.frames(
            ToastVisibility {
                animate: self.state.animations.floating,
                indentation: ready && !self.files.enabled,
            },
            cx,
        )
    }

    pub(crate) fn reveal_indentation(&mut self, id: usize, cx: &mut Context<Self>) {
        let active = self.toasts.messages.get(&id).is_some_and(|toast| {
            toast.kind == ToastKind::Indentation && toast.clock.phase == Phase::Showing
        });
        if active && !self.files.enabled && !self.state.show_whitespace {
            self.toggle_whitespace(cx);
        }
    }

    pub(crate) fn warn(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.warn_from(ToastOrigin::UserAction, message, cx);
    }

    pub(crate) fn warn_from(
        &mut self,
        origin: ToastOrigin,
        message: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.toasts.show(
            ToastKind::Warning,
            message.into(),
            origin,
            cx.background_executor().now(),
        );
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
        // Hover and definition requests can arrive before the usual file warm-up.
        if matches!(server.read(cx).status, Status::Available) {
            if self.files.cycling_tabs() {
                return None;
            }
            self.server_notices.requested(adapter);
        }
        server.update(cx, |s, cx| s.ready(cx))
    }

    pub(super) fn update_server_notice(
        &mut self,
        adapter: LanguageAdapter,
        cx: &mut Context<Self>,
    ) {
        let server = &self.language_servers[&adapter];
        let notices = &mut self.server_notices;
        match &server.read(cx).status {
            Status::Checking => return notices.dismiss(adapter, cx),
            Status::Installing(_) => return notices.started(adapter),
            Status::Ready(_) => notices.ready(adapter, cx),
            Status::Available | Status::Removed => notices.dismiss(adapter, cx),
            Status::Missing | Status::Failed(_) => {
                if notices.requests.contains_key(&adapter)
                    && server.update(cx, |s, _| s.claim_missing_notice())
                {
                    notices.unavailable(adapter, cx.background_executor().now());
                }
            }
        }
        notices.requests.remove(&adapter);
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
