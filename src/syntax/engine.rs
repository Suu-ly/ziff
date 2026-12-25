//! Parse an immutable source once. Query byte ranges against that tree so a
//! viewport starting inside a comment or template retains the opening context.
use super::{Grammar, embedded, grammar, typescript};
use crate::{git::Tokens, search::Block};
use std::{
    cell::RefCell,
    ops::Range,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use tree_sitter::{Parser, QueryCursor, StreamingIterator, Tree};

#[derive(Default)]
struct Worker {
    parser: Parser,
    cursor: QueryCursor,
}
thread_local! { static WORKER: RefCell<Worker> = RefCell::default(); }

pub(super) struct Budget<'a> {
    deadline: Instant,
    cancelled: &'a AtomicBool,
}
impl<'a> Budget<'a> {
    pub fn new(cancelled: &'a AtomicBool, duration: Duration) -> Self {
        Self {
            deadline: Instant::now() + duration,
            cancelled,
        }
    }
    pub fn stopped(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed) || Instant::now() >= self.deadline
    }
}

fn parse_layer(
    parser: &mut Parser,
    request: &Request,
    ranges: &[tree_sitter::Range],
) -> Option<Tree> {
    parser.reset();
    parser.set_language(&request.grammar.language).ok()?;
    // An omitted interpolation can turn "SELECT {name} FROM" into invalid
    // SQL. Supply an identifier in each gap without shifting any source byte.
    let mut masked = Vec::new();
    let mut included = Vec::new();
    if request.grammar.language_name == "sql" && ranges.len() > 1 {
        let first = ranges[0];
        let last = *ranges.last()?;
        included.push(tree_sitter::Range {
            end_byte: last.end_byte,
            end_point: last.end_point,
            ..first
        });
        masked.extend_from_slice(&request.source.as_bytes()[first.start_byte..last.end_byte]);
        for pair in ranges.windows(2) {
            let gap = &mut masked
                [pair[0].end_byte - first.start_byte..pair[1].start_byte - first.start_byte];
            for b in gap.iter_mut() {
                if *b != b'\n' {
                    *b = b' ';
                }
            }
            if let Some(b) = gap.first_mut() {
                *b = b'x';
            }
        }
        parser.set_included_ranges(&included).ok()?;
    } else {
        parser.set_included_ranges(ranges).ok()?;
    }
    let mut stop = |_: &tree_sitter::ParseState| request.budget.stopped();
    parser.parse_with_options(
        &mut |offset, _| {
            if masked.is_empty() {
                request.source.as_bytes().get(offset..).unwrap_or_default()
            } else {
                masked
                    .get(offset.saturating_sub(ranges[0].start_byte)..)
                    .unwrap_or_default()
            }
        },
        None,
        Some(tree_sitter::ParseOptions::new().progress_callback(&mut stop)),
    )
}

pub(super) struct Request<'a> {
    pub source: &'a str,
    pub grammar: &'a Grammar,
    pub budget: &'a Budget<'a>,
}

pub(super) fn parse(request: &Request) -> Option<Tree> {
    WORKER.with_borrow_mut(|w| parse_layer(&mut w.parser, request, &[]))
}

const PLAIN: u16 = u16::MAX;
const MAX_LAYERS: usize = 512;
const MAX_DEPTH: usize = 6;

// Scratch space is proportional to the requested bytes, never the full tree.
// Later (more specific) captures override earlier ones in the same region.
struct Window {
    bytes: Range<usize>,
    roles: Vec<u16>,
    layers: usize,
}
impl Window {
    fn paint(&mut self, range: Range<usize>, id: u16) {
        let first = range.start.max(self.bytes.start);
        let last = range.end.min(self.bytes.end);
        if first < last {
            self.roles[first - self.bytes.start..last - self.bytes.start].fill(id);
        }
    }

    fn lines(&self, block: &Block, rows: Range<usize>) -> Vec<Tokens> {
        rows.map(|row| {
            let mut tokens = Tokens::new();
            let line = block.range(row);
            let mut start = line.start;
            let limit = line.end.min(self.bytes.end);
            while start < limit {
                let role = self.roles[start - self.bytes.start];
                let mut end = start + 1;
                while end < limit && self.roles[end - self.bytes.start] == role {
                    end += 1;
                }
                if role != PLAIN {
                    let range = start - line.start..end - line.start;
                    let role = usize::from(role);
                    tokens.push((range, role));
                }
                start = end;
            }
            tokens
        })
        .collect()
    }
}

struct Layer<'a> {
    request: Request<'a>,
    tree: &'a Tree,
    ranges: &'a [tree_sitter::Range],
    depth: usize,
}

impl Layer<'_> {
    fn paint(&self, window: &mut Window, range: Range<usize>, code: u16) {
        if self.ranges.len() < 2 {
            window.paint(range, code);
        } else {
            // Multiple fragments in a single string share a parse, while
            // interpolated expressions belong to the enclosing language.
            for part in self.ranges {
                window.paint(
                    range.start.max(part.start_byte)..range.end.min(part.end_byte),
                    code,
                );
            }
        }
    }

    fn capture(&self, cursor: &mut QueryCursor, window: &mut Window) -> Vec<embedded::Region> {
        let request = &self.request;
        let tree = self.tree;
        let rules = request.grammar.rules();
        let query = &rules.query;
        let profile = request.grammar.language_name;
        let offset = grammar::offset(profile);
        cursor.set_byte_range(window.bytes.clone());
        let mut stop = |_: &tree_sitter::QueryCursorState| request.budget.stopped();
        let options = tree_sitter::QueryCursorOptions::new().progress_callback(&mut stop);
        let mut captures = cursor.captures_with_options(
            query,
            tree.root_node(),
            request.source.as_bytes(),
            options,
        );
        let mut scopes = Vec::<(usize, usize)>::new();
        let mut children = Vec::new();
        while let Some((m, index)) = captures.next() {
            let capture = m.captures[*index];
            let node = capture.node;
            let n = capture.index as usize;
            let key = query.capture_names()[n];
            if key.starts_with("embed.") {
                if self.depth < MAX_DEPTH
                    && children.len() < MAX_LAYERS
                    && let Some(child) = embedded::region(key, node, request.source)
                {
                    children.push(child);
                }
                continue;
            }
            let Some(mut id) = rules.roles[n] else {
                continue;
            };
            while scopes
                .last()
                .is_some_and(|(end, _)| *end <= node.start_byte())
            {
                scopes.pop();
            }
            if id >= grammar::STRIDE {
                scopes.push((node.end_byte(), id));
                self.paint(window, node.byte_range(), PLAIN);
                continue;
            }
            if matches!(profile, "tsx" | "jsx" | "js") && embedded::component_part(node) {
                id = typescript::lookup("type.component").unwrap();
            }
            if let Some(&(_, context)) = scopes.last() {
                id = typescript::resolve(id, context);
            }
            let code = (offset + id) as u16;
            if key == "constant.entity" && node.byte_range().len() > 2 {
                let delimiter = (offset + typescript::lookup("punctuation.entity").unwrap()) as u16;
                window.paint(node.byte_range(), delimiter);
                window.paint(node.start_byte() + 1..node.end_byte() - 1, code);
            } else {
                self.paint(window, node.byte_range(), code);
            }
        }
        children
    }
}

impl Window {
    // Parse quoted code at its own columns, including any nested languages.
    // Only copy the requested bytes back, leaving Markdown prefixes intact.
    fn highlight_fence(
        &mut self,
        source: &str,
        parts: &[tree_sitter::Range],
        highlight: impl FnOnce(&str, &mut Window),
    ) {
        let mut text = String::new();
        let mut spans = Vec::new();
        for part in parts {
            let start = part.start_byte.max(self.bytes.start);
            let end = part.end_byte.min(self.bytes.end);
            if start < end {
                let local = text.len() + (start - part.start_byte);
                spans.push((local, start - self.bytes.start..end - self.bytes.start));
            }
            text.push_str(&source[part.start_byte..part.end_byte]);
        }
        let (Some((first, _)), Some((last, range))) = (spans.first(), spans.last()) else {
            return;
        };
        let bytes = *first..last + range.len();
        let mut code = Window {
            roles: vec![PLAIN; bytes.len()],
            bytes,
            layers: self.layers,
        };
        highlight(&text, &mut code);
        self.layers = code.layers;
        for (local, range) in spans {
            let start = local - code.bytes.start;
            let end = start + range.len();
            self.roles[range].copy_from_slice(&code.roles[start..end]);
        }
    }
}

impl Worker {
    fn query(&mut self, layer: Layer, window: &mut Window) {
        for child in layer.capture(&mut self.cursor, window) {
            if layer.request.budget.stopped() || window.layers >= MAX_LAYERS {
                break;
            }
            window.layers += 1;
            if let Some(grammar) = child.grammar {
                let mut highlight =
                    |source: &str, ranges: &[tree_sitter::Range], target: &mut Window| {
                        let request = Request {
                            source,
                            grammar,
                            budget: layer.request.budget,
                        };
                        if let Some(tree) = parse_layer(&mut self.parser, &request, ranges) {
                            self.query(
                                Layer {
                                    request,
                                    tree: &tree,
                                    ranges,
                                    depth: layer.depth + 1,
                                },
                                target,
                            );
                        }
                    };
                if child.split_fence {
                    window.highlight_fence(layer.request.source, &child.parts, |text, code| {
                        highlight(text, &[], code)
                    });
                } else {
                    highlight(layer.request.source, &child.parts, window);
                }
            } else {
                for (range, role) in child.fallback {
                    window.paint(range, role as u16);
                }
            }
        }
    }
}

pub(super) fn query(
    block: &Block,
    tree: &Tree,
    request: Request,
    rows: Range<usize>,
) -> Vec<Tokens> {
    if rows.is_empty() {
        return Vec::new();
    }
    let bytes = block.range(rows.start).start..block.range(rows.end - 1).end;
    let mut window = Window {
        roles: vec![PLAIN; bytes.len()],
        bytes,
        layers: 0,
    };
    WORKER.with_borrow_mut(|worker| {
        worker.query(
            Layer {
                request,
                tree,
                ranges: &[],
                depth: 0,
            },
            &mut window,
        )
    });
    window.lines(block, rows)
}

pub(super) fn highlight(block: &Block, grammar: &Grammar) -> Vec<Tokens> {
    grammar.rules();
    let cancelled = AtomicBool::new(false);
    let budget = Budget::new(&cancelled, Duration::from_secs(2));
    let request = Request {
        source: &block.text,
        grammar,
        budget: &budget,
    };
    let Some(tree) = parse(&request) else {
        return Vec::new();
    };
    query(block, &tree, request, 0..block.rows.len())
}
