//! Revision-specific TypeScript hover sessions. Git and protocol I/O run off the UI thread.
pub mod document;
pub mod install;
mod protocol;
mod workspace;

use anyhow::Result;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    process::Child,
    sync::{Arc, Mutex, Weak, mpsc},
    thread,
};
use url::Url;

#[derive(Clone)]
pub struct Tools {
    #[cfg(test)]
    pub hover_requests: Arc<std::sync::atomic::AtomicUsize>,
    server: PathBuf,
    processes: Arc<Mutex<Option<Vec<Weak<Mutex<Child>>>>>>,
}

impl Tools {
    pub fn new(server: PathBuf) -> Self {
        Self {
            server,
            #[cfg(test)]
            hover_requests: Default::default(),
            processes: Arc::new(Mutex::new(Some(Vec::new()))),
        }
    }

    fn register(&self, child: &Arc<Mutex<Child>>) -> Result<()> {
        let mut processes = self.processes.lock().unwrap();
        if let Some(children) = processes.as_mut() {
            children.retain(|p| p.strong_count() > 0);
            children.push(Arc::downgrade(child));
            Ok(())
        } else {
            let mut child = child.lock().unwrap();
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("TypeScript server was removed")
        }
    }

    pub fn stop(&self) {
        for child in self
            .processes
            .lock()
            .unwrap()
            .take()
            .into_iter()
            .flatten()
            .filter_map(|p| p.upgrade())
        {
            let _ = child.lock().unwrap().kill();
        }
    }
}

pub fn language(path: &Path) -> Option<&'static str> {
    Some(
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "ts" | "mts" | "cts" => "typescript",
            "tsx" => "typescriptreact",
            "js" | "mjs" | "cjs" => "javascript",
            "jsx" => "javascriptreact",
            _ => return None,
        },
    )
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Revision {
    pub repo: PathBuf,
    pub commit: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize)]
pub struct Position {
    pub line: usize,
    #[serde(rename = "character")]
    pub utf16: usize,
}

pub struct Request {
    pub path: PathBuf,
    pub position: Option<Position>,
    pub symbol: Option<std::ops::Range<Position>>,
}

type Reply = async_channel::Receiver<Result<Option<String>>>;
type Work = (Request, async_channel::Sender<Result<Option<String>>>);

#[derive(Default)]
pub struct Sessions(HashMap<Revision, mpsc::Sender<Work>>);

impl Sessions {
    pub fn retain(&mut self, repo: &Path, commits: [&str; 2]) {
        self.0
            .retain(|key, _| key.repo == repo && commits.contains(&key.commit.as_str()));
    }

    pub fn request(&mut self, revision: Revision, tools: &Tools, request: Request) -> Reply {
        let worker = self.0.entry(revision.clone()).or_insert_with(|| {
            let (tx, rx) = mpsc::channel::<Work>();
            let tools = tools.clone();
            thread::spawn(move || {
                let mut server = None;
                for (request, reply) in rx {
                    if reply.is_closed() {
                        continue;
                    }
                    let result = Session::answer(&mut server, &revision, &tools, request);
                    if result.is_err() {
                        server = None;
                    }
                    let _ = reply.try_send(result);
                }
            });
            tx
        });
        let (tx, rx) = async_channel::bounded(1);
        let _ = worker.send((request, tx));
        rx
    }
}

struct Session {
    client: protocol::Client,
    workspace: workspace::Workspace,
    opened: HashSet<PathBuf>,
    cache: VecDeque<CachedHover>,
}

struct CachedHover {
    path: PathBuf,
    start: Position,
    end: Position,
    queried: Position,
    text: Option<String>,
}

impl Session {
    fn answer(
        slot: &mut Option<Self>,
        revision: &Revision,
        tools: &Tools,
        request: Request,
    ) -> Result<Option<String>> {
        let Some(lang) = language(&request.path) else {
            return Ok(None);
        };
        if slot.as_ref().is_some_and(|s| !s.workspace.still_current()) {
            *slot = None;
        }
        let session = match slot {
            Some(session) => session,
            None => slot.insert(Self::start(workspace::Workspace::open(revision)?, tools)?),
        };
        let answer = session.lookup(revision, &request, lang)?;
        if session.workspace.still_current() {
            return Ok(answer);
        }
        // A checkout changed while the server was reading imports. Answer from the Git objects.
        let isolated = slot.insert(Self::start(
            workspace::Workspace::snapshot(revision)?,
            tools,
        )?);
        isolated.lookup(revision, &request, lang)
    }

    fn lookup(
        &mut self,
        revision: &Revision,
        request: &Request,
        lang: &str,
    ) -> Result<Option<String>> {
        let uri = self.open_document(revision, &request.path, lang)?;
        let Some(pos) = request.position else {
            return Ok(None);
        };
        if let Some(hit) = self.cache.iter().find(|h| {
            h.path == request.path && (h.queried == pos || (h.start <= pos && pos < h.end))
        }) {
            return Ok(hit.text.clone());
        }
        let result = self.client.request(
            "textDocument/hover",
            json!({
                "textDocument": {"uri": uri.as_str()},
                "position": {"line": pos.line, "character": pos.utf16}
            }),
        )?;
        let text = markdown(&result["contents"]);
        let range = &result["range"];
        let start = serde_json::from_value(range["start"].clone())
            .unwrap_or_else(|_| request.symbol.as_ref().map_or(pos, |r| r.start));
        let end = serde_json::from_value(range["end"].clone())
            .unwrap_or_else(|_| request.symbol.as_ref().map_or(pos, |r| r.end));
        if self.cache.len() == 128 {
            self.cache.pop_front();
        }
        self.cache.push_back(CachedHover {
            path: request.path.clone(),
            start,
            end,
            queried: pos,
            text: text.clone(),
        });
        Ok(text)
    }

    fn start(workspace: workspace::Workspace, tools: &Tools) -> Result<Self> {
        let client = protocol::Client::start(tools, workspace.path())?;
        Ok(Self {
            client,
            workspace,
            opened: Default::default(),
            cache: VecDeque::new(),
        })
    }

    fn open_document(&mut self, revision: &Revision, path: &Path, language: &str) -> Result<Url> {
        let uri = Url::from_file_path(self.workspace.path().join(path))
            .map_err(|_| anyhow::anyhow!("Invalid document path"))?;
        if !self.opened.contains(path) {
            let repo = git2::Repository::open(&revision.repo)?;
            let tree = repo.revparse_single(&revision.commit)?.peel_to_tree()?;
            let blob = repo.find_blob(tree.get_path(path)?.id())?;
            let text = std::str::from_utf8(blob.content())?;
            self.client.notify(
                "textDocument/didOpen",
                json!({"textDocument": {
                    "uri": uri.as_str(), "languageId": language, "version": 1, "text": text
                }}),
            )?;
            self.opened.insert(path.to_owned());
        }
        Ok(uri)
    }
}

fn markdown(value: &Value) -> Option<String> {
    let text = if let Some(parts) = value.as_array() {
        parts
            .iter()
            .filter_map(markdown)
            .collect::<Vec<_>>()
            .join("\n\n")
    } else if let Some(language) = value["language"].as_str() {
        format!("```{language}\n{}\n```", value["value"].as_str()?)
    } else if value["kind"] == "plaintext" {
        let text = value["value"].as_str()?;
        return (!text.trim().is_empty()).then(|| {
            text.lines()
                .map(|l| format!("    {l}"))
                .collect::<Vec<_>>()
                .join("\n")
        });
    } else {
        value
            .as_str()
            .or_else(|| value["value"].as_str())?
            .to_owned()
    };
    (!text.trim().is_empty()).then_some(text)
}

pub enum Block {
    Prose(String),
    Rich(document::DocBlock),
    Code(Vec<crate::git::Line>),
}

pub fn blocks(text: &str) -> Vec<Block> {
    use markdown::mdast::Node;
    let Ok(Node::Root(root)) = markdown::to_mdast(text, &markdown::ParseOptions::gfm()) else {
        return vec![Block::Prose(text.to_owned())];
    };
    let mut result = Vec::new();
    let mut start = 0;
    let refs = root
        .children
        .iter()
        .filter_map(|n| match n {
            Node::Definition(d) => Some((d.identifier.clone(), d.url.clone())),
            _ => None,
        })
        .collect();
    for node in &root.children {
        let Some(pos) = node.position() else {
            continue;
        };
        let block = match node {
            Node::Code(code) => Block::Code(crate::syntax::highlight_snippet(
                &code.value,
                code.lang.as_deref().unwrap_or(""),
            )),
            node if document::needs_styled_inlines(node) => {
                Block::Rich(document::block(node, text, &refs))
            }
            _ => continue,
        };
        if let prose = text[start..pos.start.offset].trim()
            && !prose.is_empty()
        {
            result.push(Block::Prose(prose.to_owned()));
        }
        result.push(block);
        start = pos.end.offset;
    }
    if let prose = text[start..].trim()
        && !prose.is_empty()
    {
        result.push(Block::Prose(prose.to_owned()));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hover_contents_keep_documentation_and_themeable_code() {
        for empty in [
            Value::Null,
            json!(""),
            json!([]),
            json!({"kind":"markdown", "value":" "}),
        ] {
            assert!(markdown(&empty).is_none());
        }
        let text = markdown(&json!([{"language":"typescript","value":"const mode: string"}, "**Mode** documentation."])).unwrap();
        let contents = blocks(&text);
        assert!(
            matches!(&contents[..], [Block::Code(lines), Block::Prose(doc)]
            if !lines[0].tokens.is_empty() && doc == "**Mode** documentation.")
        );
        for (path, id) in [
            ("view.TSX", "typescriptreact"),
            ("view.jsx", "javascriptreact"),
            ("main.mts", "typescript"),
            ("main.cjs", "javascript"),
        ] {
            assert_eq!(language(Path::new(path)), Some(id));
        }
        assert_eq!(language(Path::new("docs.md")), None);
    }
}
