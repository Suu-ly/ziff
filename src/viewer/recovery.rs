use super::*;
use crate::store::{LoadFailure, Recovery, RecoveryAction};
use std::path::Path;

pub(super) fn session(
    loaded: Result<State, LoadFailure>,
    dir: &Path,
    integration: Option<&Integration>,
) -> (State, Option<Recovery>) {
    match loaded {
        Ok(state) => (state, None),
        Err(failure) => {
            let (state, recovery) = failure.prepare(dir, integration.map(|i| i.provider.as_ref()));
            (state, Some(recovery))
        }
    }
}

impl Viewer {
    pub(crate) fn can_save(&self) -> bool {
        self.recovery.is_none()
    }

    pub(crate) fn show_recovery(&mut self) {
        self.toasts.set_recovery(self.recovery.as_ref().map(|r| {
            format!(
                "Ziff couldn’t load all saved settings, notes, or review progress. You can browse, but local saving is disabled.\n{}\n{}",
                r.path.display(), r.diagnostic
            ).into()
        }));
    }

    pub(crate) fn reveal_profile(&self, id: usize, cx: &App) {
        if self.toasts.active_recovery(id)
            && let Some(r) = &self.recovery
        {
            cx.reveal_path(&r.path);
        }
    }

    pub(crate) fn recover_profile(&mut self, id: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &self.recovery else { return };
        if self.recovery_prompt || !self.toasts.active_recovery(id) {
            return;
        }
        let title = match r.action {
            RecoveryAction::Repair => "Repair review.json?",
            RecoveryAction::StartFresh => "Start with a fresh profile?",
            RecoveryAction::Retry => return self.retry_profile(w, cx),
        };
        self.recovery_prompt = true;
        let answer = w.prompt(
            PromptLevel::Warning,
            title,
            Some(&r.preview()),
            &[
                PromptButton::ok(r.action.label()),
                PromptButton::cancel("Cancel"),
            ],
            cx,
        );
        cx.spawn_in(w, async move |view, cx| {
            let approved = matches!(answer.await, Ok(0));
            let _ = cx.update(|w, cx| {
                view.update(cx, |v, cx| {
                    v.recovery_prompt = false;
                    if approved && v.toasts.active_recovery(id) {
                        v.publish_profile(w, cx);
                    }
                })
            });
        })
        .detach();
    }

    fn publish_profile(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &mut self.recovery else { return };
        let fresh = (r.action == RecoveryAction::StartFresh).then(|| State {
            repo: self.state.repo.clone(),
            ..State::default()
        });
        match r.publish(fresh.as_ref().unwrap_or(&self.state), &self.data_dir) {
            Ok(backup) => {
                self.recovery = None;
                self.saved_repo.clone_from(&self.state.repo);
                if let Some(state) = fresh {
                    self.apply_profile(state, w, cx);
                } else {
                    self.load_groups(cx);
                }
                self.success(
                    format!(
                        "Local saving restored. Backup saved to {}",
                        backup.display()
                    ),
                    cx,
                );
            }
            Err(e) => {
                r.action = RecoveryAction::Retry;
                r.diagnostic = format!("Could not save the new profile. {e:#}");
            }
        }
        self.show_recovery();
        cx.notify();
    }

    fn retry_profile(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.incoming.is_some() || self.review_load.is_some() {
            self.warn("Wait for the comparison to finish loading, then retry.", cx);
            return;
        }
        let integration = self.integration.as_ref();
        let loaded = match &self.profile_root {
            Some(root) => {
                crate::store::load_profile(root, integration.map(|i| i.provider.as_ref())).1
            }
            None => State::load(&self.data_dir),
        };
        let (state, recovery) = session(loaded, &self.data_dir, integration);
        self.recovery = recovery;
        self.show_recovery();
        // A failed read supplies no replacement for the data already being browsed.
        if self
            .recovery
            .as_ref()
            .is_none_or(|r| r.action != RecoveryAction::Retry)
        {
            self.apply_profile(state, w, cx);
        }
        if self.can_save() {
            self.success("Local saving restored.", cx);
        }
        cx.notify();
    }

    fn apply_profile(&mut self, mut state: State, w: &mut Window, cx: &mut Context<Self>) {
        self.filter_save.take();
        self.saved_repo.clone_from(&state.repo);
        if !self.state.repo.as_os_str().is_empty() {
            state.repo.clone_from(&self.state.repo);
        }
        if let Some(i) = &self.integration {
            state.shortcuts.enable(i.ui.command());
        }
        state.shortcuts.install(cx);
        if !self.code_fonts.contains(&state.code_font.as_str()) {
            state.code_font = crate::fonts::DEFAULT_CODE.into();
        }
        self.set_field(self.ui.include.clone(), state.include.clone(), w, cx);
        self.set_field(self.ui.exclude.clone(), state.exclude.clone(), w, cx);
        self.filter_error = startup_filter(&mut state);
        self.animation_switches = crate::store::Animation::ALL
            .map(|kind| Slide::switch(*state.animations.preference(kind)));
        self.whitespace_slide = Slide::switch(state.show_whitespace);
        self.signs_slide = Slide::switch(state.show_line_signs);
        self.folder_counts_slide = Slide::switch(state.show_folder_line_counts);
        self.recent_tabs_slide = Slide::switch(state.cycle_recent_tabs);
        self.reviewed_slide = Slide::switch(state.show_reviewed);
        self.preset_slides = state.presets.map(|hidden| Slide::switch(!hidden));
        self.state = state;
        self.set_theme(w, cx);
        self.copied.clear();
        self.reset_note_layout();
        self.anchors();
        self.reviewed = self.state.reviewed.matching(&self.review);
        self.load_groups(cx);
        self.apply_zoom(w, cx);
        self.refilter(cx);
        if self.review.head.is_empty()
            && !self.state.repo.as_os_str().is_empty()
            && self.pending.is_none()
        {
            self.reload(String::new(), String::new(), cx);
        }
    }
}
