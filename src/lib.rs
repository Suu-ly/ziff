mod agent;
mod annotations;
mod blame;
mod cards;
mod commit_time;
mod edit_menu;
mod editor;
mod file_icons;
mod fonts;
mod git;
mod groups;
mod history;
mod hover;
mod icons;
mod image_preview;
pub mod integration;
mod interface;
mod launcher;
mod lsp;
mod menus;
mod motion;
mod navigation;
mod operation;
mod overlays;
mod position;
mod review_state;
mod search;
mod selection;
mod shortcuts;
mod snapshot;
mod store;
mod syntax;
#[cfg(test)]
mod tests;
mod theme;
mod titlebar;
mod viewer;
mod whitespace;
mod worktrees;
mod zoom;

use gpui::{prelude::*, *};
use gpui_component::Root;
use viewer::*;

#[derive(Default)]
pub struct AppConfig {
    pub integration: Option<integration::Integration>,
}

pub fn run(config: AppConfig) {
    let mut args = std::env::args_os().skip(1).peekable();
    if let Some(first) = args.peek() {
        // LaunchServices may supply Finder or Cocoa arguments when starting the GUI.
        let flag = first.to_string_lossy();
        if flag == "--wait-for-cli" {
            return run_gui(config);
        }
        if !["-psn_", "-NS", "-Apple"]
            .iter()
            .any(|prefix| flag.starts_with(prefix))
        {
            if flag == "--cli" {
                args.next();
            }
            let registry =
                agent::Registry::new(config.integration.as_ref().map(|i| i.provider.as_ref()));
            std::process::exit(agent::run_cli(&registry, args));
        }
    }
    run_gui(config);
}

/// Starts the viewer directly, preserving process arguments for integration startup hooks.
pub fn run_gui(config: AppConfig) {
    let registry = agent::Registry::new(config.integration.as_ref().map(|i| i.provider.as_ref()));
    let wait_for_cli = std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--wait-for-cli");
    let app = Application::new().with_assets(icons::TablerAssets);
    let (send, requests) = async_channel::unbounded();
    app.on_open_urls(move |urls| {
        for path in urls
            .iter()
            .filter_map(|s| url::Url::parse(s).ok()?.to_file_path().ok())
        {
            if path.is_dir() {
                let _ = send.try_send(path);
            }
        }
    });
    app.on_reopen(|cx| {
        if let Some(window) = cx.windows().into_iter().find_map(|h| h.downcast::<Root>()) {
            let _ = window.update(cx, |_, w, _| w.activate_window());
        }
    });
    app.run(move |cx| {
        fonts::register(cx).expect("Load bundled Ziff fonts");
        gpui_component::init(cx);
        bind_review_keys(cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &HideApp, cx| cx.hide());
        cx.on_action(|_: &AboutApp, _| {
            if let Some(main) = objc2::MainThreadMarker::new() {
                objc2_app_kit::NSApplication::sharedApplication(main)
                    .orderFrontStandardAboutPanel(None);
            }
        });
        let bounds = Bounds::centered(None, size(px(1220.), px(800.)), cx);
        let mut owner = None;
        let handle = cx
            .open_window(
                WindowOptions {
                    is_movable: false,
                    titlebar: Some(TitlebarOptions {
                        appears_transparent: true,
                        ..Default::default()
                    }),
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(850.), px(540.))),
                    ..Default::default()
                },
                |w, cx| {
                    w.set_window_title("Ziff");
                    let checkout = requests.try_recv().ok();
                    let mut startup = Startup::profile(store::support(), checkout, config);
                    startup.wait_for_cli = wait_for_cli;
                    let view = mount_viewer(startup, w, cx);
                    owner = Some(view.clone());
                    cx.new(|cx| Root::new(view, w, cx))
                },
            )
            .expect("open Ziff window");
        let owner = owner.unwrap();
        // Integration startup hooks register during mount, before this check.
        if launcher::installed_app() {
            let viewer = owner.downgrade();
            integration::on_first_frame(cx, move |window, cx| {
                let _ = viewer.update(cx, |v, cx| {
                    v.check_launcher(
                        window.window_handle(),
                        launcher::Check::Startup(store::support()),
                        cx,
                    );
                });
            });
        }
        match agent::listen(registry) {
            Ok(commands) => {
                let viewer = owner.clone();
                cx.spawn(async move |cx| {
                    while let Ok(request) = commands.recv().await {
                        let _ = handle.update(cx, |_, w, cx| {
                            viewer.update(cx, |view, cx| view.agent_request(request, w, cx));
                        });
                    }
                })
                .detach();
            }
            Err(e) => eprintln!("Ziff CLI unavailable: {e:#}"),
        }
        cx.spawn(async move |cx| {
            while let Ok(path) = requests.recv().await {
                let _ = handle.update(cx, |_, w, cx| {
                    owner.update(cx, |v, cx| v.open_checkout(path, cx));
                    w.activate_window();
                    cx.activate(true);
                });
            }
        })
        .detach();
        cx.on_window_closed(|cx| {
            if !cx.windows().iter().any(|h| h.downcast::<Root>().is_some()) {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}
fn mount_viewer(start: Startup, w: &mut Window, cx: &mut App) -> Entity<Viewer> {
    let view = cx.new(|cx| Viewer::for_checkout(start, w, cx));
    view.read(cx).state.shortcuts.clone().install(cx);
    view
}

fn bind_review_keys(cx: &mut App) {
    use gpui_component::input as edit;
    cx.bind_keys([
        // The editable field keeps its native keymap. These menu equivalents
        // let AppKit display the shortcuts for the validated menu commands.
        KeyBinding::new("cmd-z", MenuUndo, Some("NativeMenu")),
        KeyBinding::new("cmd-shift-z", MenuRedo, Some("NativeMenu")),
        KeyBinding::new("cmd-x", MenuCut, Some("NativeMenu")),
        KeyBinding::new("cmd-c", MenuCopy, Some("NativeMenu")),
        KeyBinding::new("cmd-v", MenuPaste, Some("NativeMenu")),
        KeyBinding::new("cmd-a", MenuSelectAll, Some("NativeMenu")),
        KeyBinding::new("cmd-h", HideApp, None),
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("enter", SaveNote, Some("NoteEditor > Input")),
        KeyBinding::new(
            "shift-enter",
            edit::Enter { secondary: false },
            Some("NoteEditor > Input"),
        ),
        KeyBinding::new("enter", NextMatch, Some("ChangeSearch > Input")),
        KeyBinding::new("shift-enter", PreviousMatch, Some("ChangeSearch > Input")),
        KeyBinding::new("escape", DismissPanel, Some("Review")),
        KeyBinding::new("cmd-shift-v", PastePlain, Some("Input")),
        KeyBinding::new("cmd-c", edit::Copy, Some("Review && !Input")),
        KeyBinding::new("cmd-a", edit::SelectAll, Some("Review && !Input")),
    ]);
    shortcuts::Bindings::default().install(cx);
}
