//! Optional, statically linked review integration. Only the provider crosses
//! threads. UI implementations and the opaque host handle stay on the main thread.
mod notes;
mod snapshot;

pub use crate::agent::{
    Action as AgentAction, Arguments as AgentArguments, Input as AgentInput, Intent as AgentIntent,
};
pub use crate::interface::{
    TooltipExt, button_body, button_frame, column, control, label, row, spinner,
};
use crate::{
    git::RevisionPins,
    viewer::{ToastOrigin, Viewer},
};
pub use crate::{icons::Symbol, operation::Operation, store::Side, theme::Palette, zoom::dp};
use gpui::{App, Div, Stateful, WeakEntity, Window};
use gpui_component::input::Input;
pub(crate) use notes::{ImportId, Origin, import_notes};
use serde::{Deserialize, Serialize};
pub(crate) use snapshot::matching_remote;
use std::{path::PathBuf, sync::Arc};

#[cfg(feature = "test-support")]
pub use crate::launcher::test_migrated_launcher;
#[cfg(feature = "test-support")]
pub use crate::store::test_saved_review;

/// Schedule a startup hook once the viewer window is ready. Hooks run in
/// registration order, before any asynchronous installation prompts.
pub fn on_first_frame(cx: &mut App, callback: impl FnOnce(&mut Window, &mut App) + 'static) {
    // The window is still being constructed when the integration attaches.
    cx.defer(move |cx| {
        if let Some(window) = cx.windows().first().copied() {
            let _ = window.update(cx, |_, window, _| {
                window.on_next_frame(callback);
                // Deferred startup runs outside rendering, with no current view to animate.
                window.refresh();
            });
        }
    });
}

pub struct Integration {
    pub provider: Arc<dyn ReviewProvider>,
    pub ui: Box<dyn IntegrationUi>,
}

#[derive(Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub struct Target {
    pub repo: String,
    pub number: u64,
}

/// Picker text travels with the target but is never part of its saved identity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReviewChoice {
    pub target: Target,
    /// Shown before the repository. Put any required disambiguation first.
    pub label: String,
}

pub struct Revision {
    pub source: String,
    pub base: String,
    pub target: String,
    pub source_ref: Option<String>,
}

pub struct Snapshot {
    pub source: String,
    pub destination: String,
    pub version: Revision,
    pub same_repository: bool,
    /// None means unavailable. An empty vector is a successful, empty response.
    pub discussions: Option<Vec<Discussion>>,
}

pub struct Discussion {
    pub id: String,
    pub resolved: bool,
    pub outdated: bool,
    pub positions: Vec<Position>,
    pub comments: Vec<Comment>,
}

pub struct Comment {
    pub id: String,
    pub content: String,
    pub author: String,
}

/// One-based lines and UTF-16 columns. Prefer current positions when several
/// versions of the same discussion are available.
#[derive(Default)]
pub struct Position {
    pub path: Option<PathBuf>,
    pub side: Option<Side>,
    pub old_commit_id: Option<String>,
    pub new_commit_id: Option<String>,
    pub start_line: Option<usize>,
    pub end_line: Option<usize>,
    pub start_column: Option<usize>,
    pub end_column: Option<usize>,
}

pub struct Request<'a, T: ?Sized> {
    pub operation: &'a Operation,
    pub value: &'a T,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SessionChange {
    Existing,
    SignedIn,
}

/// Validation, labels and remote matching are local. The remaining calls run
/// in background jobs. Error messages must be safe to display to the user.
pub trait ReviewProvider: Send + Sync {
    /// Stable, profile-safe identifier using ASCII letters, digits, dash or
    /// underscore. The standard profile name is reserved.
    fn id(&self) -> &'static str;
    /// Version of the executable when the integration ships independently of Ziff.
    fn edition_version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }
    /// Commands contributed to the installed CLI under this provider's ID.
    fn agent_actions(&self) -> &'static [AgentAction] {
        &[]
    }

    /// Only the original source of pre-profile records can interpret them.
    /// Other integrations start with ordinary settings and local notes.
    fn owns_legacy_reviews(&self) -> bool {
        false
    }
    fn validate(&self, input: &str) -> Result<(), &'static str>;
    fn authenticate(&self, op: &Operation) -> anyhow::Result<SessionChange>;
    fn resolve(&self, request: Request<'_, str>) -> anyhow::Result<Vec<ReviewChoice>>;
    fn matches_remote(&self, target: &Target, url: &str) -> bool;
    fn load(&self, request: Request<'_, Target>) -> anyhow::Result<Snapshot>;
    fn label(&self, target: &Target) -> String;
}

#[derive(Clone, Copy)]
pub struct ReviewCommand {
    pub label: &'static str,
    pub shortcut: &'static str,
}

pub struct ModalStyle {
    pub width: f32,
    pub field_height: f32,
    pub trailing_width: f32,
    pub hint: &'static str,
}

/// The host owns focus, input, scrolling and keyboard navigation. The adapter
/// composes the actual view from these controls and its own actions.
pub struct ReviewModal {
    pub host: ReviewHost,
    pub colors: Palette,
    pub surface: Stateful<Div>,
    pub input: Input,
    pub placeholder: Option<Div>,
    pub separator: gpui::AnyElement,
    pub results: Option<Div>,
    pub busy: bool,
    pub can_submit: bool,
}

pub trait IntegrationUi {
    fn command(&self) -> ReviewCommand;
    fn attach(&mut self, host: ReviewHost, cx: &mut App);
    fn signed_in(&self, cx: &mut App);
    fn settings(&self, colors: Palette, cx: &App) -> (&'static str, Div);
    fn settings_header(&self, _colors: Palette, _cx: &App) -> Option<Stateful<Div>> {
        None
    }
    fn settings_badge(&self, _cx: &App) -> bool {
        false
    }
    fn modal_style(&self) -> ModalStyle;
    fn modal(&self, modal: ReviewModal) -> Stateful<Div>;
}

#[derive(Clone)]
pub struct ReviewHost {
    pub(crate) viewer: WeakEntity<Viewer>,
    pub(crate) picker: Option<crate::navigation::PickerVersion>,
}

impl ReviewHost {
    pub fn submit(&self, choice: Option<usize>, cx: &mut App) {
        let _ = self.viewer.update(cx, |v, cx| {
            if self
                .picker
                .is_none_or(|version| v.picker.as_ref().is_some_and(|p| p.version == version))
            {
                v.submit_review(choice, cx);
            }
        });
    }
    /// Flush the current review without discarding a note being composed.
    pub fn prepare_restart(&self, cx: &mut App) -> bool {
        self.viewer
            .update(cx, |v, cx| v.prepare_restart(cx))
            .unwrap_or(false)
    }
    pub fn refresh(&self, cx: &mut App) {
        let _ = self.viewer.update(cx, |v, cx| v.background_refresh(cx));
    }
    pub fn notify(&self, cx: &mut App) {
        cx.notify(self.viewer.entity_id());
    }
    pub fn warn(&self, message: String, cx: &mut App) {
        let _ = self.viewer.update(cx, |v, cx| {
            v.warn_from(ToastOrigin::Background, message, cx)
        });
    }
}

pub(crate) struct ReviewSession {
    pub provider: &'static str,
    pub target: Target,
    pub display_pins: RevisionPins,
}

/// Exercise a downstream integration in an isolated GPUI window using the real
/// startup path. The caller owns the temporary support directory and checkout.
#[cfg(feature = "test-support")]
pub fn test_window(
    config: crate::AppConfig,
    support: PathBuf,
    checkout: Option<PathBuf>,
    cx: &mut gpui::TestAppContext,
) -> &mut gpui::VisualTestContext {
    use gpui::{px, size};
    cx.update(|cx| {
        crate::fonts::register(cx).unwrap();
        gpui_component::init(cx);
        crate::bind_review_keys(cx);
    });
    let start = crate::viewer::Startup::profile(support, checkout, config);
    let (_, window) = cx.add_window_view(|w, cx| {
        let view = crate::mount_viewer(start, w, cx);
        gpui_component::Root::new(view, w, cx)
    });
    window.simulate_resize(size(px(1220.), px(900.)));
    window.run_until_parked();
    window
}
