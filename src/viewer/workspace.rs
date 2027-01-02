use super::{Instant, LoadTrigger, Results, Slide, Viewer};
use crate::{blame::SelectedLine, snapshot::Selection};

const SLIDE_DISTANCE: f32 = 30.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WorkspaceMode {
    Diff,
    File,
}

impl WorkspaceMode {
    pub fn other(self) -> Self {
        match self {
            Self::Diff => Self::File,
            Self::File => Self::Diff,
        }
    }
}

// Documents and trees already have independent backing stores. Retain only the
// presentation state that would otherwise be cleared by changing the active view.
#[derive(Default)]
struct Outgoing {
    selection: Selection,
    hits: Results,
    hit: usize,
    blame: Option<SelectedLine>,
}

pub(crate) struct WorkspaceTransition {
    slide: Slide,
    foreground: WorkspaceMode,
    outgoing: Option<Outgoing>,
}

impl Default for WorkspaceTransition {
    fn default() -> Self {
        Self {
            slide: Slide::panel(false),
            foreground: WorkspaceMode::Diff,
            outgoing: None,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct WorkspaceFrame {
    pub active: WorkspaceMode,
    pub progress: Option<f32>,
    pub foreground: WorkspaceMode,
}

impl WorkspaceFrame {
    // Progress always runs from Diff (0) to File (1). Only the surface
    // that started on top fades, even if the user reverses mid-slide.
    pub fn placement(self, mode: WorkspaceMode) -> (f32, f32) {
        let Some(p) = self.progress else {
            return (0., if mode == self.active { 1. } else { 0. });
        };
        let (offset, opacity) = match mode {
            WorkspaceMode::Diff => (-SLIDE_DISTANCE * p, 1. - p),
            WorkspaceMode::File => (SLIDE_DISTANCE * (1. - p), p),
        };
        (offset, if mode == self.foreground { opacity } else { 1. })
    }
}

impl WorkspaceTransition {
    pub(crate) fn is_fading(&self, mode: WorkspaceMode) -> bool {
        self.outgoing.is_some() && self.foreground == mode
    }

    #[cfg(test)]
    pub fn has_outgoing(&self) -> bool {
        self.outgoing.is_some()
    }

    fn start(&mut self, files: bool, outgoing: Outgoing, now: Instant) {
        if !self.slide.moving_at(now) {
            self.foreground = if files {
                WorkspaceMode::Diff
            } else {
                WorkspaceMode::File
            };
        }
        self.outgoing = Some(outgoing);
        self.slide.set_at(files, now);
    }

    pub(super) fn reset(&mut self, active: WorkspaceMode) {
        self.slide = Slide::panel(active == WorkspaceMode::File);
        self.outgoing = None;
    }

    pub fn frame(&mut self, now: Instant) -> WorkspaceFrame {
        let active = if self.slide.is_open() {
            WorkspaceMode::File
        } else {
            WorkspaceMode::Diff
        };
        let progress = if self.outgoing.is_some() && self.slide.moving_at(now) {
            Some(self.slide.value_at(now) as f32)
        } else {
            self.outgoing = None;
            None
        };
        WorkspaceFrame {
            active,
            progress,
            foreground: self.foreground,
        }
    }
}

// Mouse listeners live on GPUI's last painted frame. A row number only
// identifies content within the document and layout that produced it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct DocumentTarget {
    mode: WorkspaceMode,
    activation: u64,
    layout: u64,
    tab: Option<(crate::snapshot::TabId, u64)>,
}

impl DocumentTarget {
    pub(crate) fn workspace_current(self, view: &Viewer) -> bool {
        self.mode == view.mode()
            && self.activation == view.workspace_activation
            && !view.is_loading(LoadTrigger::Repository)
    }

    pub(crate) fn current(self, view: &Viewer) -> bool {
        self == view.document_target(view.mode())
            && !view.is_loading(LoadTrigger::Repository)
            && (self.mode == WorkspaceMode::File || view.incoming.is_none())
    }

    pub(crate) fn file(self, view: &Viewer, file: usize) -> Option<&crate::git::File> {
        if !self.current(view) {
            return None;
        }
        view.code_file(file)
    }

    pub(crate) fn line(self, view: &Viewer, pos: crate::store::Pos) -> Option<&crate::git::Line> {
        let line = self.file(view, pos.file)?.lines.get(pos.line)?;
        pos.side.number(line)?;
        Some(line)
    }
}

impl Viewer {
    pub(crate) fn document_target(&self, mode: WorkspaceMode) -> DocumentTarget {
        DocumentTarget {
            mode,
            activation: self.workspace_activation,
            layout: self.document_layout,
            tab: match mode {
                WorkspaceMode::File => self.files.tab().map(|t| (t.id, self.files.generation)),
                WorkspaceMode::Diff => None,
            },
        }
    }

    pub(super) fn invalidate_document(&mut self) {
        self.document_layout += 1;
        self.header_press = None;
        self.selection_drag = None;
        self.selection_point.set(None);
    }

    pub(crate) fn mode(&self) -> WorkspaceMode {
        if self.files.enabled {
            WorkspaceMode::File
        } else {
            WorkspaceMode::Diff
        }
    }

    pub(super) fn begin_view_transition(&mut self, files: bool, now: Instant) {
        if !self.state.animations.workspace {
            self.workspace.reset(if files {
                WorkspaceMode::File
            } else {
                WorkspaceMode::Diff
            });
            self.blame = None;
            return;
        }
        self.workspace.start(
            files,
            Outgoing {
                selection: Selection {
                    range: self.selection,
                    whole: self.selected_diff,
                },
                hits: std::mem::take(&mut self.hits),
                hit: self.hit,
                blame: self.blame.take(),
            },
            now,
        );
    }

    pub(crate) fn row_highlights(&self, mode: WorkspaceMode) -> (Selection, &Results, usize) {
        if mode != self.mode()
            && let Some(saved) = &self.workspace.outgoing
        {
            return (saved.selection, &saved.hits, saved.hit);
        }
        (
            Selection {
                range: self.selection,
                whole: self.selected_diff,
            },
            &self.hits,
            self.hit,
        )
    }

    pub(crate) fn attribution(&self, mode: WorkspaceMode) -> Option<&SelectedLine> {
        if mode != self.mode()
            && let Some(saved) = &self.workspace.outgoing
        {
            return saved.blame.as_ref();
        }
        self.blame.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::{Instant, WorkspaceFrame, WorkspaceMode::*, WorkspaceTransition};
    use std::time::Duration;

    fn assert_placement(actual: (f32, f32), expected: (f32, f32)) {
        assert!(
            (actual.0 - expected.0).abs() < 0.001 && (actual.1 - expected.1).abs() < 0.0001,
            "expected {expected:?}, got {actual:?}"
        );
    }

    #[test]
    fn workspace_slide_reveals_an_opaque_destination_in_both_directions() {
        let mut motion = WorkspaceTransition::default();
        let mut start = Instant::now();
        assert!(motion.frame(start).progress.is_none());
        for (incoming, offset, old_handoff) in [(File, 30., 0.35), (Diff, -30., 0.65)] {
            let outgoing = incoming.other();
            let at = |ms| start + Duration::from_millis(ms);
            motion.start(incoming == File, Default::default(), start);
            let initial = motion.frame(start);
            assert_eq!(initial.placement(outgoing), (0., 1.));
            assert_eq!(initial.foreground, outgoing);
            assert_eq!(initial.placement(incoming), (offset, 1.));

            let handoff = WorkspaceFrame {
                progress: Some(old_handoff),
                ..initial
            };
            assert_placement(handoff.placement(outgoing), (-offset * 0.35, 0.65));
            assert_placement(handoff.placement(incoming), (offset * 0.65, 1.));

            for (ms, eased) in [(27, 0.0302), (75, 0.4), (225, 0.9506)] {
                let frame = motion.frame(at(ms));
                assert_placement(frame.placement(outgoing), (-offset * eased, 1. - eased));
                assert_placement(frame.placement(incoming), (offset * (1. - eased), 1.));
            }
            assert!(motion.frame(at(449)).progress.is_some());
            start = at(450);
            assert_eq!(motion.frame(start).placement(incoming), (0., 1.));
            assert!(!motion.has_outgoing());
        }
    }

    #[test]
    fn workspace_slide_reversals_preserve_stacking_position_and_opacity() {
        let mut motion = WorkspaceTransition::default();
        let start = Instant::now();
        for incoming in [File, Diff] {
            for ms in [60, 75, 225] {
                motion.reset(incoming.other());
                motion.start(incoming == File, Default::default(), start);
                for elapsed in [ms, ms + 10, ms + 20] {
                    let now = start + Duration::from_millis(elapsed);
                    let before = motion.frame(now);
                    motion.start(before.active == Diff, Default::default(), now);
                    let after = motion.frame(now);
                    assert_eq!(after.active, before.active.other());
                    assert_eq!(after.foreground, before.foreground);
                    for mode in [Diff, File] {
                        assert_placement(after.placement(mode), before.placement(mode));
                    }
                }
                let settled = motion.frame(start + Duration::from_secs(1));
                assert_eq!(settled.placement(incoming.other()), (0., 1.));
                assert!(!motion.has_outgoing());
            }
        }
    }
}
