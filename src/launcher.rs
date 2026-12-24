//! The CLI belongs to the installation shared by all editions.
mod system;

#[cfg(feature = "test-support")]
pub use system::tests::migrate_fixture as test_migrated_launcher;

use crate::{
    integration::{Palette, button_body, control, dp, label, row, spinner},
    viewer::Viewer,
};
use gpui::{prelude::*, *};
use std::path::{Path, PathBuf};

pub(crate) fn installed_app() -> bool {
    let app = Path::new("/Applications/Ziff.app");
    !cfg!(debug_assertions)
        && !app.is_symlink()
        && !Path::new("/Applications").is_symlink()
        && std::env::current_exe().is_ok_and(|exe| exe == app.join("Contents/MacOS/Ziff"))
}

pub(crate) struct Launcher {
    pub state: State,
    pub needs_update: fn() -> bool,
    pub migrate: fn() -> bool,
}

impl Launcher {
    pub fn installed() -> Self {
        Self {
            state: State::Hidden,
            needs_update: system::needs_update,
            migrate: system::migrate,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    Hidden,
    Available,
    Prompting,
    Installing,
    Updated,
}

// Declining the prompt leaves Settings available across launches and updates.
fn first_offer(support: &Path) -> bool {
    std::fs::create_dir_all(support).is_ok()
        && std::fs::File::create_new(support.join("cli-upgrade-offered")).is_ok()
}

impl Viewer {
    pub(crate) fn check_launcher(
        &self,
        window: AnyWindowHandle,
        support: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let needs_update = self.launcher.needs_update;
        cx.spawn(async move |this, cx| {
            let Some(offer) = cx
                .background_spawn(async move { needs_update().then(|| first_offer(&support)) })
                .await
            else {
                return;
            };
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |u, cx| {
                    u.set_launcher(State::Available, cx);
                    if offer {
                        u.offer_launcher(window, cx);
                    }
                });
            });
        })
        .detach();
    }

    fn offer_launcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.launcher.state != State::Available {
            return;
        }
        self.set_launcher(State::Prompting, cx);
        let migrate = self.launcher.migrate;
        let answer = window.prompt(
            PromptLevel::Info,
            "Enable the new ziff commands?",
            Some("Ziff will update /usr/local/bin/ziff for all users on this Mac. macOS will ask for administrator approval. You can also do this later in Settings."),
            &[PromptButton::ok("Update CLI"), PromptButton::cancel("Not Now")],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if !matches!(answer.await, Ok(0)) {
                let _ = this.update(cx, |u, cx| u.set_launcher(State::Available, cx));
                return;
            }
            if this
                .update(cx, |u, cx| u.set_launcher(State::Installing, cx))
                .is_err()
            {
                return;
            }
            let success = cx.background_spawn(async move { migrate() }).await;
            let _ = this.update(cx, |u, cx| {
                if success {
                    u.set_launcher(State::Updated, cx);
                } else {
                    u.set_launcher(State::Available, cx);
                    u.warn(
                        "CLI unchanged. Retry in Settings or ask your administrator.",
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    fn set_launcher(&mut self, state: State, cx: &mut Context<Self>) {
        self.launcher.state = state;
        cx.notify();
    }

    pub(crate) fn launcher_row(&self, p: Palette, cx: &Context<Self>) -> Option<Div> {
        let state = self.launcher.state;
        let text = match state {
            State::Hidden => return None,
            State::Available | State::Prompting => "Command-line launcher",
            State::Installing => "Updating CLI…",
            State::Updated => "CLI updated",
        };
        let row = row()
            .w_full()
            .h(dp(48.))
            .px_3()
            .gap_2()
            .rounded(dp(20.))
            .bg(rgb(p.panel))
            .child(label(text, p.text).flex_1().min_w_0().truncate());
        Some(match state {
            State::Available => row.child(
                button_body(
                    control("update-cli", false, p),
                    "Update CLI".into(),
                    p.text,
                    cx,
                )
                .on_click(cx.listener(|view, _, window, cx| {
                    cx.stop_propagation();
                    view.offer_launcher(window, cx);
                })),
            ),
            State::Installing => row.child(spinner(p.dim, 16)),
            _ => row,
        })
    }
}
