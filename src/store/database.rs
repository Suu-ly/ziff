//! One database per profile. A comparison has a branch identity even when the
//! group tabs belong to a merge request. Keep the two keys separate.
use super::*;
use crate::{
    groups::{Groups, Scope},
    integration::{ImportId, ReviewSession},
};
use anyhow::ensure;
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params,
};
use std::{collections::HashMap, time::Duration};

pub(super) const FILE: &str = "reviews.sqlite";
pub(super) const BACKUP: &str = "reviews.sqlite.bak";
pub(super) const LIFETIME: i64 = 60 * 24 * 3600;
const SCHEMA: &str = "
CREATE TABLE profile(id TEXT NOT NULL, backed_up INTEGER);
CREATE TABLE comparisons(
    id TEXT PRIMARY KEY CHECK(json_valid(id)), active INTEGER NOT NULL,
    refs TEXT CHECK(refs IS NULL OR json_valid(refs)), missing TEXT,
    shared INTEGER NOT NULL DEFAULT 0, pinned INTEGER NOT NULL DEFAULT 0,
    revision INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX by_activity ON comparisons(active);
CREATE TABLE checks(
    comparison TEXT NOT NULL REFERENCES comparisons(id),
    path TEXT NOT NULL, version TEXT NOT NULL CHECK(json_valid(version)), exclusive INTEGER NOT NULL,
    PRIMARY KEY(comparison,path)
) WITHOUT ROWID;
CREATE TABLE notes(
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    comparison TEXT NOT NULL REFERENCES comparisons(id),
    position INTEGER NOT NULL, body TEXT NOT NULL CHECK(json_valid(body)),
    imported TEXT UNIQUE, external_scope TEXT, exclusive INTEGER NOT NULL
);
CREATE INDEX notes_by_comparison ON notes(comparison,position);
CREATE INDEX notes_by_request ON notes(external_scope);
CREATE TABLE deleted_imports(id TEXT PRIMARY KEY CHECK(json_valid(id)), external_scope TEXT NOT NULL);
CREATE INDEX deletions_by_request ON deleted_imports(external_scope);
";
const GROUP_SCHEMA: &str = "
CREATE TABLE file_groups(
    scope TEXT PRIMARY KEY CHECK(json_valid(scope)),
    comparison TEXT REFERENCES comparisons(id),
    local INTEGER NOT NULL,
    body TEXT NOT NULL CHECK(json_valid(body))
);
CREATE INDEX groups_by_comparison ON file_groups(comparison,local);
PRAGMA user_version=2;
";

pub(super) fn key(root: &Path, source: &str, target: &str) -> Result<String> {
    Ok(serde_json::to_string(&Scope::Branches {
        root: root.to_owned(),
        source: source.into(),
        target: target.into(),
        revisions: None,
    })?)
}
fn note_key(n: &Note) -> Result<String> {
    key(&n.repo, &n.source, &n.target)
}
fn external(id: &ImportId) -> Result<String> {
    Ok(serde_json::to_string(&(
        &id.checkout,
        &id.provider,
        &id.target,
    ))?)
}

// Keep the lookup keys used at insertion and snapshot verification identical.
struct NoteKeys {
    comparison: String,
    imported: Option<String>,
    external_scope: Option<String>,
}

impl NoteKeys {
    fn for_note(note: &Note) -> Result<Self> {
        let id = note.origin.as_ref().map(|origin| &origin.id);
        Ok(Self {
            comparison: note_key(note)?,
            imported: id.map(serde_json::to_string).transpose()?,
            external_scope: id.map(external).transpose()?,
        })
    }
}

pub(super) fn connect(path: &Path, readonly: bool) -> Result<Connection> {
    let flags = if readonly {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    } else {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    };
    let conn = Connection::open_with_flags(path, flags)?;
    conn.busy_timeout(Duration::from_millis(100))?;
    conn.execute_batch("PRAGMA foreign_keys=ON;")?;
    Ok(conn)
}

#[derive(Debug)]
pub(super) struct Corrupt;
impl std::fmt::Display for Corrupt {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("damaged review database")
    }
}
impl std::error::Error for Corrupt {}
pub(super) fn corrupt(error: &anyhow::Error) -> bool {
    use rusqlite::ErrorCode::*;
    error.is::<Corrupt>()
        || matches!(
            error
                .downcast_ref::<rusqlite::Error>()
                .and_then(|e| e.sqlite_error_code()),
            Some(DatabaseCorrupt | NotADatabase)
        )
}

fn version(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}

pub(super) fn validate_profile(conn: &Connection, profile: &str) -> Result<()> {
    let version = version(conn)?;
    ensure!(
        version == 2,
        "Unsupported review database version {version}"
    );
    validate_owner(conn, profile)
}

fn validate_owner(conn: &Connection, profile: &str) -> Result<()> {
    let (has_profile, review_tables): (bool, i64) = conn.query_row(
        "SELECT count(*) FILTER (WHERE name='profile'),
                count(*) FILTER (WHERE name IN ('comparisons','checks','notes','deleted_imports','file_groups'))
         FROM sqlite_schema WHERE type='table'",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let id: Option<String> = if has_profile {
        conn.query_row("SELECT id FROM profile", [], |r| r.get(0))
            .optional()?
    } else {
        None
    };
    // Without an ID, only a recognizable review schema is evidence of damage.
    // An explicit mismatch always takes precedence over missing tables.
    let Some(id) = id else {
        ensure!(review_tables == 5, "Unrecognized review database");
        return Err(Corrupt.into());
    };
    ensure!(
        id == profile,
        "This database belongs to a different profile"
    );
    if review_tables != 5 {
        return Err(Corrupt.into());
    }
    Ok(())
}

// Acquire the write lock before checking ownership and schema so an upgrade
// cannot slip between validation and the first mutation.
pub(super) fn write_transaction<'a>(
    conn: &'a mut Connection,
    profile: &str,
) -> Result<Transaction<'a>> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    validate_profile(&tx, profile)?;
    Ok(tx)
}

pub(super) fn validate(conn: &Connection, profile: &str) -> Result<()> {
    let version = version(conn)?;
    ensure!(
        matches!(version, 1 | 2),
        "Unsupported review database version {version}"
    );
    validate_owner(conn, profile)?;
    let integrity: String = conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
    if integrity != "ok" || conn.prepare("PRAGMA foreign_key_check")?.exists([])? {
        return Err(Corrupt.into());
    }
    Ok(())
}

// Upgrade only an owned, checked database, never a read-only backup. Recheck
// under the write lock so a second opener cannot reset newly created groups.
pub(super) fn upgrade(conn: &mut Connection, profile: &str) -> Result<()> {
    if version(conn)? == 2 {
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    validate_owner(&tx, profile)?;
    match version(&tx)? {
        2 => return Ok(()),
        1 => {}
        v => anyhow::bail!("Unsupported review database version {v}"),
    }
    tx.execute_batch("DROP TABLE file_groups")?;
    tx.execute_batch(GROUP_SCHEMA)?;
    if tx.table_exists(None, "workspaces")? {
        tx.execute(
            "UPDATE workspaces SET body=json_set(body,'$.view.group',0)
             WHERE version=1 AND json_valid(body) AND json_extract(body,'$.view.group')<>0",
            [],
        )?;
    }
    tx.commit()?;
    Ok(())
}

fn check_rows(
    conn: &Connection,
    query: &str,
    check: impl Fn(&rusqlite::Row<'_>) -> Result<()>,
) -> Result<()> {
    let mut stmt = conn.prepare(query)?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        check(row)?;
    }
    Ok(())
}

fn decode<T: serde::de::DeserializeOwned>(
    row: &rusqlite::Row<'_>,
    column: impl rusqlite::RowIndex,
) -> Result<T> {
    let text = row.get_ref(column)?.as_str().context(Corrupt)?;
    serde_json::from_str(text).context(Corrupt)
}

fn validate_comparison(row: &rusqlite::Row<'_>) -> Result<()> {
    ensure!(
        matches!(
            decode::<Scope>(row, "id")?,
            Scope::Branches {
                revisions: None,
                ..
            }
        ),
        Corrupt
    );
    if !matches!(row.get_ref("refs")?, rusqlite::types::ValueRef::Null) {
        decode::<maintenance::Identity>(row, "refs")?;
    }
    row.get_ref("active")?.as_i64().context(Corrupt)?;
    row.get_ref("revision")?.as_i64().context(Corrupt)?;
    row.get_ref("missing")?.as_str_or_null().context(Corrupt)?;
    row.get::<_, bool>("shared").context(Corrupt)?;
    row.get::<_, bool>("pinned").context(Corrupt)?;
    Ok(())
}

fn validate_note(row: &rusqlite::Row<'_>) -> Result<()> {
    let keys = NoteKeys::for_note(&decode(row, "body")?)?;
    ensure!(
        row.get_ref("position")?.as_i64().context(Corrupt)? >= 0,
        Corrupt
    );
    ensure!(
        keys.comparison == row.get_ref("comparison")?.as_str().context(Corrupt)?,
        Corrupt
    );
    ensure!(
        keys.imported.as_deref() == row.get_ref("imported")?.as_str_or_null().context(Corrupt)?,
        Corrupt
    );
    ensure!(
        keys.external_scope.as_deref()
            == row
                .get_ref("external_scope")?
                .as_str_or_null()
                .context(Corrupt)?,
        Corrupt
    );
    row.get::<_, bool>("exclusive").context(Corrupt)?;
    Ok(())
}

// A SQLite integrity check accepts syntactically valid JSON with missing fields.
// Stream the snapshot one record at a time, off the normal profile opening path.
pub(super) fn validate_records(conn: &Connection) -> Result<()> {
    if conn.table_exists(None, "workspaces")? {
        check_rows(conn, "SELECT version,body FROM workspaces", |row| {
            ensure!(row.get::<_, i64>("version")? == 1, Corrupt);
            decode::<workspace::Workspace>(row, "body")?;
            Ok(())
        })?;
    }
    check_rows(
        conn,
        "SELECT id,refs,active,revision,missing,shared,pinned FROM comparisons",
        validate_comparison,
    )?;
    check_rows(conn, "SELECT path,version,exclusive FROM checks", |row| {
        row.get_ref("path")?.as_str().context(Corrupt)?;
        decode::<ReviewedVersion>(row, "version")?;
        row.get::<_, bool>("exclusive").context(Corrupt)?;
        Ok(())
    })?;
    // Legacy group rows are discarded, so their contents cannot invalidate
    // a backup that still holds usable notes and checkmarks.
    if version(conn)? == 2 {
        check_rows(
            conn,
            "SELECT scope,comparison,local,body FROM file_groups",
            |row| {
                let scope: Scope = decode(row, "scope")?;
                ensure!(
                    group_comparison(&scope)? == row.get::<_, Option<String>>("comparison")?,
                    Corrupt
                );
                ensure!(
                    scope.worktrees().next().is_some()
                        == row.get::<_, bool>("local").context(Corrupt)?,
                    Corrupt
                );
                decode::<Groups>(row, "body")?;
                Ok(())
            },
        )?;
    }
    check_rows(
        conn,
        "SELECT id,external_scope FROM deleted_imports",
        |row| {
            let id: ImportId = decode(row, "id")?;
            ensure!(
                external(&id)? == row.get_ref("external_scope")?.as_str().context(Corrupt)?,
                Corrupt
            );
            Ok(())
        },
    )?;
    check_rows(
        conn,
        "SELECT body,position,comparison,imported,external_scope,exclusive FROM notes",
        validate_note,
    )
}

pub(super) fn create(path: &Path, profile: &str, state: &State, now: i64) -> Result<()> {
    let mut conn = Connection::open(path)?;
    conn.execute_batch("PRAGMA foreign_keys=ON;")?;
    let tx = conn.transaction()?;
    tx.execute_batch(SCHEMA)?;
    tx.execute_batch(GROUP_SCHEMA)?;
    tx.execute("INSERT INTO profile(id) VALUES(?)", [profile])?;
    let ensure_pair = |k: &str| -> Result<()> {
        tx.execute(
            "INSERT OR IGNORE INTO comparisons(id,active) VALUES(?,?)",
            params![k, now],
        )?;
        Ok(())
    };
    for list in &state.reviewed.0 {
        let k = key(&list.repo, &list.source, &list.target)?;
        ensure_pair(&k)?;
        for (path, version) in &list.files {
            save_check(&tx, &k, path, Some(version), false)?;
        }
    }
    for (pos, n) in state.notes.iter().enumerate() {
        ensure_pair(&note_key(n)?)?;
        insert_note(&tx, n, pos, false)?;
    }
    for id in &state.deleted_imports {
        remember_deletion(&tx, id)?;
    }
    for (scope, groups) in &state.groups.0 {
        if let Some(pair) = group_comparison(scope)? {
            ensure_pair(&pair)?;
        }
        write_groups(&tx, scope, groups)?;
    }
    tx.commit()?;
    drop(conn);
    let conn = connect(path, true)?;
    validate(&conn, profile)?;
    let (recovered, _) = read_records(&conn, None, None)?;
    ensure!(
        serde_json::to_vec(&recovered.notes)? == serde_json::to_vec(&state.notes)?
            && recovered.deleted_imports == state.deleted_imports,
        "Review import did not round trip"
    );
    ensure!(
        recovered.groups.0 == state.groups.0,
        "Group import did not round trip"
    );
    let mut lists: HashMap<_, _> = recovered
        .reviewed
        .0
        .into_iter()
        .map(|list| ((list.repo, list.source, list.target), list.files))
        .collect();
    for list in &state.reviewed.0 {
        let identity = (list.repo.clone(), list.source.clone(), list.target.clone());
        ensure!(
            list.files.is_empty() || lists.remove(&identity).as_ref() == Some(&list.files),
            "Checklist import did not round trip"
        );
    }
    ensure!(lists.is_empty(), "Unexpected checklist after import");
    Ok(())
}

fn save_check(
    db: &Connection,
    k: &str,
    path: &str,
    version: Option<&ReviewedVersion>,
    exclusive: bool,
) -> Result<()> {
    if let Some(v) = version {
        db.execute(
            "INSERT OR REPLACE INTO checks VALUES(?,?,?,?)",
            params![k, path, serde_json::to_string(v)?, exclusive],
        )?;
    } else {
        db.execute(
            "DELETE FROM checks WHERE comparison=? AND path=?",
            params![k, path],
        )?;
    }
    Ok(())
}

fn insert_note(db: &Connection, n: &Note, position: usize, exclusive: bool) -> Result<i64> {
    let keys = NoteKeys::for_note(n)?;
    db.execute(
        "INSERT INTO notes(comparison,position,body,imported,external_scope,exclusive)
         VALUES(?,?,?,?,?,?)",
        params![
            keys.comparison,
            position as i64,
            serde_json::to_string(n)?,
            keys.imported,
            keys.external_scope,
            exclusive && keys.imported.is_none(),
        ],
    )?;
    Ok(db.last_insert_rowid())
}
fn remember_deletion(db: &Connection, id: &ImportId) -> Result<()> {
    db.execute(
        "INSERT OR IGNORE INTO deleted_imports VALUES(?,?)",
        params![serde_json::to_string(id)?, external(id)?],
    )?;
    Ok(())
}

fn group_comparison(scope: &Scope) -> Result<Option<String>> {
    match scope {
        Scope::Branches {
            root,
            source,
            target,
            ..
        } => Ok(Some(key(root, source, target)?)),
        Scope::MergeRequest { .. } => Ok(None),
    }
}

fn write_groups(db: &Connection, scope: &Scope, groups: &Groups) -> Result<()> {
    let comparison = group_comparison(scope)?;
    let local = scope.worktrees().next().is_some();
    let scope = serde_json::to_string(scope)?;
    if groups.named.is_empty() {
        db.execute("DELETE FROM file_groups WHERE scope=?", [scope])?;
    } else {
        db.execute(
            "INSERT OR REPLACE INTO file_groups(scope,comparison,local,body) VALUES(?,?,?,?)",
            params![scope, comparison, local, serde_json::to_string(groups)?],
        )?;
    }
    Ok(())
}

// Retire previous rounds of local edits only on a successful mount. A preview
// may be cancelled, and opening a committed diff must not discard local groups.
fn retire_local_groups(tx: &Transaction<'_>, pair: &str, current: &Scope) -> Result<bool> {
    if current.worktrees().next().is_none() {
        return Ok(false);
    }
    let mut query = tx.prepare("SELECT scope FROM file_groups WHERE comparison=? AND local=1")?;
    let mut rows = query.query([pair])?;
    let mut stale = Vec::new();
    while let Some(row) = rows.next()? {
        let saved: Scope = decode(row, "scope")?;
        if saved.worktrees().any(|(path, head)| {
            current
                .worktrees()
                .any(|(worktree, commit)| path == worktree && head != commit)
        }) {
            stale.push(row.get::<_, String>(0)?);
        }
    }
    for scope in &stale {
        tx.execute("DELETE FROM file_groups WHERE scope=?", [scope])?;
    }
    Ok(!stale.is_empty())
}

fn read_progress(
    db: &Connection,
    state: &mut State,
    comparison: Option<&str>,
    scope: Option<&str>,
) -> Result<()> {
    let mut stmt = db.prepare(if comparison.is_some() {
        "SELECT comparison,path,version FROM checks WHERE comparison=? ORDER BY path"
    } else {
        "SELECT comparison,path,version FROM checks ORDER BY comparison,path"
    })?;
    let mut rows = stmt.query(rusqlite::params_from_iter(comparison))?;
    let mut current = String::new();
    while let Some(row) = rows.next()? {
        let pair = row.get_ref(0)?.as_str()?;
        if pair != current {
            let Scope::Branches {
                root,
                source,
                target,
                revisions: None,
            } = serde_json::from_str(pair)?
            else {
                return Err(Corrupt.into());
            };
            state.reviewed.0.push(BranchChecklist {
                repo: root,
                source,
                target,
                files: BTreeMap::new(),
            });
            current = pair.into();
        }
        state
            .reviewed
            .0
            .last_mut()
            .context("Missing comparison")?
            .files
            .insert(row.get(1)?, decode(row, 2)?);
    }
    let mut stmt = db.prepare(if scope.is_some() {
        "SELECT scope,body FROM file_groups WHERE scope=?"
    } else {
        "SELECT scope,body FROM file_groups ORDER BY rowid"
    })?;
    let mut rows = stmt.query(rusqlite::params_from_iter(scope))?;
    while let Some(row) = rows.next()? {
        state.groups.0.push((decode(row, 0)?, decode(row, 1)?));
    }
    Ok(())
}

// Position is the value actually read from SQLite. A migrated profile can
// interleave many comparisons, so it may differ from a viewer row index.
type NoteSnapshot = HashMap<i64, (usize, String)>;

fn read_records(
    db: &Connection,
    selection: Option<(&str, &str)>,
    request: Option<&str>,
) -> Result<(State, NoteSnapshot)> {
    let mut state = State::default();
    let mut notes = NoteSnapshot::new();
    read_progress(
        db,
        &mut state,
        selection.map(|s| s.0),
        selection.map(|s| s.1),
    )?;
    let mut stmt = db.prepare(if selection.is_some() {
        "SELECT id,body,position FROM notes WHERE comparison=? OR external_scope=? ORDER BY position,id"
    } else {
        "SELECT id,body,position FROM notes ORDER BY position,id"
    })?;
    let mut rows = if let Some((k, _)) = selection {
        stmt.query(params![k, request])?
    } else {
        stmt.query([])?
    };
    while let Some(row) = rows.next()? {
        let id = row.get(0)?;
        let mut note: Note = decode(row, 1)?;
        note.row_id = Some(id);
        if selection.is_some() {
            let body = row.get_ref(1)?.as_str()?;
            notes.insert(id, (usize::try_from(row.get::<_, i64>(2)?)?, body.into()));
        }
        state.notes.push(note);
    }
    if request.is_some() || selection.is_none() {
        let mut stmt = db.prepare(if request.is_some() {
            "SELECT id FROM deleted_imports WHERE external_scope=?"
        } else {
            "SELECT id FROM deleted_imports"
        })?;
        let mut rows = stmt.query(rusqlite::params_from_iter(request))?;
        while let Some(row) = rows.next()? {
            state.deleted_imports.insert(decode(row, 0)?);
        }
    }
    Ok((state, notes))
}

#[cfg(any(test, feature = "test-support"))]
pub(super) fn read_all(dir: &Path) -> Result<State> {
    let (mut state, _) = read_records(&connect(&dir.join(FILE), true)?, None, None)?;
    state.preferences = serde_json::from_slice(&fs::read(dir.join("preferences.json"))?)?;
    Ok(state)
}

pub(super) struct Database {
    pub conn: Connection,
    profile: String,
    mounted: Option<Mounted>,
}

struct Mounted {
    key: String,
    scope: Scope,
    rev: i64,
    notes: NoteSnapshot,
    deleted: HashSet<ImportId>,
    groups: Groups,
    refs: Option<String>,
    pinned: bool,
}

struct NoteUpdate {
    snapshot: NoteSnapshot,
    inserted: Vec<(usize, i64)>,
}

impl Mounted {
    fn save_groups(&self, tx: &Connection, state: &State) -> Result<Groups> {
        let old = tx
            .query_row(
                "SELECT body FROM file_groups WHERE scope=?",
                [serde_json::to_string(&self.scope)?],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        ensure!(
            old.map(|s| serde_json::from_str::<Groups>(&s))
                .transpose()?
                .unwrap_or_default()
                == self.groups,
            "The groups changed in another window"
        );
        let next = state.groups.load(&self.scope);
        write_groups(tx, &self.scope, &next)?;
        Ok(next)
    }

    fn save_notes(&self, tx: &Connection, state: &State) -> Result<NoteUpdate> {
        let mut snapshot = NoteSnapshot::new();
        let mut inserted = vec![];
        for (pos, note) in state.notes.iter().enumerate() {
            let body = serde_json::to_string(note)?;
            let id = if let Some(id) = note.row_id {
                let (old_pos, old) = self.notes.get(&id).context("Unknown note identity")?;
                if *old_pos != pos || old != &body {
                    let changed = tx.execute(
                        "UPDATE notes SET position=?,body=?,comparison=? WHERE id=? AND body=? AND position=?",
                        params![pos as i64,body,note_key(note)?,id,old,*old_pos as i64],
                    )?;
                    ensure!(changed == 1, "The saved note changed");
                }
                id
            } else {
                let id = insert_note(tx, note, pos, self.refs.is_some())?;
                inserted.push((pos, id));
                id
            };
            ensure!(
                snapshot.insert(id, (pos, body)).is_none(),
                "Duplicate note identity"
            );
        }
        for (id, (pos, body)) in &self.notes {
            if !snapshot.contains_key(id) {
                let deleted = tx.execute(
                    "DELETE FROM notes WHERE id=? AND body=? AND position=?",
                    params![id, body, *pos as i64],
                )?;
                ensure!(deleted == 1, "The saved note changed");
            }
        }
        for id in state.deleted_imports.difference(&self.deleted) {
            remember_deletion(tx, id)?;
        }
        Ok(NoteUpdate { snapshot, inserted })
    }
}

impl Database {
    pub fn new(conn: Connection, profile: &str) -> Self {
        Self {
            conn,
            profile: profile.to_owned(),
            mounted: None,
        }
    }

    pub fn preview(&self, review: &Review, now: i64) -> Result<State> {
        let k = key(&review.root, &review.source, &review.target)?;
        let mut state = State::default();
        let scope = serde_json::to_string(&Scope::for_review(review, None))?;
        read_progress(&self.conn, &mut state, Some(&k), Some(&scope))?;
        if self
            .conn
            .query_row("SELECT active FROM comparisons WHERE id=?", [&k], |r| {
                r.get::<_, i64>(0)
            })
            .optional()?
            .is_some_and(|t| t <= now - LIFETIME)
        {
            state.reviewed.0.clear();
        }
        Ok(state)
    }

    pub fn activate(
        &mut self,
        state: &mut State,
        review: &Review,
        session: Option<&ReviewSession>,
        now: i64,
    ) -> Result<()> {
        let k = key(&review.root, &review.source, &review.target)?;
        let scope = Scope::for_review(review, session);
        let group_key = serde_json::to_string(&scope)?;
        let refs = maintenance::branch_identity(review, session)?;
        let pinned = session.is_none() && refs.is_none();
        if self
            .mounted
            .as_ref()
            .is_some_and(|m| m.key == k && m.scope == scope && m.refs == refs && m.pinned == pinned)
        {
            return Ok(());
        }
        let request = session
            .map(|s| serde_json::to_string(&(&review.root, s.provider, &s.target)))
            .transpose()?;
        let tx = write_transaction(&mut self.conn, &self.profile)?;
        let previous = tx
            .query_row("SELECT active FROM comparisons WHERE id=?", [&k], |r| {
                r.get::<_, i64>(0)
            })
            .optional()?;
        let expired = previous.is_some_and(|t| t <= now - LIFETIME);
        if expired {
            tx.execute("DELETE FROM checks WHERE comparison=?", [&k])?;
        }
        let retired = retire_local_groups(&tx, &k, &scope)?;
        let rev = if previous.is_some() {
            tx.query_row(
                "UPDATE comparisons SET active=?2, refs=coalesce(?3,refs),
                 shared=max(shared,?4), pinned=max(pinned,?5,coalesce(refs<>?3,0)), missing=NULL,
                 revision=revision+?6 WHERE id=?1 RETURNING revision",
                params![k, now, refs, session.is_some(), pinned, expired || retired],
                |r| r.get(0),
            )?
        } else {
            0
        };
        let (loaded, notes) = read_records(&tx, Some((&k, &group_key)), request.as_deref())?;
        let mount = Mounted {
            key: k,
            rev,
            refs,
            pinned,
            notes,
            groups: loaded.groups.load(&scope),
            scope,
            deleted: loaded.deleted_imports.clone(),
        };
        tx.commit()?;
        state.notes = loaded.notes;
        state.reviewed = loaded.reviewed;
        state.groups = loaded.groups;
        state.deleted_imports = loaded.deleted_imports;
        self.mounted = Some(mount);
        Ok(())
    }

    pub fn write(&mut self, state: &mut State, change: Change, now: i64) -> Result<()> {
        let m = self.mounted.as_mut().context("No active comparison")?;
        let activity = match change {
            Change::ImportedNotes | Change::ReconciledGroups => None,
            _ => Some(now),
        };
        let tx = write_transaction(&mut self.conn, &self.profile)?;
        if m.rev == 0 {
            tx.execute(
                "INSERT OR IGNORE INTO comparisons(id,active,refs,shared,pinned) VALUES(?,?,?,?,?)",
                params![
                    m.key,
                    now,
                    m.refs,
                    matches!(m.scope, Scope::MergeRequest { .. }),
                    m.pinned
                ],
            )?;
        }
        let updated = tx.execute(
            "UPDATE comparisons SET active=coalesce(?1,active), missing=NULL, revision=revision+1
             WHERE id=?2 AND revision=?3",
            params![activity, m.key, m.rev],
        )?;
        ensure!(
            updated == 1,
            "The saved comparison changed in another window"
        );
        let mut notes = None;
        let mut groups = None;
        match change {
            Change::Check(ref path) => {
                let version = state
                    .reviewed
                    .0
                    .first()
                    .and_then(|list| list.files.get(path));
                save_check(&tx, &m.key, path, version, m.refs.is_some())?;
            }
            Change::Groups | Change::ReconciledGroups => groups = Some(m.save_groups(&tx, state)?),
            Change::Notes | Change::ImportedNotes => notes = Some(m.save_notes(&tx, state)?),
        }
        tx.commit()?;
        m.rev += 1;
        if let Some(next) = groups {
            m.groups = next;
        }
        if let Some(update) = notes {
            for (pos, id) in update.inserted {
                state.notes[pos].row_id = Some(id);
            }
            m.notes = update.snapshot;
            m.deleted.clone_from(&state.deleted_imports);
        }
        Ok(())
    }
}

pub(crate) enum Change {
    Notes,
    Groups,
    Check(String),
    // Automatic refreshes must not extend the lifetime of a checklist.
    ImportedNotes,
    ReconciledGroups,
}
