//! Best-effort, bounded work outside the GPUI thread. Never fetch or prune refs.
use super::*;
use crate::{git::VerifiedHeads, groups::Scope, integration::ReviewSession};
use rusqlite::{Connection, params};
use std::{
    collections::BTreeMap,
    os::unix::fs::MetadataExt,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

const HOUR: Duration = Duration::from_secs(3600);
const PASS: Duration = Duration::from_secs(12 * 3600);

#[derive(Serialize, Deserialize)]
pub(super) struct Identity {
    checkout: (u64, u64),
    refs: [String; 2],
    remotes: BTreeMap<String, String>,
}
fn checkout(root: &Path) -> Option<(u64, u64)> {
    let meta = root.join(".git").metadata().ok()?;
    Some((meta.dev(), meta.ino()))
}

pub(super) fn branch_identity(
    r: &Review,
    session: Option<&ReviewSession>,
) -> Result<Option<String>> {
    if session.is_some()
        || r.pins.source.is_some()
        || (r.pins.target.is_some() && !r.pins.automatic())
        || r.remote.source.is_some()
        || r.remote.target.is_some()
    {
        return Ok(None);
    }
    let resolve = |name: &str| {
        let mut matches = r.refs.iter().filter(|b| b.matches_name(name));
        let first = matches.next()?;
        matches.next().is_none().then(|| first.full.clone())
    };
    let (Some(checkout), Some(a), Some(b)) =
        (checkout(&r.root), resolve(&r.source), resolve(&r.target))
    else {
        return Ok(None);
    };
    let mut remotes = BTreeMap::new();
    let refs = [a, b];
    for name in refs
        .iter()
        .filter_map(|s| s.strip_prefix("refs/remotes/"))
        .filter_map(|s| s.split_once('/').map(|(remote, _)| remote))
    {
        if let Some(identity) = crate::git::remote_identity(&r.root, name) {
            remotes.insert(name.to_owned(), identity);
        }
    }
    Ok(Some(serde_json::to_string(&Identity {
        checkout,
        refs,
        remotes,
    })?))
}

#[derive(Default)]
struct Activity {
    active: Option<String>,
    loading: usize,
}
type SaveReply = async_channel::Sender<Result<()>>;
enum Job {
    SaveWorkspace(PathBuf, Arc<workspace::Workspace>, SaveReply),
    Discovery(PathBuf, VerifiedHeads),
    Quit,
}

struct Shared {
    dir: PathBuf,
    id: String,
    session: fs::File,
    activity: Arc<Mutex<Activity>>,
    pending: Mutex<BTreeMap<PathBuf, Arc<workspace::Workspace>>>,
    dirty: AtomicBool,
    stopping: AtomicBool,
}

/// Loading can be cancelled, superseded, or overlap another CLI request.
pub(crate) struct Loading(Arc<Mutex<Activity>>);

impl Drop for Loading {
    fn drop(&mut self) {
        self.0.lock().unwrap().loading -= 1;
    }
}

pub(super) struct Worker {
    shared: Arc<Shared>,
    tx: mpsc::Sender<Job>,
    thread: Option<thread::JoinHandle<()>>,
}
impl Worker {
    pub fn new(dir: &Path, id: String) -> Result<Self> {
        let session = fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join(".sessions"))?;
        session.try_lock_shared()?;
        let shared = Arc::new(Shared {
            dir: dir.into(),
            id,
            session,
            activity: Default::default(),
            pending: Default::default(),
            dirty: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
        });
        let (tx, rx) = mpsc::channel();
        let context = shared.clone();
        let thread = thread::Builder::new()
            .name("ziff-maintenance".into())
            .spawn(move || run(context, rx))?;
        Ok(Self {
            shared,
            tx,
            thread: Some(thread),
        })
    }
    pub fn activate(&self, r: &Review) -> Result<()> {
        let pair = database::key(&r.root, &r.source, &r.target)?;
        let mut a = self.shared.activity.lock().unwrap();
        a.active = Some(pair);
        Ok(())
    }
    pub fn loading(&self) -> Loading {
        self.shared.activity.lock().unwrap().loading += 1;
        Loading(self.shared.activity.clone())
    }
    pub fn discovery(&self, root: PathBuf, remotes: VerifiedHeads) {
        if !remotes.is_empty() {
            let _ = self.tx.send(Job::Discovery(root, remotes));
        }
    }
    #[cfg(test)]
    pub(super) fn scan(&self, remote: Option<(PathBuf, VerifiedHeads)>) -> Result<()> {
        sweep(&self.shared, remote)
    }

    // A quick A → B → A switch can outrun the writer.
    pub fn pending_workspace(&self, root: &Path) -> Option<workspace::Workspace> {
        self.shared
            .pending
            .lock()
            .unwrap()
            .get(root)
            .map(|w| (**w).clone())
    }

    pub fn save_workspace(
        &self,
        root: PathBuf,
        workspace: workspace::Workspace,
    ) -> async_channel::Receiver<Result<()>> {
        let (tx, rx) = async_channel::bounded(1);
        let value = Arc::new(workspace);
        self.shared
            .pending
            .lock()
            .unwrap()
            .insert(root.clone(), value.clone());
        let _ = self.tx.send(Job::SaveWorkspace(root, value, tx));
        rx
    }

    pub fn changed(&self) {
        self.shared.dirty.store(true, Ordering::Release);
    }
    pub fn abandon(self) {
        self.shared.dirty.store(false, Ordering::Release);
    }
    pub fn finish(&mut self) {
        self.shared.stopping.store(true, Ordering::Release);
        let _ = self.tx.send(Job::Quit);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.shared.stopping.store(true, Ordering::Release);
        let _ = self.tx.send(Job::Quit);
    }
}

fn run(shared: Arc<Shared>, rx: mpsc::Receiver<Job>) {
    let mut scan = Instant::now() + Duration::from_secs(10);
    let mut backup = Instant::now() + HOUR;
    loop {
        let wait = scan.min(backup).saturating_duration_since(Instant::now());
        match rx.recv_timeout(wait) {
            Ok(Job::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Ok(Job::SaveWorkspace(root, workspace, reply)) => {
                let result = write_workspace(&shared, &root, &workspace);
                let mut pending = shared.pending.lock().unwrap();
                if pending
                    .get(&root)
                    .is_some_and(|v| Arc::ptr_eq(v, &workspace))
                {
                    pending.remove(&root);
                }
                drop(pending);
                if let Err(e) = &result {
                    eprintln!("Could not save workspace: {e:#}");
                }
                let _ = reply.try_send(result);
            }
            Ok(Job::Discovery(root, remotes)) => {
                let _ = sweep(&shared, Some((root, remotes)));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if Instant::now() >= scan {
            let _ = sweep(&shared, None);
            scan = Instant::now() + PASS;
        }
        if Instant::now() >= backup {
            rotate(&shared);
            backup = Instant::now() + HOUR;
        }
    }
    rotate(&shared);
}

fn write_workspace(shared: &Shared, root: &Path, value: &workspace::Workspace) -> Result<()> {
    let mut conn = database::connect(&shared.dir.join(database::FILE), false)?;
    if value.save(root, &mut conn, &shared.id)? {
        shared.dirty.store(true, Ordering::Release);
    }
    Ok(())
}

fn rotate(shared: &Shared) {
    if shared.dirty.swap(false, Ordering::AcqRel)
        && storage::backup(&shared.dir, &shared.id).is_err()
    {
        shared.dirty.store(true, Ordering::Release);
    }
}

struct Candidate {
    key: String,
    identity: Option<Identity>,
    missing: Option<String>,
    active: i64,
    rev: i64,
    shared: bool,
}

fn candidates(conn: &Connection, cutoff: i64) -> Result<BTreeMap<PathBuf, Vec<Candidate>>> {
    let mut query = conn.prepare(
        "SELECT id, CASE WHEN pinned=0 THEN refs END, missing,active,revision,shared
         FROM comparisons WHERE (refs IS NOT NULL AND pinned=0) OR active<=?",
    )?;
    let mut rows = query.query([cutoff])?;
    let mut by_repo = BTreeMap::<_, Vec<_>>::new();
    while let Some(row) = rows.next()? {
        let key: String = row.get(0)?;
        let Scope::Branches { root, .. } = serde_json::from_str(&key)? else {
            continue;
        };
        let identity = row
            .get::<_, Option<String>>(1)?
            .map(|s| serde_json::from_str(&s))
            .transpose()?;
        by_repo.entry(root).or_default().push(Candidate {
            key,
            identity,
            missing: row.get(2)?,
            active: row.get(3)?,
            rev: row.get(4)?,
            shared: row.get(5)?,
        });
    }
    Ok(by_repo)
}

fn local_heads(root: &Path) -> Result<HashSet<String>> {
    let op = crate::operation::Operation::default().limited(Duration::from_secs(2));
    // An invalid .git must fail here instead of discovering a parent repository.
    // Git also resolves this path when .git is a linked worktree's gitfile.
    let output = op.output(
        std::process::Command::new("git")
            .current_dir(root)
            .env_remove("GIT_COMMON_DIR")
            .env_remove("GIT_NAMESPACE")
            .args([
                "--git-dir=.git",
                "for-each-ref",
                "--format=%(refname)",
                "refs/heads/",
            ]),
    )?;
    // Git can skip broken refs and still return success with a warning.
    anyhow::ensure!(
        output.status.success() && output.stderr.is_empty(),
        "Incomplete ref listing"
    );
    let heads = std::str::from_utf8(&output.stdout)?
        .lines()
        .map(str::to_owned)
        .collect::<HashSet<_>>();
    anyhow::ensure!(
        heads
            .iter()
            .all(|name| name.starts_with("refs/heads/") && git2::Reference::is_valid_name(name)),
        "Unexpected ref"
    );
    Ok(heads)
}

// None means there is no new evidence. Some(None) clears a previous absence.
fn observation(
    identity: &Identity,
    local: Option<&HashSet<String>>,
    remotes: Option<&VerifiedHeads>,
    previous: Option<&str>,
) -> Option<Option<String>> {
    let mut found = false;
    for name in &identity.refs {
        let listing = if name.starts_with("refs/heads/") {
            local
        } else if let Some(rest) = name.strip_prefix("refs/remotes/") {
            let (remote, _) = rest.split_once('/')?;
            identity
                .remotes
                .get(remote)
                .and_then(|key| remotes?.get(key))
        } else {
            None
        };
        let Some(heads) = listing else { continue };
        if !heads.contains(name) {
            return Some(Some(name.clone()));
        }
        if previous == Some(name.as_str()) {
            found = true;
        }
    }
    found.then_some(None)
}

fn sweep(shared: &Shared, remote: Option<(PathBuf, VerifiedHeads)>) -> Result<()> {
    let mut conn = database::connect(&shared.dir.join(database::FILE), false)?;
    let cutoff = storage::now() - database::LIFETIME;
    // Only inspect checkouts from this profile. Release the snapshot before Git I/O.
    let snapshot = conn.transaction()?;
    database::validate_profile(&snapshot, &shared.id)?;
    let by_repo = candidates(&snapshot, cutoff)?;
    snapshot.commit()?;
    for (root, items) in by_repo {
        if shared.stopping.load(Ordering::Acquire) {
            break;
        }
        if remote.as_ref().is_some_and(|(dir, _)| dir != &root) {
            continue;
        }
        let current = checkout(&root);
        let local = if remote.is_none()
            && items.iter().any(|c| {
                c.identity.as_ref().is_some_and(|i| {
                    Some(i.checkout) == current
                        && i.refs.iter().any(|name| name.starts_with("refs/heads/"))
                })
            }) {
            local_heads(&root).ok()
        } else {
            None
        };
        for batch in items.chunks(32) {
            if shared.stopping.load(Ordering::Acquire) {
                return Ok(());
            }
            let unchanged = current == checkout(&root);
            let _opening = storage::lock(&shared.dir, ".profile.lock")?;
            let activity = shared.activity.lock().unwrap();
            if activity.loading != 0 {
                return Ok(());
            }
            // Defer if any other window has the same profile mounted.
            let alone = shared.session.try_lock().is_ok();
            let result = if alone {
                let mut pass = || -> Result<()> {
                    let tx = database::write_transaction(&mut conn, &shared.id)?;
                    for item in batch {
                        if activity.active.as_ref() == Some(&item.key) {
                            continue;
                        }
                        let observed = item
                            .identity
                            .as_ref()
                            .filter(|i| unchanged && Some(i.checkout) == current)
                            .and_then(|i| {
                                observation(
                                    i,
                                    local.as_ref(),
                                    remote.as_ref().map(|x| &x.1),
                                    item.missing.as_deref(),
                                )
                            });
                        clean(&tx, item, observed, cutoff)?;
                    }
                    tx.commit()?;
                    Ok(())
                };
                pass()
            } else {
                Ok(())
            };
            shared.session.lock_shared()?;
            result?;
            drop(activity);
            drop(_opening);
            if !alone {
                return Ok(());
            }
            if conn.total_changes() > 0 {
                shared.dirty.store(true, Ordering::Release);
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
    Ok(())
}

fn clean(
    tx: &Connection,
    item: &Candidate,
    observation: Option<Option<String>>,
    cutoff: i64,
) -> Result<()> {
    if observation.is_none() && item.active > cutoff {
        return Ok(());
    }
    let k = &item.key;
    if !tx
        .prepare(
            "SELECT 1 FROM comparisons WHERE id=? AND revision=? AND active=? AND shared=?
            AND missing IS ? AND (CASE WHEN pinned=0 THEN refs END) IS ?",
        )?
        .exists(params![
            k,
            item.rev,
            item.active,
            item.shared,
            item.missing,
            item.identity
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?
        ])?
    {
        return Ok(());
    }
    if item.active <= cutoff {
        tx.execute("DELETE FROM checks WHERE comparison=?", [k])?;
    }
    if let Some(absent) = observation {
        if absent.is_some() && absent == item.missing {
            // Groups have their own scope. Branch notes/checks can be shared
            // with a merge request even when the local note has no origin.
            tx.execute("DELETE FROM file_groups WHERE comparison=?", [k])?;
            if !item.shared {
                tx.execute("DELETE FROM notes WHERE comparison=? AND exclusive=1", [k])?;
                tx.execute("DELETE FROM checks WHERE comparison=? AND exclusive=1", [k])?;
            }
            tx.execute(
                "UPDATE comparisons SET refs=NULL,missing=NULL,revision=revision+1 WHERE id=?",
                [k],
            )?;
        } else {
            tx.execute(
                "UPDATE comparisons SET missing=? WHERE id=?",
                params![absent, k],
            )?;
        }
    }
    tx.execute("DELETE FROM comparisons WHERE id=?1 AND NOT EXISTS(SELECT 1 FROM notes WHERE comparison=?1)
        AND NOT EXISTS(SELECT 1 FROM file_groups WHERE comparison=?1) AND NOT EXISTS(SELECT 1 FROM checks WHERE comparison=?1)",[k])?;
    Ok(())
}
