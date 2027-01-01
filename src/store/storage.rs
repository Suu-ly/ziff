//! Filesystem boundary for a profile. The format marker is the commit point:
//! no reader may use a half-published pair or re-import a completed profile.
use super::*;
use crate::integration::{ReviewProvider, ReviewSession};
use anyhow::{bail, ensure};
use database::{BACKUP, Database, FILE};
use recovery::{Decoded, Source};
use std::{
    fs::File,
    time::{SystemTime, UNIX_EPOCH},
};
use tempfile::NamedTempFile;

const PREFERENCES: &str = "preferences.json";
const MARKER: &str = "storage.version";
const PENDING: &str = "storage.pending";

pub(crate) struct Profile {
    pub state: State,
    pub storage: Storage,
    pub warnings: Vec<String>,
}

pub(crate) struct Storage {
    dir: PathBuf,
    preferences: Option<Vec<u8>>,
    reviews: Option<LocalReviews>,
}

struct LocalReviews {
    db: Database,
    worker: maintenance::Worker,
}

pub(super) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
// Explicit unlock also releases the lock if a child process inherited the
// descriptor between fork and exec.
pub(super) struct FileLock(File);
impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

pub(super) fn lock(dir: &Path, name: &str) -> Result<FileLock> {
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(name))?;
    // A competing window or a short maintenance transaction may be
    // publishing a file. Avoid switching to memory for momentary contention.
    for _ in 0..10 {
        match lock.try_lock() {
            Ok(()) => return Ok(FileLock(lock)),
            Err(std::fs::TryLockError::WouldBlock) => {
                std::thread::sleep(std::time::Duration::from_millis(5))
            }
            Err(e) => return Err(e.into()),
        }
    }
    lock.try_lock()?;
    Ok(FileLock(lock))
}

pub(super) fn publish(file: NamedTempFile, path: &Path) -> Result<()> {
    file.as_file().sync_all()?;
    file.persist(path)?;
    File::open(path.parent().context("Missing profile folder")?)?.sync_all()?;
    Ok(())
}

fn staged(dir: &Path, bytes: &[u8]) -> Result<NamedTempFile> {
    let mut file = NamedTempFile::new_in(dir)?;
    file.write_all(bytes)?;
    file.flush()?;
    Ok(file)
}

fn stage_preferences(dir: &Path, preferences: &Preferences) -> Result<(NamedTempFile, Vec<u8>)> {
    let bytes = serde_json::to_vec_pretty(preferences)?;
    let file = staged(dir, &bytes)?;
    let decoded: Preferences = serde_json::from_reader(file.reopen()?)?;
    ensure!(
        serde_json::to_value(decoded)? == serde_json::to_value(preferences)?,
        "Preferences did not round trip"
    );
    Ok((file, bytes))
}

fn unchanged(path: &Path, bytes: &[u8]) -> Result<()> {
    ensure!(
        fs::read(path)? == bytes,
        "{} changed in another process",
        path.display()
    );
    Ok(())
}

fn source_fingerprint(source: Option<&Path>, original: Option<&[u8]>) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    if let Some(path) = source {
        hash.update(path.as_os_str().as_encoded_bytes());
        hash.update([0]);
        hash.update(original.unwrap_or_default());
    }
    format!("{:x}", hash.finalize())
}

impl Profile {
    pub fn open(dir: &Path, root: Option<&Path>, provider: Option<&dyn ReviewProvider>) -> Self {
        let mut profile = Self {
            state: State::default(),
            warnings: vec![],
            storage: Storage {
                dir: dir.into(),
                preferences: None,
                reviews: None,
            },
        };
        if let Err(e) = profile.initialize(dir, root, provider) {
            profile.warnings.push(format!("Ziff couldn’t open local storage. Changes are in memory and may be lost on quit. {e:#}"));
        }
        profile
    }

    fn initialize(
        &mut self,
        dir: &Path,
        root: Option<&Path>,
        provider: Option<&dyn ReviewProvider>,
    ) -> Result<()> {
        fs::create_dir_all(dir)?;
        let _opening = lock(dir, ".profile.lock")?;
        let marker = dir.join(MARKER);
        if !marker.try_exists()? {
            self.migrate(dir, root, provider)?;
        }
        let id = fs::read_to_string(marker)?;
        ensure!(
            id.starts_with("1:") && id.len() > 2,
            "Unsupported profile format"
        );
        if let Err(e) = self.read_preferences(dir) {
            self.warnings.push(format!(
                "Ziff can’t save preferences. Changes may be lost on quit. {e:#}"
            ));
        }
        match open_database(dir, &id, &mut self.warnings) {
            Ok(db) => {
                let worker = maintenance::Worker::new(dir, id)?;
                self.storage.reviews = Some(LocalReviews { db, worker });
            }
            Err(e) => self.warnings.push(format!(
                "Ziff can’t save reviews. You can keep working in memory, but changes may be lost on quit. {e:#}"
            )),
        }
        Ok(())
    }

    fn migrate(
        &mut self,
        dir: &Path,
        root: Option<&Path>,
        provider: Option<&dyn ReviewProvider>,
    ) -> Result<()> {
        let pending = dir.join(PENDING);
        let prefs = dir.join(PREFERENCES);
        let db_path = dir.join(FILE);
        // Only retry output files we own. A missing format marker alone does
        // not authorize replacement of a populated database.
        ensure!(
            pending.try_exists()?
                || (!prefs.try_exists()?
                    && !db_path.try_exists()?
                    && !dir.join(BACKUP).try_exists()?),
            "Incomplete or unknown profile format"
        );
        let source = profiles::legacy_path(dir, root)?;
        let original = source.as_ref().map(fs::read).transpose()?;
        let fingerprint = source_fingerprint(source.as_deref(), original.as_deref());
        if pending.try_exists()? {
            let prior = fs::read_to_string(&pending)?;
            ensure!(
                prior.starts_with("1:")
                    && prior
                        .rsplit_once(':')
                        .is_some_and(|(_, digest)| digest == fingerprint),
                "The source of an interrupted migration has changed"
            );
        }
        let mut message = None;
        if let (Some(path), Some(bytes)) = (&source, &original) {
            let kind = if *path == dir.join("review.json") {
                Source::Combined
            } else {
                Source::Previous(provider.filter(|p| p.owns_legacy_reviews()))
            };
            let decoded = recovery::decode(bytes, kind, provider.map(|p| p.id()))?;
            self.state = decoded.state;
            // JSON profiles predate per-diff grouping.
            self.state.groups = Default::default();
            message = decoded.notice;
        }
        let db = NamedTempFile::new_in(dir)?;
        let id = format!(
            "1:{}:{fingerprint}",
            db.path().file_name().unwrap().to_string_lossy()
        );
        let (settings, _) = stage_preferences(dir, &self.state.preferences)?;
        database::create(db.path(), &id, &self.state, now())?;
        let verify = || -> Result<()> {
            ensure!(
                profiles::legacy_path(dir, root)? == source,
                "The source profile changed"
            );
            if let (Some(path), Some(bytes)) = (&source, &original) {
                unchanged(path, bytes)?;
            }
            Ok(())
        };
        verify()?;
        publish(staged(dir, id.as_bytes())?, &pending)?;
        publish(settings, &prefs)?;
        publish(db, &db_path)?;
        backup(dir, &id)?;
        verify()?;
        fs::rename(pending, dir.join(MARKER))?;
        File::open(dir)?.sync_all()?;
        self.warnings.extend(message);
        self.state = State::default();
        Ok(())
    }

    fn read_preferences(&mut self, dir: &Path) -> Result<()> {
        let path = dir.join(PREFERENCES);
        let original = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let (file, bytes) = stage_preferences(dir, &Preferences::default())?;
                file.as_file().sync_all()?;
                file.persist_noclobber(path)?;
                File::open(dir)?.sync_all()?;
                self.storage.preferences = Some(bytes);
                self.warnings.push(
                    "Ziff restored missing preferences to defaults. Your reviews are unchanged."
                        .into(),
                );
                return Ok(());
            }
            Err(e) => return Err(e.into()),
        };
        let Decoded { state, notice } = recovery::decode(&original, Source::Preferences, None)?;
        self.state.preferences = state.preferences;
        self.storage.preferences = Some(if let Some(message) = notice {
            let (staged_prefs, bytes) = stage_preferences(dir, &self.state.preferences)?;
            unchanged(&path, &original)?;
            publish(staged(dir, &original)?, &dir.join("preferences.json.bak"))?;
            unchanged(&path, &original)?;
            publish(staged_prefs, &path)?;
            self.warnings.push(message);
            bytes
        } else {
            original
        });
        Ok(())
    }
}

impl Storage {
    pub fn durable(&self) -> bool {
        self.reviews.is_some()
    }

    pub fn has_preferences(&self) -> bool {
        self.preferences.is_some()
    }

    pub fn save_preferences(&mut self, prefs: &Preferences) -> Result<()> {
        let bytes = self
            .preferences
            .as_ref()
            .context("Preferences are stored in memory only")?;
        let dir = &self.dir;
        let _lock = lock(dir, ".profile.lock")?;
        let path = dir.join(PREFERENCES);
        let (next, encoded) = stage_preferences(dir, prefs)?;
        unchanged(&path, bytes)?;
        if *bytes != encoded {
            publish(next, &path)?;
            self.preferences = Some(encoded);
        }
        Ok(())
    }

    pub(crate) fn workspace(&self, root: &Path) -> Result<Option<workspace::Workspace>> {
        let Some(reviews) = &self.reviews else {
            return Ok(None);
        };
        if let Some(value) = reviews.worker.pending_workspace(root) {
            return Ok(Some(value));
        }
        workspace::Workspace::read(&reviews.db.conn, root)
    }

    pub(crate) fn save_workspace(
        &self,
        root: PathBuf,
        value: workspace::Workspace,
    ) -> Option<async_channel::Receiver<Result<()>>> {
        Some(self.reviews.as_ref()?.worker.save_workspace(root, value))
    }

    pub fn preview(&self, review: &Review) -> Option<State> {
        self.reviews.as_ref()?.db.preview(review, now()).ok()
    }

    pub fn activate(
        &mut self,
        state: &mut State,
        review: &Review,
        session: Option<&ReviewSession>,
    ) -> Result<()> {
        if let Some(LocalReviews { db, worker }) = &mut self.reviews {
            worker.activate(review)?;
            let before = db.conn.total_changes();
            db.activate(state, review, session, now())?;
            if db.conn.total_changes() != before {
                worker.changed();
            }
        }
        Ok(())
    }

    pub fn write(&mut self, state: &mut State, change: database::Change) -> Result<()> {
        let LocalReviews { db, worker } = self
            .reviews
            .as_mut()
            .context("Reviews are stored in memory only")?;
        ensure!(self.dir.join(FILE).is_file(), "The database is unavailable");
        let before = db.conn.total_changes();
        db.write(state, change, now())?;
        if db.conn.total_changes() != before {
            worker.changed();
        }
        Ok(())
    }

    pub fn offline(&mut self) {
        if let Some(reviews) = self.reviews.take() {
            reviews.worker.abandon();
        }
    }

    pub fn loading(&self) -> Option<maintenance::Loading> {
        self.reviews.as_ref().map(|r| r.worker.loading())
    }
    pub fn discovery(&self, root: PathBuf, heads: crate::git::VerifiedHeads) {
        if let Some(reviews) = &self.reviews {
            reviews.worker.discovery(root, heads);
        }
    }
    #[cfg(test)]
    pub(super) fn scan(&self, remote: Option<(PathBuf, crate::git::VerifiedHeads)>) -> Result<()> {
        self.reviews.as_ref().unwrap().worker.scan(remote)
    }

    pub fn finish(&mut self) {
        if let Some(reviews) = &mut self.reviews {
            reviews.worker.finish();
        }
    }
}

pub(super) fn backup(dir: &Path, id: &str) -> Result<()> {
    let _guard = lock(dir, ".backup.lock")?;
    let db = database::connect(&dir.join(FILE), true)?;
    let next = NamedTempFile::new_in(dir)?;
    db.backup(rusqlite::MAIN_DB, next.path(), None)?;
    {
        let conn = database::connect(next.path(), false)?;
        database::validate_profile(&conn, id)?;
        database::validate(&conn, id)?;
        database::validate_records(&conn)?;
        conn.execute("UPDATE profile SET backed_up=?", [now()])?;
    }
    publish(next, &dir.join(BACKUP))
}

fn checked(path: &Path, id: &str, readonly: bool) -> Result<rusqlite::Connection> {
    if path.metadata()?.len() == 0 {
        return Err(database::Corrupt.into());
    }
    let db = database::connect(path, readonly)?;
    database::validate(&db, id)?;
    Ok(db)
}

fn open_database(dir: &Path, id: &str, messages: &mut Vec<String>) -> Result<Database> {
    let path = dir.join(FILE);
    if path.try_exists()? {
        match checked(&path, id, false) {
            Ok(mut conn) => {
                database::upgrade(&mut conn, id)?;
                return Ok(Database::new(conn, id));
            }
            Err(e) if database::corrupt(&e) => {}
            Err(e) => return Err(e),
        }
    }
    // No connection may still be using the old inode or its journal.
    let _guard = lock(dir, ".sessions")?;
    let _backup = lock(dir, ".backup.lock")?;
    let next = NamedTempFile::new_in(dir)?;
    let backup_path = dir.join(BACKUP);
    let snapshot = if backup_path.try_exists()? {
        match checked(&backup_path, id, true).and_then(|conn| {
            database::validate_records(&conn)?;
            Ok(conn)
        }) {
            Ok(conn) => Some(conn),
            Err(e) if database::corrupt(&e) => None,
            Err(e) => return Err(e),
        }
    } else {
        None
    };
    let fresh = snapshot.is_none();
    let message = if let Some(conn) = snapshot {
        let timestamp: i64 =
            conn.query_row("SELECT backed_up FROM profile", [], |row| row.get(0))?;
        let date = chrono::DateTime::from_timestamp(timestamp, 0).context("Invalid backup date")?;
        conn.backup(rusqlite::MAIN_DB, next.path(), None)?;
        format!(
            "Ziff couldn’t read the review database. Restored reviews from {} UTC. Later changes may be missing.",
            date.format("%Y-%m-%d %H:%M")
        )
    } else {
        database::create(next.path(), id, &State::default(), now())?;
        "Ziff couldn’t restore saved reviews and started fresh. Preferences are unchanged."
            .to_owned()
    };
    // Upgrade the copy before publishing it. Keep the backup untouched.
    database::upgrade(&mut checked(next.path(), id, false)?, id)?;
    quarantine(dir)?;
    publish(next, &path)?;
    let db = checked(&path, id, false)?;
    messages.push(message);
    if fresh {
        drop(_backup);
        if let Err(e) = backup(dir, id) {
            messages.push(format!("Couldn’t create a new review backup. {e:#}"));
        }
    }
    Ok(Database::new(db, id))
}

fn quarantine(dir: &Path) -> Result<()> {
    let mut folder = None;
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let name = format!("{FILE}{suffix}");
        let path = dir.join(&name);
        if path.try_exists()? {
            if !path.is_file() {
                bail!("Unexpected directory at {}", path.display())
            }
            if folder.is_none() {
                folder = Some(
                    tempfile::Builder::new()
                        .prefix("damaged-")
                        .tempdir_in(dir)?
                        .keep(),
                );
            }
            fs::rename(path, folder.as_ref().unwrap().join(name))?;
        }
    }
    Ok(())
}
