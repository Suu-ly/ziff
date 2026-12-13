use super::{
    Definition, DocumentKey, HoverContent, LanguageAdapter, Position, Reply, Revision, SessionKey,
    Symbol, Tools,
    protocol::LspClient,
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
        atomic::{AtomicBool, Ordering},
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
type SendResult<T> = async_channel::Sender<Result<T, String>>;

enum Query {
    Definition(SendResult<Vec<Definition>>),
    Hover(SendResult<HoverContent>),
    Warm(SendResult<()>),
}
impl Query {
    fn abandoned(&self) -> bool {
        match self {
            Self::Definition(s) => s.is_closed(),
            Self::Hover(s) => s.is_closed(),
            Self::Warm(s) => s.is_closed(),
        }
    }
    fn fail(&self, err: &str) {
        match self {
            Self::Definition(s) => {
                let _ = s.try_send(Err(err.into()));
            }
            Self::Hover(s) => {
                let _ = s.try_send(Err(err.into()));
            }
            Self::Warm(s) => {
                let _ = s.try_send(Err(err.into()));
            }
        }
    }
    fn priority(&self) -> u8 {
        match self {
            Self::Definition(_) => 0,
            Self::Hover(_) => 1,
            Self::Warm(_) => 2,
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
    Retain(PathBuf, [String; 2]),
    Remove(LanguageAdapter),
    Shutdown,
}

// All Git, process and filesystem work is owned by background threads. The UI
// only enqueues a command and holds a receiver for as long as it wants a reply.
#[derive(Default)]
pub struct ServerRegistry(Option<Dispatcher>);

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
        self.0 = None;
    }
    pub fn retain(&self, repo: &Path, commits: [&str; 2]) {
        if let Some(dispatcher) = &self.0 {
            let _ = dispatcher
                .tx
                .send(Command::Retain(repo.to_owned(), commits.map(str::to_owned)));
        }
    }
    pub fn remove(&self, adapter: LanguageAdapter) {
        if let Some(dispatcher) = &self.0 {
            let _ = dispatcher.tx.send(Command::Remove(adapter));
        }
    }
    pub fn warm(&mut self, tools: &Tools, document: DocumentKey) -> Reply<()> {
        let (tx, rx) = async_channel::bounded(1);
        let position = Position { line: 0, utf16: 0 };
        self.submit(
            tools,
            Symbol {
                document,
                position,
                range: position..position,
            },
            Query::Warm(tx),
        );
        rx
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
    fn definitions(&mut self, tools: &Tools, symbol: Symbol) -> Reply<Vec<Definition>> {
        let (tx, rx) = async_channel::bounded(1);
        self.submit(tools, symbol, Query::Definition(tx));
        rx
    }
}
impl ServerRegistry {
    fn submit(&mut self, tools: &Tools, symbol: Symbol, query: Query) {
        let dispatcher = self.0.get_or_insert_with(Dispatcher::start);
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
                Ok(Command::Remove(adapter)) => {
                    self.workers.retain(|key, _| key.adapter != adapter)
                }
                Ok(Command::Retain(path, commits)) => {
                    let keep = |rev: &Revision| rev.repo == path && commits.contains(&rev.commit);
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
        let project = match self.roots.entry(lookup) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                match workspace::project_root(revision, path, adapter) {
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
        if !self.workers.contains_key(&key)
            && self.workers.len() >= MAX_SERVERS
            && let Some(oldest) = self
                .workers
                .iter()
                .min_by_key(|(_, w)| w.used)
                .map(|(k, _)| k.clone())
        {
            self.workers.remove(&oldest);
        }
        let discovery = self.catalogs.entry(revision.clone()).or_default().clone();
        let worker = self
            .workers
            .entry(key.clone())
            .or_insert_with(|| Worker::start(key, tools, self.runtime.clone(), discovery));
        worker.used = Instant::now();
        if let Err(mpsc::SendError(Event::Work(work))) = worker.tx.send(Event::Work(work)) {
            work.query.fail("Language server disconnected");
        }
    }
}

#[derive(Default)]
struct StartupLimit {
    count: Mutex<usize>,
    available: Condvar,
}
impl StartupLimit {
    fn start(&self, f: impl FnOnce() -> Result<Session>) -> Result<Session> {
        let mut count = self
            .available
            .wait_while(self.count.lock().unwrap(), |n| *n >= 2)
            .unwrap();
        *count += 1;
        drop(count);
        let result = f();
        *self.count.lock().unwrap() -= 1;
        self.available.notify_one();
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
    stopped: Arc<AtomicBool>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        let _ = self.tx.send(Event::Stop);
    }
}
impl Worker {
    fn start(
        key: SessionKey,
        tools: Tools,
        runtime: Arc<Runtime>,
        discovery: Arc<workspace::Discovery>,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let events = tx.clone();
        let done = Arc::new(AtomicBool::new(false));
        let stopped = done.clone();
        thread::spawn(move || {
            let session = runtime.starts.start(|| {
                ensure!(!done.load(Ordering::Acquire), "Startup cancelled");
                let workspace = Workspace::prepare(&key, &done, &discovery)?;
                ensure!(!done.load(Ordering::Acquire), "Startup cancelled");
                let client = LspClient::start(&tools, workspace.path(), &done, move |response| {
                    let _ = events.send(response.map_or(Event::Stop, Event::Response));
                })?;
                Ok(Session::new(client, workspace))
            });
            match session {
                Ok(mut session) => {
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
                    done.store(true, Ordering::Release);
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
            stopped,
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
            && self.replies[0].priority() == work.query.priority()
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
struct Session {
    client: LspClient,
    workspace: Workspace,
    opened: VecDeque<PathBuf>,
    cache: VecDeque<CachedHover>,
    pending: HashMap<u64, Pending>,
    sequence: u64,
}
impl Session {
    fn new(client: LspClient, workspace: Workspace) -> Self {
        Self {
            client,
            workspace,
            opened: Default::default(),
            cache: Default::default(),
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
            Query::Definition(_) if self.client.definition => "textDocument/definition",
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
        self.client.request(
            id,
            method,
            json!({"textDocument":{"uri":uri},"position":{"line":pos.line,"character":pos.utf16}}),
        )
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
            Query::Definition(_) => {
                let mut targets = definitions(result, &self.workspace, &pending);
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
                    if let Query::Definition(tx) = q {
                        let _ = tx.try_send(Ok(targets.clone()));
                    }
                }
            }
            Query::Warm(_) => unreachable!(),
        }
    }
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
