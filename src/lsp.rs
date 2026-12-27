//! Revision-scoped, read-only language services.
mod adapter;
pub mod install;
mod packages;
mod progress;
mod protocol;
mod sessions;
#[cfg(test)]
pub(crate) mod tests;
mod workspace;
pub use adapter::LanguageAdapter;
use anyhow::Result;
pub use progress::DefinitionProgress;
pub use sessions::ServerRegistry;
use std::{
    path::PathBuf,
    process::Child,
    sync::{Arc, Mutex, Weak},
};

type Children = Vec<Weak<Mutex<Child>>>;

#[derive(Clone)]
pub struct Tools {
    pub adapter: LanguageAdapter,
    pub version: String,
    pub managed: bool,
    #[cfg(test)]
    pub hover_requests: Arc<std::sync::atomic::AtomicUsize>,
    server: PathBuf,
    processes: Arc<Mutex<Option<Children>>>,
}

impl Tools {
    #[cfg(test)]
    pub fn new(server: PathBuf) -> Self {
        Self::at(
            LanguageAdapter::TypeScript,
            server,
            packages::TYPESCRIPT.into(),
            true,
        )
    }
    pub fn at(adapter: LanguageAdapter, server: PathBuf, version: String, managed: bool) -> Self {
        Self {
            server,
            adapter,
            version,
            managed,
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
            anyhow::bail!("Language server was removed")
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

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct SessionKey {
    revision: Revision,
    project: PathBuf,
    adapter: LanguageAdapter,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentKey {
    pub revision: Revision,
    pub path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub document: DocumentKey,
    pub position: Position,
    pub range: std::ops::Range<Position>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Definition {
    pub path: PathBuf,
    pub range: std::ops::Range<Position>,
}

pub(crate) fn byte_at_utf16(text: &str, offset: usize) -> Option<usize> {
    let mut units = 0;
    for (i, ch) in text.char_indices() {
        if units == offset {
            return Some(i);
        }
        units += ch.len_utf16();
        if units > offset {
            return None;
        }
    }
    (units == offset).then_some(text.len())
}

pub type HoverContent = Arc<Vec<crate::hover::Block>>;
pub type Reply<T> = async_channel::Receiver<Result<T, String>>;

pub trait HoverService {
    fn hover(&mut self, tools: &Tools, symbol: Symbol) -> Reply<HoverContent>;
}
pub trait DefinitionService {
    fn definitions(&mut self, tools: &Tools, symbol: Symbol) -> DefinitionRequest;
}

pub struct DefinitionRequest {
    pub reply: Reply<Vec<Definition>>,
    pub progress: DefinitionProgress,
}

impl DocumentKey {
    pub fn adapter(&self) -> Option<LanguageAdapter> {
        LanguageAdapter::detect(&self.path).map(|(a, _)| a)
    }
}
