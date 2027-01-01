//! A checkout's last successful view. Keep this independent of review retention
//! and never persist temporary object IDs, document buffers or provider secrets.
use super::*;
use crate::{
    git::{ReviewRemote, RevisionPins},
    integration::Target,
};
use rusqlite::{Connection, OptionalExtension};
use std::ffi::OsString;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Comparison {
    Git {
        source: String,
        target: String,
        pins: RevisionPins,
        // A branch retained after leaving a review may have no local tracking ref.
        #[serde(default, skip_serializing_if = "ReviewRemote::is_empty")]
        remote: Box<ReviewRemote>,
    },
    MergeRequest {
        provider: String,
        target: Target,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct View {
    #[serde(default)]
    pub group_scope: Option<crate::groups::Scope>,
    pub group: usize,
    pub files: bool,
    pub tabs: Vec<OsString>,
    pub active: Option<usize>,
    pub preview: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Workspace {
    pub comparison: Comparison,
    pub view: View,
}

impl Workspace {
    pub(super) fn read(db: &Connection, root: &Path) -> Result<Option<Self>> {
        // Existing profiles and restored backups may predate workspace saving.
        // Query sqlite_schema so a long-lived reader sees a table created by
        // the background writer after the reader cached the previous schema.
        let exists: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='workspaces')",
            [],
            |r| r.get(0),
        )?;
        if !exists {
            return Ok(None);
        }
        let row = db
            .query_row(
                "SELECT version, body FROM workspaces WHERE checkout=?",
                [path_key(root)],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()?;
        let Some((version, body)) = row else {
            return Ok(None);
        };
        anyhow::ensure!(version == 1, "Unsupported workspace version {version}");
        let workspace: Self = serde_json::from_str(&body).context("Cannot read saved workspace")?;
        Ok(Some(workspace))
    }

    pub(super) fn save(&self, root: &Path, db: &mut Connection, profile: &str) -> Result<bool> {
        let body = serde_json::to_string(self)?;
        let tx = database::write_transaction(db, profile)?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS workspaces(
            checkout TEXT PRIMARY KEY, version INTEGER NOT NULL, body TEXT NOT NULL
        )",
        )?;
        let changed = tx.execute(
            "INSERT INTO workspaces(checkout,version,body) VALUES(?,1,?)
             ON CONFLICT(checkout) DO UPDATE SET body=excluded.body
             WHERE workspaces.version=1 AND workspaces.body<>excluded.body",
            rusqlite::params![path_key(root), body],
        )?;
        if changed == 0 {
            anyhow::ensure!(Self::read(&tx, root)?.is_some(), "Workspace unavailable");
        }
        tx.commit()?;
        Ok(changed != 0)
    }
}
