use super::{Instant, LoadTrigger, Results, Slide, Viewer};
use crate::{blame::SelectedLine, snapshot::Selection};

const SLIDE_DISTANCE: f32 = 30.;
const FADE_THROUGH_THRESHOLD: f32 = 0.35;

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
    notice: Option<gpui::SharedString>,
}

pub(crate) struct WorkspaceTransition {
    slide: Slide,
    fade_at: f32,
    outgoing: Option<Outgoing>,
}

impl Default for WorkspaceTransition {
    fn default() -> Self {
        Self {
            slide: Slide::panel(false),
            fade_at: FADE_THROUGH_THRESHOLD,
            outgoing: None,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct WorkspaceFrame {
    pub active: WorkspaceMode,
    pub progress: Option<f32>,
    fade_at: f32,
}

impl WorkspaceFrame {
    // Both progress and the fade-through point run from Diff (0) to File (1).
    pub fn placement(self, mode: WorkspaceMode) -> (f32, f32) {
        let p = self
            .progress
            .unwrap_or(if self.active == WorkspaceMode::File {
                1.
            } else {
                0.
            });
        match mode {
            WorkspaceMode::Diff => (
                -SLIDE_DISTANCE * p,
                (self.fade_at - p).max(0.) / self.fade_at,
            ),
            WorkspaceMode::File => (
                SLIDE_DISTANCE * (1. - p),
                (p - self.fade_at).max(0.) / (1. - self.fade_at),
            ),
        }
    }
}

impl WorkspaceTransition {
    #[cfg(test)]
    pub fn has_outgoing(&self) -> bool {
        self.outgoing.is_some()
    }

    fn start(&mut self, files: bool, outgoing: Outgoing, now: Instant) {
        // A reversal must retrace the same fade or both opacities can jump.
        if !self.slide.moving_at(now) {
            self.fade_at = if files {
                FADE_THROUGH_THRESHOLD
            } else {
                1. - FADE_THROUGH_THRESHOLD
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
            fade_at: self.fade_at,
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
                notice: self.definition_notice.as_ref().map(|n| n.message.clone()),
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

    pub(crate) fn attribution(
        &self,
        mode: WorkspaceMode,
    ) -> (Option<&SelectedLine>, Option<&gpui::SharedString>) {
        if mode != self.mode()
            && let Some(saved) = &self.workspace.outgoing
        {
            return (saved.blame.as_ref(), saved.notice.as_ref());
        }
        (
            self.blame.as_ref(),
            self.definition_notice.as_ref().map(|n| &n.message),
        )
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
    fn workspace_slide_fades_through_at_35_percent_of_eased_progress_in_both_directions() {
        let mut motion = WorkspaceTransition::default();
        let mut start = Instant::now();
        assert!(motion.frame(start).progress.is_none());
        for (incoming, offset, fade_at) in [(File, 30., 0.35), (Diff, -30., 0.65)] {
            let outgoing = incoming.other();
            let at = |ms| start + Duration::from_millis(ms);
            motion.start(incoming == File, Default::default(), start);
            let initial = motion.frame(start);
            assert_eq!(initial.placement(outgoing), (0., 1.));
            assert_eq!(initial.placement(incoming), (offset, 0.));

            let early = motion.frame(at(27));
            assert_placement(
                early.placement(outgoing),
                (-offset * 0.0302, 1. - 0.0302 / 0.35),
            );
            assert_eq!(early.placement(incoming).1, 0.);
            let handoff = WorkspaceFrame {
                progress: Some(fade_at),
                ..initial
            };
            assert_eq!(handoff.placement(outgoing).1, 0.);
            assert_eq!(handoff.placement(incoming).1, 0.);

            for (ms, eased) in [(75, 0.4), (225, 0.9506)] {
                let frame = motion.frame(at(ms));
                assert_placement(frame.placement(outgoing), (-offset * eased, 0.));
                assert_placement(
                    frame.placement(incoming),
                    (offset * (1. - eased), (eased - 0.35) / 0.65),
                );
            }
            assert!(motion.frame(at(449)).progress.is_some());
            start = at(450);
            assert_eq!(motion.frame(start).placement(incoming), (0., 1.));
            assert!(!motion.has_outgoing());
        }
    }

    #[test]
    fn workspace_slide_reversals_preserve_position_and_opacity_on_either_side_of_the_fade() {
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
