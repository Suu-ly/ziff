//! Only visible, syntax-eligible scripts need semantic deprecation ranges.
//! A document's imports can change even if its own Git blob is unchanged.
use super::*;
use crate::{
    cards::CardFrame,
    lsp::{DocumentKey, LanguageAdapter, Revision, install::Status},
    snapshot::{Document, TabId},
    syntax::{
        HighlightTable,
        deprecated::{self, Mark, Marks},
    },
};
use std::collections::VecDeque;

const MAX_DOCUMENTS: usize = 64;
const CACHE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Diff(usize, Side),
    File(TabId),
}

struct Request {
    target: Target,
    key: DocumentKey,
    text: Arc<str>,
    language: tree_sitter::Language,
}

#[derive(Default)]
pub(super) struct Deprecations {
    visible: Vec<Target>,
    active: Vec<(Target, Arc<Marks>)>,
    cache: VecDeque<(DocumentKey, Arc<Marks>)>,
    task: Option<Task<()>>,
    generation: u64,
}

impl Deprecations {
    pub(super) fn pause(&mut self) {
        self.generation += 1;
        self.task = None;
        self.visible.clear();
    }

    pub(super) fn accept_revision(&mut self, review: &Review) {
        self.pause();
        self.active.clear();
        self.cache.retain(|(key, _)| {
            key.revision.repo == review.root
                && (key.revision.commit == review.head || key.revision.commit == review.base)
        });
    }

    fn cached(&mut self, target: Target, key: &DocumentKey) -> bool {
        let Some(index) = self.cache.iter().position(|(k, _)| k == key) else {
            return false;
        };
        let entry = self.cache.remove(index).unwrap();
        self.active.push((target, entry.1.clone()));
        self.cache.push_back(entry);
        true
    }

    fn insert(&mut self, target: Target, key: DocumentKey, marks: Marks) {
        let marks = Arc::new(marks);
        self.active.push((target, marks.clone()));
        if marks.bytes() > CACHE_BYTES {
            return;
        }
        let mut bytes = self.cache.iter().map(|(_, m)| m.bytes()).sum::<usize>() + marks.bytes();
        while bytes > CACHE_BYTES || self.cache.len() >= MAX_DOCUMENTS {
            let Some((_, old)) = self.cache.pop_front() else {
                return;
            };
            bytes -= old.bytes();
        }
        self.cache.push_back((key, marks));
    }
}

impl Viewer {
    pub(crate) fn observe_diff_scripts(&mut self, cards: &[CardFrame], cx: &mut Context<Self>) {
        let mut visible = Vec::new();
        for card in cards {
            let file = card.file;
            if self.collapsed.contains(&file) || self.previews.showing(file) {
                continue;
            }
            for side in [Side::Source, Side::Base] {
                if self
                    .syntax
                    .table(file, side)
                    .is_some_and(|t| t.script.is_some())
                {
                    visible.push(Target::Diff(file, side));
                }
            }
        }
        self.observe_scripts(visible, cx);
    }

    pub(crate) fn observe_file_script(&mut self, cx: &mut Context<Self>) {
        let visible = self
            .files
            .tab()
            .filter(|tab| {
                !self.files.cycling_tabs()
                    && tab.preview().is_none()
                    && self
                        .files
                        .highlight_table()
                        .is_some_and(|t| t.script.is_some())
            })
            .map(|tab| Target::File(tab.id))
            .into_iter()
            .collect();
        self.observe_scripts(visible, cx);
    }

    fn script(&self, target: Target) -> Option<Request> {
        let (path, commit, table, block) = match target {
            Target::Diff(file, side) => {
                let f = &self.review.files[file];
                let (path, commit) = match side {
                    Side::Base => (&f.before, &self.review.base),
                    Side::Source => (&f.path, &self.review.head),
                };
                let blocks = &self.search_index.0[file][usize::from(side == Side::Source)];
                (
                    path,
                    commit,
                    self.syntax.table(file, side)?,
                    blocks.first()?,
                )
            }
            Target::File(_) => {
                let tab = self.files.tab()?;
                let Document::Text(_, data) = tab.document.as_ref()? else {
                    return None;
                };
                (
                    &tab.path,
                    &self.review.head,
                    self.files.highlight_table()?,
                    data.index.0[0][1].first()?,
                )
            }
        };
        Some(Request {
            target,
            key: DocumentKey {
                revision: Revision {
                    repo: self.review.root.clone(),
                    commit: commit.clone(),
                },
                path: path.clone(),
            },
            language: table.script?.language.clone(),
            text: block.text.clone(),
        })
    }

    fn observe_scripts(&mut self, visible: Vec<Target>, cx: &mut Context<Self>) {
        if self.pending.is_some()
            || self.hover.link.clicked
            || self.definition_pending()
            || visible == self.hover.deprecations.visible
        {
            return;
        }
        let adapter = LanguageAdapter::TypeScript;
        if matches!(
            self.language_servers[&adapter].read(cx).status,
            Status::Missing | Status::Removed | Status::Failed(_)
        ) {
            return;
        }
        let state = &mut self.hover.deprecations;
        state.pause();
        state.active.clear();
        let generation = state.generation;
        state.visible.clone_from(&visible);
        let mut work = Vec::new();
        for target in visible {
            if let Some(request) = self.script(target)
                && !self.hover.deprecations.cached(target, &request.key)
            {
                work.push(request);
            }
        }
        // The diff list has already prepainted this frame. Redraw cache hits.
        if !self.files.enabled && !self.hover.deprecations.active.is_empty() {
            cx.notify();
        }
        if work.is_empty() {
            return;
        }
        self.hover.deprecations.task = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(super::hover::WARM_DELAY)
                .await;
            let Ok(Some(ready)) = view.update(cx, |v, cx| {
                if v.hover.deprecations.generation != generation {
                    return None;
                }
                v.server_ready(adapter, cx)
            }) else {
                return;
            };
            let Ok(tools) = ready.recv().await else {
                return;
            };
            // Keep only one background diagnostic request in flight per viewer.
            // Dropping this task closes the receiver and cancels the LSP request.
            for Request {
                target,
                key,
                text,
                language,
            } in work
            {
                let Ok(Some(rx)) = view.update(cx, |v, _| {
                    (v.hover.deprecations.generation == generation)
                        .then(|| v.hover.sessions.deprecated(&tools, key.clone()))
                }) else {
                    return;
                };
                let Ok(Ok(ranges)) = rx.recv().await else {
                    continue;
                };
                let marks = cx
                    .background_executor()
                    .spawn(async move { deprecated::references(&text, &language, &ranges) })
                    .await;
                let _ = view.update(cx, |v, cx| {
                    let state = &mut v.hover.deprecations;
                    if state.generation == generation {
                        state.insert(target, key, marks);
                        cx.notify();
                    }
                });
            }
        }));
    }

    pub(crate) fn deprecated_on_line(
        &self,
        mode: WorkspaceMode,
        file: usize,
        side: Side,
        line: &git::Line,
    ) -> [&[Mark]; 2] {
        let (target, table): (Target, Option<&HighlightTable>) = match mode {
            WorkspaceMode::Diff => (Target::Diff(file, side), self.syntax.table(file, side)),
            WorkspaceMode::File => {
                let Some(tab) = self.files.tab() else {
                    return [&[]; 2];
                };
                (Target::File(tab.id), self.files.highlight_table())
            }
        };
        let Some(table) = table.filter(|t| t.script.is_some()) else {
            return [&[]; 2];
        };
        let Some(row) = side.number(line).and_then(|n| n.checked_sub(1)) else {
            return [&[]; 2];
        };
        let references = self
            .hover
            .deprecations
            .active
            .iter()
            .find(|(id, _)| *id == target)
            .map_or(&[][..], |(_, marks)| marks.line(row));
        [table.declarations.line(row), references]
    }
}
