use crate::{menus::*, viewer::Viewer};
use gpui::{prelude::*, *};
use gpui_component::input::{self, InputState, Rope};
use std::rc::Rc;

/// GPUI Component performs the edits and groups undo steps. Remember its observed
/// text revisions so the native menu reflects the boundaries of those groups.
pub struct FieldEdits {
    revisions: Vec<Rope>,
    position: usize,
    replay: Option<Rc<HistoryStep>>,
    selected: bool,
    can_delete: bool,
}

#[derive(Clone, Copy)]
enum HistoryStep {
    Undo,
    Redo,
}

impl FieldEdits {
    pub fn new(value: &Rope) -> Self {
        Self {
            revisions: vec![value.clone()],
            position: 0,
            replay: None,
            selected: false,
            can_delete: false,
        }
    }
    fn changed(&mut self, value: &Rope) -> Option<Rope> {
        if &self.revisions[self.position] == value {
            return None;
        }
        match self.replay.take().as_deref() {
            Some(HistoryStep::Undo) => {
                self.position = self.revisions[..self.position]
                    .iter()
                    .rposition(|r| r == value)
                    .unwrap_or(0);
            }
            Some(HistoryStep::Redo) => {
                self.position += self.revisions[self.position + 1..]
                    .iter()
                    .position(|r| r == value)
                    .map_or(self.revisions.len() - 1 - self.position, |i| i + 1);
            }
            None => {
                self.revisions.truncate(self.position + 1);
                self.revisions.push(value.clone());
                // Match the input component's maximum undo history.
                if self.revisions.len() > 1001 {
                    self.revisions.remove(0);
                }
                self.position = self.revisions.len() - 1;
            }
        }
        // A reused field can still have a native undo group from its previous
        // draft. Keep replay within the current editing session.
        (&self.revisions[self.position] != value).then(|| self.revisions[self.position].clone())
    }
    pub fn observe(&mut self, input: &Entity<InputState>, w: &mut Window, cx: &mut App) -> bool {
        let previous = self.availability();
        if let Some(boundary) = self.changed(input.read(cx).text()) {
            input.update(cx, |s, cx| s.set_value(boundary.to_string(), w, cx));
        }
        self.selected = input.update(cx, |s, cx| {
            s.selected_text_range(false, w, cx)
                .is_some_and(|r| !r.range.is_empty())
        });
        let field = input.read(cx);
        self.can_delete = self.selected || field.cursor() < field.text().len();
        previous != self.availability()
    }
    fn availability(&self) -> Availability {
        Availability {
            undo: self.position > 0,
            redo: self.position + 1 < self.revisions.len(),
            selected: self.selected,
            delete: self.can_delete,
            text: self.revisions[self.position].len() > 0,
        }
    }
}

#[derive(Default, PartialEq)]
struct Availability {
    undo: bool,
    redo: bool,
    selected: bool,
    delete: bool,
    text: bool,
}

impl Viewer {
    pub fn set_field(
        &mut self,
        field: Entity<InputState>,
        text: impl Into<SharedString>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        field.update(cx, |s, cx| s.set_value(text, w, cx));
        self.field_edits
            .insert(field.entity_id(), FieldEdits::new(field.read(cx).text()));
    }
    fn record_replay(&mut self, step: HistoryStep, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = self.focused_field(w, cx).cloned() {
            let Some(edits) = self.field_edits.get_mut(&field.entity_id()) else {
                cx.stop_propagation();
                return;
            };
            let available = edits.availability();
            if !(match step {
                HistoryStep::Undo => available.undo,
                HistoryStep::Redo => available.redo,
            }) {
                cx.stop_propagation();
                return;
            }
            let replay = Rc::new(step);
            edits.replay = Some(replay.clone());
            // The component may undo several keystrokes in one dispatch.
            let view = cx.entity();
            w.defer(cx, move |w, cx| {
                view.update(cx, |v, cx| {
                    // Observation, another replay, or set_field can supersede this step.
                    let Some(edits) = v.field_edits.get_mut(&field.entity_id()).filter(|e| {
                        e.replay
                            .as_ref()
                            .is_some_and(|current| Rc::ptr_eq(current, &replay))
                    }) else {
                        return;
                    };
                    edits.observe(&field, w, cx);
                    edits.replay = None;
                    cx.notify();
                })
            });
        }
        cx.propagate();
    }
    pub fn edit_actions(&self, root: Div, w: &Window, cx: &Context<Self>) -> Div {
        let field = self.focused_field(w, cx);
        let editable = field.is_some_and(|f| f != &self.ui.note || self.can_edit_notes());
        let a = field
            .and_then(|f| self.field_edits.get(&f.entity_id()))
            .map(FieldEdits::availability)
            .unwrap_or_default();
        let code_selected = field.is_none()
            && (self.selected_diff.is_some() || self.selection.is_some_and(|(a, b)| a != b));
        let file = field.is_none()
            && self
                .selectable_file()
                .and_then(|i| self.code_file(i))
                .is_some_and(|file| !file.lines.is_empty());
        let paste = editable && clipboard_has_text(cx);
        root.when(editable, |s| {
            s.capture_action(
                cx.listener(|v, _: &input::Undo, w, cx| v.record_replay(HistoryStep::Undo, w, cx)),
            )
            .capture_action(
                cx.listener(|v, _: &input::Redo, w, cx| v.record_replay(HistoryStep::Redo, w, cx)),
            )
        })
        .when(editable && a.undo, |s| {
            s.on_action(|_: &MenuUndo, w, cx| w.dispatch_action(Box::new(input::Undo), cx))
        })
        .when(editable && a.redo, |s| {
            s.on_action(|_: &MenuRedo, w, cx| w.dispatch_action(Box::new(input::Redo), cx))
        })
        .when(editable && a.selected, |s| {
            s.on_action(|_: &MenuCut, w, cx| w.dispatch_action(Box::new(input::Cut), cx))
        })
        .when(code_selected || a.selected, |s| {
            s.on_action(|_: &MenuCopy, w, cx| w.dispatch_action(Box::new(input::Copy), cx))
        })
        .when(paste, |s| {
            s.on_action(|_: &MenuPaste, w, cx| w.dispatch_action(Box::new(input::Paste), cx))
                .on_action(|_: &PastePlain, w, cx| w.dispatch_action(Box::new(input::Paste), cx))
        })
        .when(editable && a.delete, |s| {
            s.on_action(|_: &MenuDelete, w, cx| w.dispatch_action(Box::new(input::Delete), cx))
        })
        .when(a.text || file, |s| {
            s.on_action(|_: &MenuSelectAll, w, cx| {
                w.dispatch_action(Box::new(input::SelectAll), cx)
            })
        })
    }
}

// Query the pasteboard's advertised types without reading the user's clipboard.
#[cfg(not(any(test, feature = "test-support")))]
fn clipboard_has_text(_: &App) -> bool {
    use objc2::rc::Retained;
    use objc2_app_kit::{NSPasteboard, NSPasteboardType};
    // The plain text type GPUI 0.2.2 reads on macOS.
    thread_local! {
        static TEXT: Retained<NSPasteboardType> = NSPasteboardType::from_str("public.utf8-plain-text");
    }
    NSPasteboard::generalPasteboard()
        .types()
        .is_some_and(|types| TEXT.with(|text| types.containsObject(text)))
}
#[cfg(any(test, feature = "test-support"))]
fn clipboard_has_text(cx: &App) -> bool {
    cx.read_from_clipboard()
        .and_then(|item| item.text())
        .is_some()
}
