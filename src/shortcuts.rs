use crate::{snapshot::TabDirection, viewer::*};
use gpui::{prelude::*, *};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(gpui::Action, Clone, PartialEq, Eq)]
#[action(namespace = review, no_json)]
pub(crate) struct ColorPickerTab(pub TabDirection);

#[derive(gpui::Action, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[action(namespace = review, no_json)]
pub enum FileTabCommand {
    Close,
    Reopen,
    Cycle(TabDirection),
    Adjacent(TabDirection),
    Position(usize),
    Last,
}

impl FileTabCommand {
    pub const KEYS: &[(&str, Self)] = &[
        ("cmd-w", Self::Close),
        ("cmd-shift-t", Self::Reopen),
        ("ctrl-tab", Self::Cycle(TabDirection::Forward)),
        ("ctrl-shift-tab", Self::Cycle(TabDirection::Backward)),
        ("cmd-shift-]", Self::Adjacent(TabDirection::Forward)),
        ("cmd-shift-[", Self::Adjacent(TabDirection::Backward)),
        // AppKit delivers shifted punctuation as its resulting character.
        ("cmd-}", Self::Adjacent(TabDirection::Forward)),
        ("cmd-{", Self::Adjacent(TabDirection::Backward)),
        ("cmd-1", Self::Position(0)),
        ("cmd-2", Self::Position(1)),
        ("cmd-3", Self::Position(2)),
        ("cmd-4", Self::Position(3)),
        ("cmd-5", Self::Position(4)),
        ("cmd-6", Self::Position(5)),
        ("cmd-7", Self::Position(6)),
        ("cmd-8", Self::Position(7)),
        ("cmd-9", Self::Last),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Command {
    Sidebar,
    Notes,
    WorkspaceView,
    Quick,
    External,
    Find,
    Next,
    Previous,
    Settings,
    Shortcuts,
    Larger,
    Smaller,
    Actual,
}
impl Command {
    const ALL: [Self; 13] = [
        Self::Sidebar,
        Self::Notes,
        Self::WorkspaceView,
        Self::Quick,
        Self::External,
        Self::Find,
        Self::Next,
        Self::Previous,
        Self::Settings,
        Self::Shortcuts,
        Self::Larger,
        Self::Smaller,
        Self::Actual,
    ];
    fn spec(
        self,
        external: Option<crate::integration::ReviewCommand>,
    ) -> (&'static str, Option<&'static str>, Box<dyn Action>) {
        use Command::*;
        match self {
            External => {
                let cmd = external.expect("enabled command");
                (cmd.label, Some(cmd.shortcut), Box::new(OpenExternal))
            }
            Sidebar => (
                "Toggle File Sidebar",
                Some("cmd-b"),
                Box::new(ToggleSidebar),
            ),
            Notes => ("Toggle Review Notes", Some("cmd-r"), Box::new(ToggleNotes)),
            WorkspaceView => (
                "Toggle Diff / File View",
                Some(TOGGLE_VIEW_KEY),
                Box::new(ToggleWorkspaceView),
            ),
            Quick => (
                "Quick Open Changed File",
                Some("cmd-p"),
                Box::new(QuickOpen),
            ),
            Find => ("Find", Some("cmd-f"), Box::new(FindChanges)),
            Next => ("Next Match", Some("cmd-g"), Box::new(NextMatch)),
            Previous => (
                "Previous Match",
                Some("cmd-shift-g"),
                Box::new(PreviousMatch),
            ),
            Settings => ("Settings", Some("cmd-,"), Box::new(Preferences)),
            Shortcuts => ("Shortcuts", None, Box::new(ShowShortcuts)),
            Larger => ("Zoom In", Some("cmd-+"), Box::new(ZoomIn)),
            Smaller => ("Zoom Out", Some("cmd--"), Box::new(ZoomOut)),
            Actual => ("Actual Size", Some("cmd-0"), Box::new(ActualSize)),
        }
    }
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(from = "BTreeMap<Command, Option<String>>")]
#[serde(into = "BTreeMap<Command, Option<String>>")]
pub struct Bindings(
    BTreeMap<Command, Option<String>>,
    Option<crate::integration::ReviewCommand>,
);

impl From<Bindings> for BTreeMap<Command, Option<String>> {
    fn from(value: Bindings) -> Self {
        value.0
    }
}

const TOGGLE_VIEW_KEY: &str = "cmd-d";

impl From<BTreeMap<Command, Option<String>>> for Bindings {
    fn from(mut saved: BTreeMap<Command, Option<String>>) -> Self {
        // Honor existing assignments made before the view toggle was introduced.
        if saved
            .values()
            .any(|key| key.as_deref() == Some(TOGGLE_VIEW_KEY))
        {
            saved.entry(Command::WorkspaceView).or_insert(None);
        }
        Self(saved, None)
    }
}

const PLUS_ALIASES: [&str; 2] = ["cmd-=", "cmd-shift-="];
const RESERVED: [&str; 11] = [
    "cmd-h",
    "cmd-q",
    "cmd-z",
    "cmd-shift-z",
    "cmd-x",
    "cmd-c",
    "cmd-v",
    "cmd-shift-v",
    "cmd-a",
    "escape",
    "cmd-w",
];

impl Bindings {
    pub fn enable(&mut self, spec: crate::integration::ReviewCommand) {
        if self
            .0
            .iter()
            .any(|(cmd, key)| *cmd != Command::External && key.as_deref() == Some(spec.shortcut))
        {
            self.0.entry(Command::External).or_insert(None);
        }
        self.1 = Some(spec);
    }

    pub fn commands(&self) -> impl Iterator<Item = Command> + '_ {
        Command::ALL
            .into_iter()
            .filter(|&cmd| cmd != Command::External || self.1.is_some())
    }
    pub fn label(&self, command: Command) -> &'static str {
        command.spec(self.1).0
    }
    fn key(&self, cmd: Command) -> Option<&str> {
        self.0
            .get(&cmd)
            .map(Option::as_deref)
            .unwrap_or_else(|| cmd.spec(self.1).1)
    }
    fn keys(&self, cmd: Command) -> impl Iterator<Item = &str> {
        let key = self.key(cmd);
        key.into_iter().chain(
            PLUS_ALIASES
                .into_iter()
                .filter(move |_| cmd == Command::Larger && key == Some("cmd-+")),
        )
    }
    pub fn keycaps(&self, cmd: Command) -> Vec<String> {
        let Some(stroke) = self.key(cmd).and_then(|key| Keystroke::parse(key).ok()) else {
            return Vec::new();
        };
        let mods = stroke.modifiers;
        let mut keys: Vec<_> = [
            (mods.control, "⌃"),
            (mods.alt, "⌥"),
            (mods.shift, "⇧"),
            (mods.platform, "⌘"),
        ]
        .into_iter()
        .filter(|(on, _)| *on)
        .map(|(_, key)| key.to_owned())
        .collect();
        keys.push(match stroke.key.as_str() {
            "up" => "↑".into(),
            "down" => "↓".into(),
            "left" => "←".into(),
            "right" => "→".into(),
            "enter" => "↩".into(),
            "tab" => "⇥".into(),
            "space" => "Space".into(),
            key => key.to_uppercase(),
        });
        keys
    }
    pub fn hint(&self, cmd: Command) -> String {
        self.keycaps(cmd).concat()
    }
    pub fn caption(&self, cmd: Command, title: &str) -> String {
        let hint = self.hint(cmd);
        if hint.is_empty() {
            title.into()
        } else {
            format!("{title} ({hint})")
        }
    }
    fn assign(&mut self, cmd: Command, stroke: &Keystroke) -> Result<(), String> {
        let key = stroke.unparse();
        if !(stroke.modifiers.platform
            || stroke.modifiers.control
            || stroke.modifiers.alt
            || stroke
                .key
                .strip_prefix('f')
                .is_some_and(|n| n.parse::<u8>().is_ok()))
        {
            return Err("Include Command, Control, or Option, or press a function key.".into());
        }
        if RESERVED.contains(&key.as_str()) {
            return Err("That shortcut is reserved for a standard macOS command.".into());
        }
        if FileTabCommand::KEYS
            .iter()
            .any(|(binding, _)| *binding == key)
        {
            return Err("That shortcut is used for file tabs.".into());
        }
        if let Some(other) = self.commands().find(|&other| {
            other != cmd
                && self.keys(other).any(|used| {
                    used == key
                        || (cmd == Command::Larger
                            && key == "cmd-+"
                            && PLUS_ALIASES.contains(&used))
                })
        }) {
            return Err(format!("Already used by {}.", self.label(other)));
        }
        self.0.insert(cmd, Some(key));
        Ok(())
    }
    pub fn install(&self, cx: &mut App) {
        if !cx.has_global::<BaseKeys>() {
            let base = cx.key_bindings().borrow().bindings().cloned().collect();
            cx.set_global(BaseKeys(base));
        }
        let base = cx.global::<BaseKeys>().0.clone();
        cx.clear_key_bindings();
        cx.bind_keys(base);
        let mut bindings = Vec::new();
        for cmd in self.commands() {
            for key in self.keys(cmd) {
                if let Ok(binding) = KeyBinding::load(
                    key,
                    cmd.spec(self.1).2,
                    None,
                    false,
                    None,
                    cx.keyboard_mapper().as_ref(),
                ) {
                    bindings.push(binding);
                }
            }
        }
        cx.bind_keys(bindings);
        cx.bind_keys([
            KeyBinding::new(
                "tab",
                ColorPickerTab(TabDirection::Forward),
                Some("ColorPicker"),
            ),
            KeyBinding::new(
                "shift-tab",
                ColorPickerTab(TabDirection::Backward),
                Some("ColorPicker"),
            ),
        ]);
        for context in ["FileView > TabStrip", "GroupTabs > TabStrip"] {
            cx.bind_keys([
                KeyBinding::new(
                    "left",
                    FileTabCommand::Adjacent(TabDirection::Backward),
                    Some(context),
                ),
                KeyBinding::new(
                    "right",
                    FileTabCommand::Adjacent(TabDirection::Forward),
                    Some(context),
                ),
            ]);
        }
        cx.bind_keys(
            FileTabCommand::KEYS
                .iter()
                .map(|&(key, action)| KeyBinding::new(key, action, Some("FileView"))),
        );
        cx.bind_keys(
            FileTabCommand::KEYS
                .iter()
                .filter(|(_, cmd)| !matches!(cmd, FileTabCommand::Close | FileTabCommand::Reopen))
                .map(|&(key, action)| KeyBinding::new(key, action, Some("GroupTabs"))),
        );
        let external = self
            .commands()
            .find(|&cmd| cmd == Command::External)
            .map(|cmd| self.label(cmd));
        crate::menus::set_menus(cx, external);
    }
}

struct BaseKeys(Vec<KeyBinding>);
impl Global for BaseKeys {}

pub struct ShortcutPanel {
    pub focus: FocusHandle,
    pub rows: Vec<FocusHandle>,
    pub commands: Vec<Command>,
    return_focus: Option<FocusHandle>,
    pub capture: Option<Command>,
    pub error: String,
    pub scroll: ScrollHandle,
    pub edge: crate::motion::ScrollEdge,
}

struct ConfirmationFocus<'a> {
    confirm: &'a FocusHandle,
    cancel: &'a FocusHandle,
}

impl ConfirmationFocus<'_> {
    fn handle_tab(&self, stroke: &Keystroke, w: &mut Window) -> bool {
        if stroke.key != "tab" || !stroke.modifiers.is_subset_of(&Modifiers::shift()) {
            return false;
        }
        // Both Tab directions cycle between the only two actions.
        w.focus(if self.cancel.is_focused(w) {
            self.confirm
        } else {
            self.cancel
        });
        true
    }
}

impl Viewer {
    // Bound actions (including Tab) can run before a view receives key down.
    pub(crate) fn observe_keyboard(w: &Window, cx: &mut Context<Self>) -> Subscription {
        let owner = cx.weak_entity();
        let window = w.window_handle().window_id();
        cx.intercept_keystrokes(move |event, w, cx| {
            if w.window_handle().window_id() != window {
                return;
            }
            let _ = owner.update(cx, |viewer, cx| {
                viewer.set_focus_visible(true, cx);
                let stroke = &event.keystroke;
                // A fresh press supersedes an unobserved release (e.g. after blur).
                viewer.popup_keys.take(stroke);
                let handled = if let Some(dialog) = viewer.confirmation_focus() {
                    dialog.handle_tab(stroke, w)
                } else if viewer.shortcut_panel.is_some() {
                    viewer.shortcut_panel_key(stroke, w, cx)
                } else {
                    viewer.tab_out_of_menu(stroke, w, cx)
                };
                if handled {
                    w.prevent_default();
                    cx.stop_propagation();
                }
            });
        })
    }

    fn confirmation_focus(&self) -> Option<ConfirmationFocus<'_>> {
        if self.editor_warning.is_some() {
            Some(ConfirmationFocus {
                confirm: &self.editor_confirm_focus,
                cancel: &self.editor_cancel_focus,
            })
        } else if matches!(
            self.group_dialog.as_deref(),
            Some(GroupDialog::Close { .. })
        ) {
            Some(ConfirmationFocus {
                confirm: &self.group_confirm_focus,
                cancel: &self.group_cancel_focus,
            })
        } else {
            None
        }
    }

    fn tab_out_of_menu(
        &mut self,
        stroke: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if stroke.key != "tab" || !stroke.modifiers.is_subset_of(&Modifiers::shift()) {
            return false;
        }
        // Restore the menu's anchor before traversing the window's tab stops.
        if self.diff_menu.is_some() {
            self.dismiss_diff_menu(w, cx);
        } else if self.settings_menu.is_some() {
            self.dismiss_settings_menu(w, cx);
        } else if self
            .picker
            .as_ref()
            .is_some_and(|p| p.kind.segment().is_some())
        {
            self.dismiss_picker(w, cx);
        } else if self.counts_open {
            self.counts_open = false;
            cx.notify();
        } else {
            return false;
        }
        if stroke.modifiers.shift {
            w.focus_prev();
        } else {
            w.focus_next();
        }
        true
    }

    pub fn open_shortcuts(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_diff_menu(w, cx);
        self.dismiss_settings_menu(w, cx);
        if let Some(panel) = &self.shortcut_panel {
            if !panel.focus.contains_focused(w, cx) {
                w.focus(&panel.rows[0]);
            }
            return;
        }
        self.dismiss_picker(w, cx);
        if let Some(setting) = self.commit_swatches() {
            w.focus(&self.color_pickers[setting as usize].focus);
        }
        let return_focus = w.focused(cx);
        let focus = cx.focus_handle();
        let commands: Vec<_> = self.state.shortcuts.commands().collect();
        let rows: Vec<_> = commands
            .iter()
            .map(|_| cx.focus_handle().tab_stop(true))
            .collect();
        self.set_focus_visible(true, cx);
        w.focus(&rows[0]);
        self.shortcut_panel = Some(ShortcutPanel {
            focus,
            return_focus,
            rows,
            commands,
            capture: None,
            error: String::new(),
            scroll: ScrollHandle::new(),
            edge: Default::default(),
        });
        cx.notify();
    }

    fn shortcut_panel_key(
        &mut self,
        stroke: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(panel) = self.shortcut_panel.as_ref() else {
            return false;
        };
        if panel.capture.is_some() || stroke.key == "escape" {
            self.record_shortcut(stroke, w, cx);
            return true;
        }
        if stroke.modifiers != Modifiers::default() {
            return false;
        }
        let current = panel
            .rows
            .iter()
            .position(|row| row.contains_focused(w, cx));
        match stroke.key.as_str() {
            "up" | "down" => {
                let last = panel.rows.len() - 1;
                let index = match (current, stroke.key.as_str()) {
                    (Some(i), "up") => i.saturating_sub(1),
                    (Some(i), _) => (i + 1).min(last),
                    (None, "up") => last,
                    _ => 0,
                };
                w.focus(&panel.rows[index]);
                panel.scroll.scroll_to_item(index);
                cx.notify();
                true
            }
            "enter" => {
                let Some(index) = current.filter(|&i| panel.rows[i].is_focused(w)) else {
                    return false;
                };
                self.capture_shortcut(panel.commands[index], cx);
                true
            }
            _ => false,
        }
    }

    pub fn close_shortcuts(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(panel) = self.shortcut_panel.take() {
            w.focus(panel.return_focus.as_ref().unwrap_or(&self.focus));
            cx.notify();
        }
    }

    pub fn capture_shortcut(&mut self, command: Command, cx: &mut Context<Self>) {
        if let Some(panel) = &mut self.shortcut_panel {
            panel.capture = Some(command);
            panel.error.clear();
            cx.notify();
        }
    }

    pub fn clear_shortcut(&mut self, command: Command, cx: &mut Context<Self>) {
        let mut bindings = self.state.shortcuts.clone();
        bindings.0.insert(command, None);
        self.apply_shortcuts(bindings, cx);
    }

    pub fn apply_shortcuts(&mut self, mut bindings: Bindings, cx: &mut Context<Self>) {
        if let Some(i) = &self.integration {
            bindings.enable(i.ui.command());
        }
        bindings.install(cx);
        self.state.shortcuts = bindings;
        self.save();
        if let Some(panel) = &mut self.shortcut_panel {
            panel.capture = None;
            panel.error.clear();
        }
        cx.notify();
    }

    fn record_shortcut(&mut self, stroke: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.shortcut_panel else {
            return;
        };
        if stroke.key == "escape" {
            if panel.capture.take().is_some() {
                panel.error.clear();
                cx.notify();
            } else {
                self.close_shortcuts(w, cx);
            }
            return;
        }
        let Some(cmd) = panel.capture else { return };
        let key = stroke.unparse();
        let fixed = cx
            .global::<BaseKeys>()
            .0
            .iter()
            .any(|b| b.keystrokes().len() == 1 && b.keystrokes()[0].unparse() == key);
        if fixed && cmd.spec(self.state.shortcuts.1).1 != Some(key.as_str()) {
            panel.error = "That shortcut is used by a standard editing command.".into();
            cx.notify();
            return;
        }
        let mut bindings = self.state.shortcuts.clone();
        match bindings.assign(cmd, stroke) {
            Ok(()) => self.apply_shortcuts(bindings, cx),
            Err(message) => {
                panel.error = message;
                cx.notify();
            }
        }
    }
}
