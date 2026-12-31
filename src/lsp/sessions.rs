use super::{
    Definition, DefinitionProgress, DefinitionRequest, DocumentKey, HoverContent, LanguageAdapter,
    Position, Reply, Revision, SessionKey, Symbol, Tools,
    progress::ServerProgress,
    protocol::{Launch, LspClient},
    workspace::{self, Workspace},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU8, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

const IDLE: Duration = Duration::from_secs(300);
const MAX_SERVERS: usize = 4;
const MAX_DOCUMENTS: usize = 32;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const CANCEL_INTERVAL: Duration = Duration::from_millis(8);
const DEFINITION: u8 = 0;
const WARM: u8 = 2;
type SendResult<T> = async_channel::Sender<Result<T, String>>;

type DocumentRanges = Arc<[Range<Position>]>;

#[derive(Clone)]
pub(crate) struct References {
    pub ranges: DocumentRanges,
    pub session: std::sync::Weak<()>,
}

enum Query {
    Deprecated(SendResult<DocumentRanges>),
    References(SendResult<References>),
    Definition(SendResult<Vec<Definition>>, DefinitionProgress),
    Hover(SendResult<HoverContent>),
    Warm(SendResult<()>),
}
impl Query {
    fn abandoned(&self) -> bool {
        match self {
            Self::Definition(s, _) => s.is_closed(),
            Self::Hover(s) => s.is_closed(),
            Self::References(s) => s.is_closed(),
            Self::Warm(s) => s.is_closed(),
            Self::Deprecated(s) => s.is_closed(),
        }
    }
    fn fail(&self, err: &str) {
        match self {
            Self::Definition(s, _) => {
                let _ = s.try_send(Err(err.into()));
            }
            Self::References(s) => {
                let _ = s.try_send(Err(err.into()));
            }
            Self::Hover(s) => {
                let _ = s.try_send(Err(err.into()));
            }
            Self::Warm(s) => {
                let _ = s.try_send(Err(err.into()));
            }
            Self::Deprecated(s) => {
                let _ = s.try_send(Err(err.into()));
            }
        }
    }
    fn priority(&self) -> u8 {
        match self {
            Self::Definition(..) => DEFINITION,
            Self::Hover(_) | Self::References(_) => 1,
            Self::Warm(_) => WARM,
            Self::Deprecated(_) => 3,
        }
    }
}

struct Work {
    document: DocumentKey,
    position: Position,
    range: Range<Position>,
    query: Query,
}

enum Command {
    Lookup(Tools, Work),
    Source(Revision, crate::snapshot::ListingRequest),
    CancelPreparation,
    Retain([Revision; 2]),
    Remove(LanguageAdapter),
    Shutdown,
}

// All Git, process and filesystem work is owned by background threads. The UI
// only enqueues a command and holds a receiver for as long as it wants a reply.
#[derive(Default)]
pub struct ServerRegistry {
    dispatcher: Option<Dispatcher>,
    source: Option<(Revision, crate::snapshot::ListingRequest)>,
}

struct Dispatcher {
    tx: mpsc::Sender<Command>,
    drained: mpsc::Receiver<()>,
}

impl Dispatcher {
    fn start() -> Self {
        let (tx, rx) = mpsc::channel();
        let (running, drained) = mpsc::channel();
        thread::spawn(move || {
            Pool {
                roots: HashMap::new(),
                catalogs: HashMap::new(),
                workers: HashMap::new(),
                runtime: Arc::new(Runtime {
                    starts: StartupLimit::default(),
                    definitions: Default::default(),
                    _running: running,
                }),
            }
            .run(rx);
        });
        Self { tx, drained }
    }
}

impl Drop for Dispatcher {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
        // Only the owning viewer's teardown waits. Eviction and revision changes
        // retire sessions asynchronously, including their temporary source trees.
        let _ = self.drained.recv_timeout(Duration::from_secs(1));
    }
}

impl ServerRegistry {
    pub fn shutdown(&mut self) {
        self.dispatcher = None;
        self.source = None;
    }
    pub fn share_source(&mut self, request: crate::snapshot::ListingRequest) {
        let (repo, commit) = request.revision();
        let revision = Revision {
            repo: repo.clone(),
            commit: commit.clone(),
        };
        if let Some(dispatcher) = &self.dispatcher {
            let _ = dispatcher.tx.send(Command::Source(revision, request));
        } else {
            self.source = Some((revision, request));
        }
    }
    pub fn cancel_preparation(&self) {
        if let Some(dispatcher) = &self.dispatcher {
            let _ = dispatcher.tx.send(Command::CancelPreparation);
        }
    }
    pub fn retain(&self, revisions: [Revision; 2]) {
        if let Some(dispatcher) = &self.dispatcher {
            let _ = dispatcher.tx.send(Command::Retain(revisions));
        }
    }
    pub fn remove(&self, adapter: LanguageAdapter) {
        if let Some(dispatcher) = &self.dispatcher {
            let _ = dispatcher.tx.send(Command::Remove(adapter));
        }
    }
    pub fn warm(&mut self, tools: &Tools, document: DocumentKey) -> Reply<()> {
        let (tx, rx) = async_channel::bounded(1);
        self.submit_document(tools, document, Query::Warm(tx));
        rx
    }

    pub fn references(&mut self, tools: &Tools, symbol: Symbol) -> Reply<References> {
        let (tx, rx) = async_channel::bounded(1);
        self.submit(tools, symbol, Query::References(tx));
        rx
    }

    pub fn deprecated(&mut self, tools: &Tools, document: DocumentKey) -> Reply<DocumentRanges> {
        let (tx, rx) = async_channel::bounded(1);
        self.submit_document(tools, document, Query::Deprecated(tx));
        rx
    }

    fn submit_document(&mut self, tools: &Tools, document: DocumentKey, query: Query) {
        let position = Position { line: 0, utf16: 0 };
        self.submit(
            tools,
            Symbol {
                document,
                position,
                range: position..position,
            },
            query,
        );
    }
}
impl super::HoverService for ServerRegistry {
    fn hover(&mut self, tools: &Tools, symbol: Symbol) -> Reply<HoverContent> {
        let (tx, rx) = async_channel::bounded(1);
        self.submit(tools, symbol, Query::Hover(tx));
        rx
    }
}
impl super::DefinitionService for ServerRegistry {
    fn definitions(&mut self, tools: &Tools, symbol: Symbol) -> DefinitionRequest {
        let (tx, reply) = async_channel::bounded(1);
        let progress = DefinitionProgress::default();
        self.submit(tools, symbol, Query::Definition(tx, progress.clone()));
        DefinitionRequest { reply, progress }
    }
}
impl ServerRegistry {
    fn submit(&mut self, tools: &Tools, symbol: Symbol, query: Query) {
        let dispatcher = self.dispatcher.get_or_insert_with(Dispatcher::start);
        if let Some((revision, request)) = self.source.take() {
            let _ = dispatcher.tx.send(Command::Source(revision, request));
        }
        let Symbol {
            document,
            position,
            range,
        } = symbol;
        let _ = dispatcher.tx.send(Command::Lookup(
            tools.clone(),
            Work {
                document,
                position,
                range,
                query,
            },
        ));
    }
}

struct Runtime {
    starts: StartupLimit,
    definitions: DefinitionEntries,
    // The channel closes after the last worker has dropped its workspace.
    _running: mpsc::Sender<()>,
}

struct Pool {
    catalogs: HashMap<Revision, Arc<workspace::Discovery>>,
    roots: HashMap<(Revision, LanguageAdapter, PathBuf), PathBuf>,
    workers: HashMap<SessionKey, Worker>,
    runtime: Arc<Runtime>,
}
impl Pool {
    fn run(mut self, rx: mpsc::Receiver<Command>) {
        loop {
            let result = rx.recv_timeout(Duration::from_secs(5));
            self.workers
                .retain(|_, w| w.used.elapsed() < IDLE && !w.stopped.load(Ordering::Acquire));
            match result {
                Ok(Command::Lookup(tools, work)) => self.dispatch(tools, work),
                Ok(Command::Source(revision, request)) => {
                    self.catalogs
                        .entry(revision)
                        .or_insert_with(|| Arc::new(workspace::Discovery::from_listing(request)));
                }
                Ok(Command::Remove(adapter)) => {
                    self.workers.retain(|key, _| key.adapter != adapter)
                }
                Ok(Command::CancelPreparation) => self.workers.retain(|_, w| !w.preparing()),
                Ok(Command::Retain(revisions)) => {
                    let keep = |rev: &Revision| revisions.contains(rev);
                    self.workers.retain(|k, _| keep(&k.revision));
                    self.catalogs.retain(|rev, _| keep(rev));
                    self.roots.retain(|(rev, _, _), _| keep(rev));
                }
                Ok(Command::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }
    fn dispatch(&mut self, tools: Tools, work: Work) {
        if work.query.abandoned() {
            return;
        }
        let adapter = tools.adapter;
        let DocumentKey { revision, path } = &work.document;
        let dir = path.parent().unwrap_or(Path::new(""));
        let lookup = (revision.clone(), adapter, dir.to_owned());
        let discovery = self.catalogs.entry(revision.clone()).or_default().clone();
        let project = match self.roots.entry(lookup) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                match discovery.project_root(revision, path, adapter) {
                    Ok(root) => entry.insert(root),
                    Err(e) => return work.query.fail(&e.to_string()),
                }
            }
        };
        let key = SessionKey {
            revision: revision.clone(),
            project: project.clone(),
            adapter,
        };
        let priority = work.query.priority();
        if matches!(priority, WARM | DEFINITION) {
            // A newly visible project or a click supersedes speculative startup.
            // Keep initialized sessions and workers serving an interaction.
            self.workers.retain(|k, w| k == &key || !w.preparing());
        }
        if !self.workers.contains_key(&key) && !self.make_room(priority) {
            // A skipped warm-up or diagnostic closes its receiver silently.
            return;
        }
        let worker = self.workers.entry(key.clone()).or_insert_with(|| {
            Worker::start(key, tools, self.runtime.clone(), discovery, priority)
        });
        self.runtime.starts.promote(&worker.startup, priority);
        if let Query::Definition(_, progress) = &work.query {
            progress.attach(&worker.progress);
        }
        worker.used = Instant::now();
        if priority < WARM {
            worker.last_interaction = Some(worker.used);
        }
        if let Err(mpsc::SendError(Event::Work(work))) = worker.tx.send(Event::Work(work)) {
            work.query.fail("Language server disconnected");
        }
    }

    fn make_room(&mut self, priority: u8) -> bool {
        if self.workers.len() < MAX_SERVERS {
            return true;
        }
        // Background traffic must neither displace an interactive session
        // nor promote one ahead of a more recent navigation.
        let victim = self
            .workers
            .iter()
            .filter(|(_, worker)| priority < WARM || worker.last_interaction.is_none())
            .min_by_key(|(_, worker)| (worker.last_interaction, !worker.preparing(), worker.used))
            .map(|(key, _)| key.clone());
        let Some(key) = victim else { return false };
        self.workers.remove(&key);
        true
    }
}

#[derive(Default)]
struct StartupLimit {
    count: Mutex<usize>,
    available: Condvar,
}
impl StartupLimit {
    fn promote(&self, startup: &AtomicU8, priority: u8) {
        if priority < startup.load(Ordering::Acquire) {
            let _guard = self.count.lock().unwrap();
            startup.fetch_min(priority, Ordering::Release);
            self.available.notify_all();
        }
    }

    fn start(&self, priority: &AtomicU8, f: impl FnOnce() -> Result<Session>) -> Result<Session> {
        // Reserve the second startup slot for explicit navigation. A click
        // can promote a queued warmup without creating a second workspace.
        let mut count = self
            .available
            .wait_while(self.count.lock().unwrap(), |n| {
                *n >= 2 || (*n > 0 && priority.load(Ordering::Acquire) != DEFINITION)
            })
            .unwrap();
        *count += 1;
        drop(count);
        let result = f();
        *self.count.lock().unwrap() -= 1;
        self.available.notify_all();
        result
    }
}

enum Event {
    Work(Work),
    Response(Value),
    Stop,
}

struct Worker {
    tx: mpsc::Sender<Event>,
    used: Instant,
    last_interaction: Option<Instant>,
    stopped: Arc<AtomicBool>,
    startup: Arc<AtomicU8>,
    progress: ServerProgress,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        let _ = self.tx.send(Event::Stop);
    }
}
impl Worker {
    fn preparing(&self) -> bool {
        self.startup.load(Ordering::Acquire) >= WARM && !self.progress.running()
    }

    fn start(
        key: SessionKey,
        tools: Tools,
        runtime: Arc<Runtime>,
        discovery: Arc<workspace::Discovery>,
        priority: u8,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let events = tx.clone();
        let done = Arc::new(AtomicBool::new(false));
        let stopped = done.clone();
        let startup = Arc::new(AtomicU8::new(priority));
        let waiting = startup.clone();
        let progress = ServerProgress::default();
        let status = progress.clone();
        thread::spawn(move || {
            let session = runtime.starts.start(&waiting, || {
                ensure!(!done.load(Ordering::Acquire), "Startup cancelled");
                let workspace = Workspace::prepare(&key, &done, &discovery)?;
                ensure!(!done.load(Ordering::Acquire), "Startup cancelled");
                #[cfg(test)]
                let started = Instant::now();
                let launch = Launch {
                    tools: &tools,
                    root: workspace.path(),
                    stopped: &done,
                    progress: status.clone(),
                };
                let client = LspClient::start(launch, move |response| {
                    let _ = events.send(response.map_or(Event::Stop, Event::Response));
                })?;
                #[cfg(test)]
                if std::env::var_os("DIFFUSE_TEST_TSGO").is_some() {
                    eprintln!("server initialization {:?}", started.elapsed());
                }
                Ok(Session::new(client, workspace, runtime.definitions.clone()))
            });
            match session {
                Ok(mut session) => {
                    status.initialized();
                    let error = session
                        .run(&rx, &done)
                        .err()
                        .map_or_else(|| "Server stopped".to_string(), |e| e.to_string());
                    done.store(true, Ordering::Release);
                    for pending in session.pending.values() {
                        pending.fail(&error);
                    }
                }
                Err(error) => {
                    // Obsolete speculative work is cancelled silently.
                    if done.swap(true, Ordering::AcqRel) {
                        return;
                    }
                    for event in rx.try_iter() {
                        if let Event::Work(work) = event {
                            work.query.fail(&format!("{error:#}"));
                        }
                    }
                }
            }
        });
        Self {
            tx,
            used: Instant::now(),
            last_interaction: None,
            stopped,
            startup,
            progress,
        }
    }
}

struct Pending {
    path: PathBuf,
    position: Position,
    range: Range<Position>,
    sent: Instant,
    method: &'static str,
    retried: bool,
    replies: Vec<Query>,
}
impl Pending {
    fn matches(&self, work: &Work) -> bool {
        self.path == work.document.path
            && std::mem::discriminant(&self.replies[0]) == std::mem::discriminant(&work.query)
            && (self.position == work.position || self.range.contains(&work.position))
    }
    fn fail(&self, error: &str) {
        for query in &self.replies {
            query.fail(error);
        }
    }
}
struct CachedHover {
    path: PathBuf,
    range: Range<Position>,
    position: Position,
    content: HoverContent,
}

// All workers in the registry share one bound. A session identifies the
// repository, revision, project and exact server instance that produced a hit.
type DefinitionEntries = Arc<Mutex<VecDeque<CachedDefinition>>>;
struct CachedDefinition {
    session: Arc<()>,
    path: PathBuf,
    range: Range<Position>,
    targets: Vec<Definition>,
}
struct SessionDefinitions {
    session: Arc<()>,
    entries: DefinitionEntries,
}
impl SessionDefinitions {
    fn lookup(&self, work: &Work) -> Option<Vec<Definition>> {
        let mut entries = self.entries.lock().unwrap();
        let i = entries.iter().position(|hit| {
            Arc::ptr_eq(&hit.session, &self.session)
                && hit.path == work.document.path
                && hit.range == work.range
        })?;
        let hit = entries.remove(i)?;
        let targets = hit.targets.clone();
        entries.push_back(hit);
        Some(targets)
    }

    fn insert(&self, pending: &Pending, targets: &[Definition]) {
        if targets.is_empty() {
            return;
        }
        let mut entries = self.entries.lock().unwrap();
        if entries.len() >= 128 {
            entries.pop_front();
        }
        entries.push_back(CachedDefinition {
            session: self.session.clone(),
            path: pending.path.clone(),
            range: pending.range.clone(),
            targets: targets.to_vec(),
        });
    }
}
impl Drop for SessionDefinitions {
    fn drop(&mut self) {
        self.entries
            .lock()
            .unwrap()
            .retain(|entry| !Arc::ptr_eq(&entry.session, &self.session));
    }
}
struct Session {
    client: LspClient,
    workspace: Workspace,
    opened: VecDeque<PathBuf>,
    cache: VecDeque<CachedHover>,
    definitions: SessionDefinitions,
    pending: HashMap<u64, Pending>,
    sequence: u64,
}
impl Session {
    fn new(client: LspClient, workspace: Workspace, entries: DefinitionEntries) -> Self {
        Self {
            client,
            workspace,
            opened: Default::default(),
            cache: Default::default(),
            definitions: SessionDefinitions {
                session: Arc::new(()),
                entries,
            },
            pending: Default::default(),
            sequence: 1,
        }
    }
    fn run(&mut self, rx: &mpsc::Receiver<Event>, stopped: &AtomicBool) -> Result<()> {
        while !stopped.load(Ordering::Acquire) {
            let wait = if self.pending.is_empty() {
                IDLE
            } else {
                CANCEL_INTERVAL
            };
            let first = match rx.recv_timeout(wait) {
                Ok(event) => Some(event),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(_) => break,
            };
            let mut items = Vec::new();
            for event in first.into_iter().chain(rx.try_iter().take(64)) {
                match event {
                    Event::Stop => return Ok(()),
                    Event::Response(message) => self.complete(message, stopped),
                    Event::Work(work) if !work.query.abandoned() => items.push(work),
                    _ => {}
                }
            }
            self.cancel_obsolete()?;
            items.sort_by_key(|w| w.query.priority());
            for work in items {
                self.schedule(work)?;
            }
        }
        Ok(())
    }
    fn cancel_obsolete(&mut self) -> Result<()> {
        let obsolete: Vec<_> = self
            .pending
            .iter()
            .filter(|(_, r)| {
                r.replies.iter().all(Query::abandoned) || r.sent.elapsed() >= REQUEST_TIMEOUT
            })
            .map(|(&id, _)| id)
            .collect();
        for id in obsolete {
            if let Some(pending) = self.pending.remove(&id) {
                pending.fail("Language server request timed out");
                self.client.notify("$/cancelRequest", json!({"id":id}))?;
            }
        }
        Ok(())
    }

    fn schedule(&mut self, work: Work) -> Result<()> {
        let path = &work.document.path;
        if let Query::Definition(reply, _) = &work.query
            && let Some(targets) = self.definitions.lookup(&work)
        {
            let _ = reply.try_send(Ok(targets));
            return Ok(());
        }
        if let Query::Hover(reply) = &work.query
            && let Some(hit) = self.cache.iter().find(|h| {
                h.path == *path && (h.position == work.position || h.range.contains(&work.position))
            })
        {
            let _ = reply.try_send(Ok(hit.content.clone()));
            return Ok(());
        }
        if let Some(pending) = self.pending.values_mut().find(|p| p.matches(&work)) {
            pending.replies.push(work.query);
            return Ok(());
        }
        let uri = match self.open_document(path) {
            Ok(uri) => uri,
            Err(e) => {
                work.query.fail(&e.to_string());
                return Ok(());
            }
        };
        let method = match &work.query {
            Query::Warm(reply) => {
                let _ = reply.try_send(Ok(()));
                return Ok(());
            }
            Query::Deprecated(_) if self.client.diagnostics => "textDocument/diagnostic",
            Query::Definition(..) if self.client.definition => "textDocument/definition",
            Query::References(_) if self.client.references => "textDocument/references",
            Query::Hover(_) if self.client.hover => "textDocument/hover",
            _ => {
                work.query.fail("Unsupported language server operation");
                return Ok(());
            }
        };
        self.send_request(
            uri,
            Pending {
                path: path.clone(),
                position: work.position,
                range: work.range,
                sent: Instant::now(),
                method,
                retried: false,
                replies: vec![work.query],
            },
        )
    }

    fn send_request(&mut self, uri: String, pending: Pending) -> Result<()> {
        self.sequence += 1;
        let id = self.sequence;
        let pos = pending.position;
        let method = pending.method;
        self.pending.insert(id, pending);
        let mut params = json!({"textDocument":{"uri":uri}});
        if method != "textDocument/diagnostic" {
            params["position"] = json!({"line":pos.line,"character":pos.utf16});
        }
        if method == "textDocument/references" {
            params["context"] = json!({"includeDeclaration":true});
        }
        self.client.request(id, method, params)
    }
    fn open_document(&mut self, path: &Path) -> Result<String> {
        // rust-analyzer may initialize its graph before the filesystem scan
        // reaches sibling crates. Send direct library roots first, reserving a
        // slot for the requested file and never evicting a document for them.
        if !self.opened.iter().any(|p| p == path)
            && let Some(deps) = self.workspace.rust_dependencies(path)
        {
            let available = MAX_DOCUMENTS.saturating_sub(self.opened.len() + 1);
            let roots: Vec<_> = deps
                .values()
                .filter(|p| !self.opened.contains(p))
                .take(available)
                .cloned()
                .collect();
            for root in roots {
                self.open_source(&root)?;
            }
        }
        self.open_source(path)
    }

    fn open_source(&mut self, path: &Path) -> Result<String> {
        let uri = self.workspace.uri(path)?.to_string();
        if let Some(index) = self.opened.iter().position(|p| p == path) {
            self.opened.remove(index);
        } else {
            let (_, lang) = LanguageAdapter::detect(path).context("Unsupported file")?;
            let text = self.workspace.read(path)?;
            if self.opened.len() >= MAX_DOCUMENTS {
                let index = self
                    .opened
                    .iter()
                    .position(|p| !self.pending.values().any(|r| r.path == *p))
                    .context("All documents are still in use")?;
                let old = self.opened.remove(index).unwrap();
                self.client.notify(
                    "textDocument/didClose",
                    json!({"textDocument":{"uri":self.workspace.uri(&old)?.as_str()}}),
                )?;
            }
            self.client.notify(
                "textDocument/didOpen",
                json!({"textDocument":{"uri":uri,"languageId":lang,"version":1,"text":text}}),
            )?;
        }
        self.opened.push_back(path.to_owned());
        Ok(uri)
    }

    fn complete(&mut self, message: Value, stopped: &AtomicBool) {
        let Some(pending) = message["id"]
            .as_u64()
            .and_then(|id| self.pending.remove(&id))
        else {
            return;
        };
        if pending.replies.iter().all(Query::abandoned) {
            return;
        }
        if let Some(error) = message.get("error") {
            // Indexing can invalidate a server's analysis even for an immutable
            // revision. Retry ContentModified once with the original deadline.
            if error["code"].as_i64() == Some(-32801)
                && !pending.retried
                && pending.sent.elapsed() < REQUEST_TIMEOUT
                && let Ok(uri) = self.workspace.uri(&pending.path)
            {
                if let Err(e) = self.send_request(
                    uri.to_string(),
                    Pending {
                        retried: true,
                        ..pending
                    },
                ) && let Some(request) = self.pending.remove(&self.sequence)
                {
                    request.fail(&e.to_string());
                }
                return;
            }
            pending.fail(error["message"].as_str().unwrap_or("Language server error"));
            return;
        }
        let result = &message["result"];
        match &pending.replies[0] {
            Query::Hover(_) => {
                let content = Arc::new(crate::hover::contents(&result["contents"]));
                // Servers may return null while still indexing. Don't cache those misses.
                if !content.is_empty() {
                    if self.cache.len() >= 128 {
                        self.cache.pop_front();
                    }
                    self.cache.push_back(CachedHover {
                        path: pending.path,
                        position: pending.position,
                        range: parse_range(&result["range"]).unwrap_or(pending.range),
                        content: content.clone(),
                    });
                }
                for q in pending.replies {
                    if let Query::Hover(tx) = q {
                        let _ = tx.try_send(Ok(content.clone()));
                    }
                }
            }
            Query::Definition(..) => {
                #[cfg(test)]
                if std::env::var_os("DIFFUSE_TEST_TSGO").is_some() {
                    eprintln!("server definition response {:?}", pending.sent.elapsed());
                }
                let mut targets = definitions(result, &self.workspace, &pending);
                // A fallback during indexing must not hide a later resolved definition.
                self.definitions.insert(&pending, &targets);
                if targets.is_empty()
                    && (result.is_null() || result.as_array().is_some_and(Vec::is_empty))
                {
                    targets.extend(self.workspace.fallback(
                        &pending.path,
                        pending.position,
                        || {
                            stopped.load(Ordering::Relaxed)
                                || pending.replies.iter().all(Query::abandoned)
                        },
                    ));
                }
                for q in pending.replies {
                    if let Query::Definition(tx, _) = q {
                        let _ = tx.try_send(Ok(targets.clone()));
                    }
                }
            }
            Query::References(_) => {
                let Ok(uri) = self.workspace.uri(&pending.path) else {
                    return;
                };
                let references = References {
                    ranges: document_references(result, &uri),
                    session: Arc::downgrade(&self.definitions.session),
                };
                for reply in pending.replies {
                    if let Query::References(tx) = reply {
                        let _ = tx.try_send(Ok(references.clone()));
                    }
                }
            }
            Query::Deprecated(_) => {
                let ranges = deprecated_ranges(result);
                for reply in pending.replies {
                    if let Query::Deprecated(tx) = reply {
                        let _ = tx.try_send(Ok(ranges.clone()));
                    }
                }
            }
            Query::Warm(_) => unreachable!(),
        }
    }
}
// Discard other files before parsing ranges. Avoid filesystem lookups per
// project-wide result, including for differently escaped file URIs.
fn document_references(result: &Value, document: &url::Url) -> DocumentRanges {
    let path = document.to_file_path().ok();
    let mut previous = None;
    result
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|location| {
            let uri = location["uri"].as_str()?;
            // Servers often group thousands of locations by URI.
            let same = match previous {
                Some((last, matches)) if uri == last => matches,
                _ => {
                    let matches = uri == document.as_str()
                        || path.as_ref().is_some_and(|p| {
                            url::Url::parse(uri)
                                .ok()
                                .and_then(|u| u.to_file_path().ok())
                                .as_ref()
                                == Some(p)
                        });
                    previous = Some((uri, matches));
                    matches
                }
            };
            if !same {
                return None;
            }
            let range = parse_range(&location["range"])?;
            (range.start.line == range.end.line && range.start < range.end).then_some(range)
        })
        .collect()
}

fn deprecated_ranges(result: &Value) -> DocumentRanges {
    result["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| {
            item["tags"]
                .as_array()
                .is_some_and(|tags| tags.iter().any(|tag| tag.as_u64() == Some(2)))
        })
        .filter_map(|item| parse_range(&item["range"]))
        .filter(|range| range.start < range.end)
        .collect()
}

fn parse_range(value: &Value) -> Option<Range<Position>> {
    let start: Position = serde_json::from_value(value["start"].clone()).ok()?;
    let end = serde_json::from_value(value["end"].clone()).ok()?;
    (start <= end).then_some(start..end)
}
fn definitions(value: &Value, workspace: &Workspace, origin: &Pending) -> Vec<Definition> {
    let locations = value
        .as_array()
        .map_or(std::slice::from_ref(value), Vec::as_slice);
    let mut targets = Vec::new();
    for location in locations {
        let (url, range) = if location["targetUri"].is_string() {
            (&location["targetUri"], &location["targetSelectionRange"])
        } else {
            (&location["uri"], &location["range"])
        };
        let Some(path) = url.as_str().and_then(|uri| workspace.target(uri)) else {
            continue;
        };
        let Some(range) = parse_range(range) else {
            continue;
        };
        if origin.path == path
            && (range.contains(&origin.position) || range.start == origin.position)
        {
            continue;
        }
        let target = Definition { path, range };
        if !targets.contains(&target) {
            targets.push(target)
        }
    }
    targets
}
