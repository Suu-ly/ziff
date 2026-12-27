use super::*;
use crate::store::Change;

impl Viewer {
    pub(super) fn persist(&mut self) -> anyhow::Result<()> {
        self.storage.save_preferences(&self.state.preferences)?;
        self.saved_repo.clone_from(&self.state.repo);
        Ok(())
    }

    /// Preference edits, including the delayed filter save, never serialize a review.
    pub fn save(&mut self) {
        if self.storage.has_preferences()
            && let Err(e) = self.persist()
        {
            self.report_error(format!(
                "Could not save preferences. Changes may be lost on quit. {e:#}"
            ));
        }
    }

    pub(crate) fn save_review(&mut self, change: Change) {
        if self.storage.durable()
            && let Err(error) = self.storage.write(&mut self.state, change)
        {
            self.review_failure(error);
        }
    }

    pub(super) fn review_failure(&mut self, error: anyhow::Error) {
        self.storage.offline();
        self.toasts.background_error(&format!(
            "Ziff can’t save reviews. Changes are in memory and may be lost on quit. {error:#}"
        ));
    }
}
