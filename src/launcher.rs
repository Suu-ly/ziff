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
}

pub(crate) enum Check {
    Startup(PathBuf),
    Refresh,
    Request,
}

impl Check {
    fn resolve(self, needs_update: fn() -> bool) -> State {
        if !needs_update() {
            return State::Hidden;
        }
        match self {
            Self::Startup(support) if first_offer(&support) => State::Prompting,
            Self::Request => State::Prompting,
            _ => State::Available,
        }
    }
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
        check: Check,
        cx: &mut Context<Self>,
    ) {
        let previous = self.launcher.state;
        if previous != State::Available && !matches!(check, Check::Startup(_)) {
            return;
        }
        let needs_update = self.launcher.needs_update;
        cx.spawn(async move |this, cx| {
            let next = cx
                .background_spawn(async move { check.resolve(needs_update) })
                .await;
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |u, cx| {
                    // A delayed check must not restore a button after installation.
                    if u.launcher.state != previous {
                        return;
                    }
                    u.set_launcher(next, cx);
                    if next == State::Prompting {
                        u.offer_launcher(window, cx);
                    }
                });
            });
        })
        .detach();
    }

    fn offer_launcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let migrate = self.launcher.migrate;
        let needs_update = self.launcher.needs_update;
        let answer = window.prompt(
            PromptLevel::Info,
            "Enable the new ziff commands?",
            Some("Ziff will update /usr/local/bin/ziff for all users on this Mac. macOS will ask for administrator approval. You can also do this later in Settings."),
            &[PromptButton::ok("Update CLI"), PromptButton::cancel("Not Now")],
            cx,
        );
        cx.spawn(async move |this, cx| {
            let approved = matches!(answer.await, Ok(0));
            if approved
                && this
                    .update(cx, |u, cx| u.set_launcher(State::Installing, cx))
                    .is_err()
            {
                return;
            }
            let still_needed = cx
                .background_spawn(async move {
                    let installed = approved && migrate();
                    !installed && needs_update()
                })
                .await;
            let _ = this.update(cx, |u, cx| {
                if still_needed {
                    u.set_launcher(State::Available, cx);
                    if approved {
                        u.warn(
                            "CLI unchanged. Retry in Settings or ask your administrator.",
                            cx,
                        );
                    }
                } else {
                    u.set_launcher(State::Hidden, cx);
                }
            });
        })
        .detach();
    }

    fn set_launcher(&mut self, state: State, cx: &mut Context<Self>) {
        if self.launcher.state != state {
            self.launcher.state = state;
            cx.notify();
        }
    }

    pub(crate) fn launcher_row(&self, p: Palette, cx: &Context<Self>) -> Option<Div> {
        let state = self.launcher.state;
        let text = match state {
            State::Hidden => return None,
            State::Available | State::Prompting => "Command-line launcher",
            State::Installing => "Updating CLI…",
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
                    view.check_launcher(window.window_handle(), Check::Request, cx);
                }))
                .map(|button| {
                    crate::interface::keyboard::scroll_button(button, &self.settings_scroll)
                }),
            ),
            State::Installing => row.child(spinner(p.dim, 16)),
            _ => row,
        })
    }
}
