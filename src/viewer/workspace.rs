use super::{Instant, Results, Slide, Viewer};
use crate::{blame::SelectedLine, snapshot::Selection};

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
    notice: bool,
}

pub(crate) struct WorkspaceTransition {
    slide: Slide,
    outgoing: Option<Outgoing>,
}

impl Default for WorkspaceTransition {
    fn default() -> Self {
        Self {
            slide: Slide::short_panel(false),
            outgoing: None,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct WorkspaceFrame {
    pub active: WorkspaceMode,
    pub progress: Option<f32>,
}

impl WorkspaceFrame {
    // Horizontal displacement in layout points and opacity share one clock.
    pub fn placement(self, mode: WorkspaceMode) -> (f32, f32) {
        let p = self
            .progress
            .unwrap_or(if self.active == WorkspaceMode::File {
                1.
            } else {
                0.
            });
        match mode {
            WorkspaceMode::Diff => (-32. * p, 1. - p),
            WorkspaceMode::File => (32. * (1. - p), p),
        }
    }
}

impl WorkspaceTransition {
    #[cfg(test)]
    pub fn has_outgoing(&self) -> bool {
        self.outgoing.is_some()
    }

    fn start(&mut self, files: bool, outgoing: Outgoing, now: Instant) {
        self.outgoing = Some(outgoing);
        self.slide.set_at(files, now);
    }

    pub(super) fn reset(&mut self, active: WorkspaceMode) {
        self.slide = Slide::short_panel(active == WorkspaceMode::File);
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
        WorkspaceFrame { active, progress }
    }
}

impl Viewer {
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
                notice: self.definition_notice.is_some(),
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

    pub(crate) fn attribution(&self, mode: WorkspaceMode) -> (Option<&SelectedLine>, bool) {
        if mode != self.mode()
            && let Some(saved) = &self.workspace.outgoing
        {
            return (saved.blame.as_ref(), saved.notice);
        }
        (self.blame.as_ref(), self.definition_notice.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::{Instant, WorkspaceMode::*, WorkspaceTransition};
    use std::time::Duration;

    #[test]
    fn workspace_slide_uses_the_panel_curve_in_both_directions_and_reverses() {
        let mut motion = WorkspaceTransition::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert!(motion.frame(start).progress.is_none());
        motion.start(true, Default::default(), start);
        assert_eq!(motion.frame(start).placement(File), (32., 0.));
        let mid = motion.frame(at(75));
        assert_eq!(mid.placement(File).1, 0.9506);
        assert_eq!(mid.placement(Diff).0, -32. * 0.9506);
        assert!(motion.frame(at(149)).progress.is_some());
        let arrived = motion.frame(at(150));
        assert_eq!(arrived.placement(File), (0., 1.));
        assert!(!motion.has_outgoing());
        motion.start(false, Default::default(), at(150));
        assert_eq!(motion.frame(at(150)).placement(Diff), (-32., 0.));
        let closing = motion.frame(at(175));
        assert!((closing.placement(File).1 - 0.6).abs() < 0.0001);
        motion.start(true, Default::default(), at(175));
        assert_eq!(motion.frame(at(175)).progress, closing.progress);
        motion.reset(File);
        assert!(!motion.has_outgoing());
        assert_eq!(motion.frame(at(176)).placement(File), (0., 1.));
    }
}
