pub(crate) mod deprecated;
#[cfg(test)]
use crate::git::File;
use crate::git::{Kind, Line, Tokens};
use crate::store::Side;
use std::path::Path;
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock},
};
use tree_sitter_highlight::{HighlightConfiguration, HighlightEvent, Highlighter};

pub const CAPTURES: &[&str] = &[
    "comment",
    "string",
    "string.special",
    "keyword",
    "operator",
    "function",
    "function.method",
    "type",
    "constructor",
    "number",
    "constant",
    "constant.builtin",
    "property",
    "tag",
    "attribute",
    "variable.builtin",
    "punctuation",
    "text.title",
    "text.emphasis",
    "text.strong",
    "text.uri",
    "text.reference",
    "text.literal",
    "boolean",
    "label",
];
// The block parser gives punctuation inside inline spans its own child nodes.
// Pass those delimiters to the inline parser so it can recognize emphasis and links.
const MARKDOWN_INJECTIONS: &str = r#"
((inline) @injection.content
 (#set! injection.language "markdown_inline")
 (#set! injection.include-children))
(fenced_code_block
 (info_string (language) @injection.language)
 (code_fence_content) @injection.content)
((html_block) @injection.content (#set! injection.language "html"))
((minus_metadata) @injection.content (#set! injection.language "yaml"))
"#;

type Grammars = HashMap<&'static str, Arc<HighlightConfiguration>>;
static GRAMMARS: LazyLock<Grammars> = LazyLock::new(|| {
    let mut map = HashMap::new();
    let ts = format!(
        "{}\n{}",
        tree_sitter_javascript::HIGHLIGHT_QUERY,
        tree_sitter_typescript::HIGHLIGHTS_QUERY
    );
    let jsx = format!(
        "{}\n{}",
        tree_sitter_javascript::HIGHLIGHT_QUERY,
        tree_sitter_javascript::JSX_HIGHLIGHT_QUERY
    );
    let tsx = format!("{ts}\n{}", tree_sitter_javascript::JSX_HIGHLIGHT_QUERY);
    for (extensions, language, query) in [
        (
            &["ts", "mts", "cts"][..],
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
            ts.as_str(),
        ),
        (
            &["tsx"][..],
            tree_sitter_typescript::LANGUAGE_TSX,
            tsx.as_str(),
        ),
        (
            &["js", "mjs", "cjs", "jsx"][..],
            tree_sitter_javascript::LANGUAGE,
            jsx.as_str(),
        ),
        (
            &["css", "scss", "less"][..],
            tree_sitter_css::LANGUAGE,
            tree_sitter_css::HIGHLIGHTS_QUERY,
        ),
        (
            &["py", "pyi", "python"][..],
            tree_sitter_python::LANGUAGE,
            tree_sitter_python::HIGHLIGHTS_QUERY,
        ),
        (
            &["md", "markdown"][..],
            tree_sitter_md::LANGUAGE,
            tree_sitter_md::HIGHLIGHT_QUERY_BLOCK,
        ),
        (
            &["markdown_inline"][..],
            tree_sitter_md::INLINE_LANGUAGE,
            tree_sitter_md::HIGHLIGHT_QUERY_INLINE,
        ),
        (
            &["swift"][..],
            tree_sitter_swift::LANGUAGE,
            tree_sitter_swift::HIGHLIGHTS_QUERY,
        ),
        (
            &["go"][..],
            tree_sitter_go::LANGUAGE,
            tree_sitter_go::HIGHLIGHTS_QUERY,
        ),
        (
            &["kt", "kts", "kotlin"][..],
            tree_sitter_kotlin_ng::LANGUAGE,
            include_str!("../assets/queries/kotlin.scm"),
        ),
        (
            &["rs"][..],
            tree_sitter_rust::LANGUAGE,
            tree_sitter_rust::HIGHLIGHTS_QUERY,
        ),
        (
            &["json", "jsonc"][..],
            tree_sitter_json::LANGUAGE,
            tree_sitter_json::HIGHLIGHTS_QUERY,
        ),
        (
            &["html", "htm", "svg"][..],
            tree_sitter_html::LANGUAGE,
            tree_sitter_html::HIGHLIGHTS_QUERY,
        ),
        (
            &["yaml", "yml"][..],
            tree_sitter_yaml::LANGUAGE,
            tree_sitter_yaml::HIGHLIGHTS_QUERY,
        ),
        (
            &["sh", "bash", "zsh"][..],
            tree_sitter_bash::LANGUAGE,
            tree_sitter_bash::HIGHLIGHT_QUERY,
        ),
    ] {
        let injections = match extensions[0] {
            "md" => MARKDOWN_INJECTIONS,
            "markdown_inline" => tree_sitter_md::INJECTION_QUERY_INLINE,
            _ => "",
        };
        let mut config =
            HighlightConfiguration::new(language.into(), extensions[0], query, injections, "")
                .unwrap_or_else(|e| {
                    panic!("Invalid bundled {} highlight query: {e}", extensions[0])
                });
        config.configure(CAPTURES);
        let config = Arc::new(config);
        for ext in extensions {
            map.insert(*ext, config.clone());
        }
    }
    map
});
fn language<'a>(
    path: &Path,
    lines: impl Iterator<Item = &'a str> + Clone,
) -> Option<&'static Arc<HighlightConfiguration>> {
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
    let key = match name {
        ".prettierrc" => {
            if is_json_container(lines) {
                "json"
            } else {
                "yaml"
            }
        }
        ".babelrc" | ".swcrc" | ".eslintrc" | ".stylelintrc" | "deno.lock" | "flake.lock" => "json",
        name if name.ends_with(".json.dist") => "json",
        ".bashrc" | ".bash_profile" | ".bash_login" | ".bash_logout" | ".bash_aliases"
        | ".profile" => "bash",
        _ => {
            if let Some(ext) = path.extension().and_then(|s| s.to_str())
                && let Some(grammar) = GRAMMARS.get(ext.to_ascii_lowercase().as_str())
            {
                return Some(grammar);
            }
            script_language(lines.clone().next())
                .or_else(|| is_json_container(lines.clone()).then_some("json"))
                .or_else(|| is_yaml_document(lines).then_some("yaml"))?
        }
    };
    GRAMMARS.get(key)
}

fn is_json_container<'a>(lines: impl Iterator<Item = &'a str> + Clone) -> bool {
    let first = lines.clone().map(str::trim_start).find(|s| !s.is_empty());
    if !first.is_some_and(|s| s.starts_with(['{', '['])) {
        return false;
    }
    let document: String = lines.flat_map(|line| [line, "\n"]).collect();
    serde_json::from_str::<serde::de::IgnoredAny>(&document).is_ok()
}

pub(crate) fn named_nodes(
    root: tree_sitter::Node<'_>,
) -> impl Iterator<Item = tree_sitter::Node<'_>> {
    let mut cursor = root.walk();
    let mut done = false;
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        let n = cursor.node();
        if !cursor.goto_first_child() {
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    done = true;
                    break;
                }
            }
        }
        Some(n)
    })
    .filter(|node| node.is_named())
}

fn is_yaml_document<'a>(lines: impl Iterator<Item = &'a str> + Clone) -> bool {
    if lines
        .clone()
        .next()
        .is_some_and(|line| line.starts_with("#!"))
    {
        return false;
    }
    let Some(first) = lines
        .clone()
        .map(str::trim)
        .find(|s| !s.is_empty() && !s.starts_with('#'))
    else {
        return false;
    };
    let marked = first == "---" || first.starts_with("--- ");
    if first.starts_with(['{', '['])
        || !(marked || first.starts_with("- ") || first.contains(": ") || first.ends_with(':'))
    {
        return false;
    }
    let text: String = lines.flat_map(|line| [line, "\n"]).collect();
    let mut parser = tree_sitter::Parser::new();
    if parser
        .set_language(&tree_sitter_yaml::LANGUAGE.into())
        .is_err()
    {
        return false;
    }
    let Some(tree) = parser.parse(&text, None) else {
        return false;
    };
    let root = tree.root_node();
    if root.has_error() {
        return false;
    }
    // Empty values are legal YAML, but too easy to confuse with unfinished text.
    let mut entries = 0;
    let mut structured = marked;
    for node in named_nodes(root) {
        match node.kind() {
            "document"
                if !node
                    .named_children(&mut node.walk())
                    .any(|n| n.kind() == "block_node") =>
            {
                return false;
            }
            "block_mapping_pair" => {
                let (Some(key), Some(value)) = (
                    node.child_by_field_name("key"),
                    node.child_by_field_name("value"),
                ) else {
                    return false;
                };
                let key = &text[key.byte_range()];
                let value = &text[value.byte_range()];
                structured |= key.starts_with(char::is_lowercase)
                    && key
                        .chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
                    && !value.contains(char::is_whitespace);
                entries += 1;
            }
            "block_sequence_item" => {
                if !node
                    .named_children(&mut node.walk())
                    .any(|n| n.kind() != "comment")
                {
                    return false;
                }
                entries += 1;
            }
            "boolean_scalar"
            | "integer_scalar"
            | "float_scalar"
            | "null_scalar"
            | "flow_sequence"
            | "flow_mapping"
            | "block_scalar"
            | "double_quote_scalar"
            | "single_quote_scalar" => structured = true,
            _ => {}
        }
    }
    entries > 1 || (entries == 1 && structured)
}

fn script_language(first_line: Option<&str>) -> Option<&'static str> {
    let mut words = first_line?.strip_prefix("#!")?.split_ascii_whitespace();
    let basename = |s: &str| {
        Path::new(s)
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_owned)
    };
    let mut interpreter = basename(words.next()?)?;
    if interpreter == "env" {
        interpreter = basename(words.find(|s| !s.starts_with('-') && !s.contains('='))?)?;
    }
    matches!(interpreter.as_str(), "sh" | "bash").then_some("bash")
}

const MAX_SYNTAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_LINE_BYTES: usize = 32 * 1024;
const CACHE_BYTES: usize = 32 * 1024 * 1024;

pub(crate) type TokenTable = Arc<HighlightTable>;
#[derive(Default)]
pub(crate) struct HighlightTable {
    pub tokens: Vec<Tokens>,
    pub declarations: deprecated::Marks,
    pub script: Option<&'static HighlightConfiguration>,
}
#[derive(Default)]
pub struct Cache {
    items: std::collections::VecDeque<((String, String), TokenTable, usize)>,
    bytes: usize,
}
impl Cache {
    fn get(&mut self, key: &(String, String)) -> Option<TokenTable> {
        let ix = self.items.iter().position(|(k, _, _)| k == key)?;
        let entry = self.items.remove(ix)?;
        let table = entry.1.clone();
        self.items.push_back(entry);
        Some(table)
    }
    fn insert(&mut self, key: (String, String), table: TokenTable) {
        let bytes = table.tokens.capacity() * size_of::<Tokens>()
            + table.declarations.bytes()
            + table
                .tokens
                .iter()
                .map(|line| line.capacity() * size_of::<(std::ops::Range<usize>, usize)>())
                .sum::<usize>()
            + key.0.capacity()
            + key.1.capacity()
            + 128;
        if bytes > CACHE_BYTES {
            return;
        }
        while self.bytes + bytes > CACHE_BYTES || self.items.len() >= 512 {
            if let Some((_, _, cost)) = self.items.pop_front() {
                self.bytes -= cost;
            }
        }
        self.bytes += bytes;
        self.items.push_back((key, table, bytes));
    }
}
pub type SharedCache = Arc<std::sync::Mutex<Cache>>;

#[derive(Default)]
pub struct DiffTokens([Option<TokenTable>; 2]);

impl DiffTokens {
    pub(crate) fn table(&self, side: Side) -> Option<&HighlightTable> {
        self.0[usize::from(side == Side::Source)].as_deref()
    }

    pub fn line(&self, side: Side, line: &Line) -> &[(std::ops::Range<usize>, usize)] {
        let Some(n) = side.number(line) else {
            return &[];
        };
        self.table(side)
            .and_then(|t| t.tokens.get(n - 1))
            .map_or(&[], Vec::as_slice)
    }
}

pub struct DiffJob {
    pub index: Arc<crate::search::Index>,
    pub file: usize,
    pub paths: [std::path::PathBuf; 2],
    pub versions: String,
}
impl DiffJob {
    pub fn run(&self, cache: &SharedCache) -> DiffTokens {
        let mut tables = DiffTokens::default();
        let mut versions = self.versions.split_ascii_whitespace().skip(2);
        for (i, blocks) in self.index.0[self.file].iter().enumerate() {
            let oid = versions.next();
            let [block] = blocks.as_slice() else { continue };
            tables.0[i] = highlight_block(&self.paths[i], block, oid, cache);
        }
        tables
    }
}

fn grammar(path: &Path, block: &crate::search::Block) -> Option<&'static HighlightConfiguration> {
    if block.text.len() > MAX_SYNTAX_BYTES || block.lines().any(|line| line.len() > MAX_LINE_BYTES)
    {
        return None;
    }
    language(path, block.lines()).map(AsRef::as_ref)
}

pub(crate) fn highlight_block(
    path: &Path,
    block: &crate::search::Block,
    oid: Option<&str>,
    cache: &SharedCache,
) -> Option<TokenTable> {
    let config = grammar(path, block)?;
    let key = oid.map(|id| (id.to_owned(), config.language_name.clone()));
    if let Some(k) = &key
        && let Some(table) = cache.lock().unwrap().get(k)
    {
        return Some(table);
    }
    let script = matches!(config.language_name.as_str(), "js" | "ts" | "tsx").then_some(config);
    let table = Arc::new(HighlightTable {
        tokens: tokenize(block, config),
        declarations: script
            .map(|config| deprecated::declarations(&block.text, &config.language))
            .unwrap_or_default(),
        script,
    });
    if let Some(key) = key {
        let mut entries = cache.lock().unwrap();
        // A tab and the diff may have finished the same blob concurrently.
        if let Some(existing) = entries.get(&key) {
            return Some(existing);
        }
        entries.insert(key, table.clone());
    }
    Some(table)
}

#[cfg(test)]
pub fn highlight(file: &mut File) {
    let index = Arc::new(crate::search::Index::new(std::slice::from_ref(file)));
    let job = DiffJob {
        index,
        file: 0,
        paths: [file.before.clone(), file.path.clone()],
        versions: file.versions.clone(),
    };
    let tables = job.run(&Default::default());
    for line in &mut file.lines {
        let old = tables.line(Side::Base, line).to_vec();
        let new = tables.line(Side::Source, line).to_vec();
        if line.new.is_none() {
            line.tokens = old;
        } else {
            line.base_tokens = (line.old.is_some() && old != new).then(|| old.into_boxed_slice());
            line.tokens = new;
        }
    }
}

pub static FONT_SAMPLE: LazyLock<Vec<crate::git::Line>> = LazyLock::new(|| {
    let snippet = r#"type Review = {
  done: number; total: number;
  reviewerLogin: string;
};

function ReviewProgress(r: Review) {
  const ratio = r.total > 0
    ? r.done / r.total : 0;
  const pct = Math.round(
    Math.min(1, ratio) * 100,
  );
  return <output aria-live="polite">
    @{r.reviewerLogin} &middot; {pct}%
  </output>;
}"#;
    highlight_snippet(snippet, "tsx")
});

pub fn highlight_snippet(snippet: &str, language: &str) -> Vec<Line> {
    let mut lines: Vec<_> = snippet
        .lines()
        .enumerate()
        .map(|(i, text)| crate::git::Line {
            kind: Kind::Add,
            old: None,
            new: Some(i + 1),
            text: text.into(),
            has_newline: false,
            tokens: Vec::new(),
            #[cfg(test)]
            base_tokens: None,
        })
        .collect();
    if let Some(config) = injected_language(&GRAMMARS, language)
        && snippet.len() <= MAX_SYNTAX_BYTES
        && !lines.iter().any(|l| l.text.len() > MAX_LINE_BYTES)
    {
        let mut offset = 0;
        let rows = lines
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let entry = (offset, i);
                offset += l.text.len() + 1;
                entry
            })
            .collect();
        let block = crate::search::Block {
            text: lines
                .iter()
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>()
                .join("\n")
                .into(),
            rows,
        };
        for (line, tokens) in lines.iter_mut().zip(tokenize(&block, config)) {
            line.tokens = tokens;
        }
    }
    lines
}

fn injected_language<'a>(grammars: &'a Grammars, name: &str) -> Option<&'a HighlightConfiguration> {
    let lower = name.to_ascii_lowercase();
    let key = match lower.as_str() {
        "javascript" => "js",
        "javascriptreact" => "jsx",
        "typescriptreact" => "tsx",
        "typescript" => "ts",
        "shell" | "shellscript" | "posix" => "sh",
        "rust" => "rs",
        other => other,
    };
    grammars.get(key).map(AsRef::as_ref)
}

fn tokenize(block: &crate::search::Block, config: &HighlightConfiguration) -> Vec<Tokens> {
    let mut engine = Highlighter::new();
    let source = &block.text;
    let offsets = &block.rows;
    let mut tokens = vec![Tokens::new(); offsets.len()];
    if let Ok(events) = engine.highlight(config, source.as_bytes(), None, |name| {
        injected_language(&GRAMMARS, name)
    }) {
        let mut stack = Vec::new();
        let mut at = 0;
        for event in events.flatten() {
            match event {
                HighlightEvent::HighlightStart(h) => stack.push(h.0),
                HighlightEvent::HighlightEnd => {
                    stack.pop();
                }
                HighlightEvent::Source { start: a, end: b } => {
                    while at + 1 < offsets.len() && offsets[at + 1].0 <= a {
                        at += 1
                    }
                    if let Some(&token) = stack.last() {
                        for (index, &(offset, _)) in offsets.iter().enumerate().skip(at) {
                            if offset >= b {
                                break;
                            }

                            let left = a.saturating_sub(offset);
                            let right = (b - offset).min(block.range(index).len());
                            if left < right {
                                tokens[index].push((left..right, token));
                            }
                        }
                    }
                }
            }
        }
    }
    tokens
}

#[cfg(test)]
#[test]
fn preview_highlights_tsx_syntax() {
    let capture = |line_start: &str, token: &str| {
        let line = FONT_SAMPLE
            .iter()
            .find(|l| l.text.trim_start().starts_with(line_start))
            .unwrap();
        let at = line.text.find(token).unwrap();
        line.tokens
            .iter()
            .find(|(range, _)| range.contains(&at))
            .map(|(_, id)| CAPTURES[*id])
    };
    for (line, text, expected) in [
        ("type Review", "type", "keyword"),
        ("return <", "<", "punctuation"),
        ("return <", "output", "tag"),
        ("</output", "output", "tag"),
        ("return <", "aria-live", "attribute"),
        ("return <", "polite", "string"),
        ("@{r.", "reviewerLogin", "property"),
        ("Math.min", "100", "number"),
    ] {
        assert_eq!(capture(line, text), Some(expected), "{text} in {line}");
    }
}

#[cfg(test)]
mod coverage {
    use super::*;
    fn sample(name: &str, text: &str) -> File {
        let mut f = File {
            path: name.into(),
            before: name.into(),
            status: 'A',
            versions: String::new(),
            added: 0,
            removed: 0,
            binary: false,
            gaps: vec![],
            compact: None,
            paired: vec![],
            lines: text
                .lines()
                .enumerate()
                .map(|(i, text)| Line {
                    kind: Kind::Add,
                    old: None,
                    new: Some(i + 1),
                    text: text.into(),
                    has_newline: false,
                    tokens: vec![],
                    #[cfg(test)]
                    base_tokens: None,
                })
                .collect(),
        };
        highlight(&mut f);
        f
    }
    fn token_at(line: &Line, word: &str, side: Side) -> Option<&'static str> {
        let at = line.text.find(word).unwrap();
        let tokens = match side {
            Side::Base => line.base_tokens.as_deref().unwrap_or(&line.tokens),
            Side::Source => &line.tokens,
        };
        tokens
            .iter()
            .find(|(r, _)| r.contains(&at))
            .map(|(_, i)| CAPTURES[*i])
    }

    #[test]
    fn languages_use_their_own_queries() {
        for (name, text, word, expected) in [
            ("types.pyi", "def review(count: int): ...", "def", "keyword"),
            ("file.py", "total = 123", "123", "number"),
            ("review.yaml", "status: true", "status", "property"),
            ("review.yml", "status: true", "true", "boolean"),
            (
                "review.js",
                "const x = <article title={a} />;",
                "article",
                "tag",
            ),
            (
                "review.jsx",
                "const x = <article title={a} />;",
                "title",
                "attribute",
            ),
            ("review.mjs", "const n = 12;", "12", "number"),
            ("review.cjs", "const n = 12;", "12", "number"),
            ("review.css", ".review { color: red; }", "color", "property"),
            (".bashrc", "export REVIEW=yes", "export", "keyword"),
            (".bash_profile", "export REVIEW=yes", "export", "keyword"),
            ("build.sh", "echo 'done'", "echo", "function"),
            ("build.bash", "echo 'done'", "echo", "function"),
        ] {
            let f = sample(name, text);
            assert_eq!(
                token_at(&f.lines[0], word, Side::Source),
                Some(expected),
                "{name}: {word}"
            );
        }
        for shebang in ["#!/bin/sh", "#!/usr/bin/env -S bash -eu"] {
            let f = sample("build", &format!("{shebang}\necho done"));
            assert_eq!(
                token_at(&f.lines[1], "echo", Side::Source),
                Some("function")
            );
        }
    }

    #[test]
    fn config_names_select_their_expected_grammar() {
        for name in [
            ".prettierrc",
            ".babelrc",
            ".swcrc",
            ".eslintrc",
            ".stylelintrc",
            "deno.lock",
            "flake.lock",
            "config.json.dist",
        ] {
            let file = sample(name, r#"{"semi": true}"#);
            assert_eq!(
                token_at(&file.lines[0], "true", Side::Source),
                Some("constant.builtin"),
                "{name}"
            );
        }
        for (name, text, word, expected) in [
            (".prettierrc", "semi: true", "semi", "property"),
            (".prettierrc", "{semi: true}", "true", "boolean"),
            (".prettierrc.yml", "semi: true", "true", "boolean"),
            (".prettierrc.js", "const semi = true", "const", "keyword"),
            (
                ".prettierrc.json",
                r#"{"semi": true}"#,
                "true",
                "constant.builtin",
            ),
        ] {
            let file = sample(name, text);
            assert_eq!(
                token_at(&file.lines[0], word, Side::Source),
                Some(expected),
                "{name}"
            );
        }
    }

    #[test]
    fn unfamiliar_files_require_a_complete_json_object_or_array() {
        for (name, text) in [
            ("app.custom", " \n \t{\n  \"review\": true\n}"),
            ("data", "\n[false, true, null]"),
            (".toolrc", r#"{"items": [true]}"#),
        ] {
            let file = sample(name, text);
            let line = file
                .lines
                .iter()
                .find(|line| line.text.contains("true"))
                .unwrap();
            assert_eq!(
                token_at(line, "true", Side::Source),
                Some("constant.builtin")
            );
        }
        for text in [
            "",
            "true",
            "123",
            r#""scalar""#,
            "Text before [123]",
            "[123] trailing",
            "[123]\n{}",
            "[1,]",
            r#"{"a": 1,}"#,
            "[01]",
            "[1, // comment\n2]",
            "{\"a\":",
        ] {
            assert!(
                sample("data.custom", text)
                    .lines
                    .iter()
                    .all(|line| line.tokens.is_empty()),
                "{text:?}"
            );
        }
    }

    #[test]
    fn unknown_yaml_requires_a_complete_structured_document() {
        for text in [
            "# config\n---\nname: app\n...",
            "a:\n  - b\n  - c",
            "- one\n- two",
            "enabled: true",
            "name: app",
            "a: [x, y]",
        ] {
            assert!(is_yaml_document(text.lines()), "{text}");
            assert!(Arc::ptr_eq(
                language(Path::new("data.unusual"), text.lines()).unwrap(),
                &GRAMMARS["yaml"]
            ));
        }
        for text in [
            "Note: some prose",
            "#!/usr/bin/env python\nx: int",
            "plain text",
            "a:\n  b:",
            "a: [x",
            "a: x\nb: [",
            "---\nword",
            "-",
        ] {
            assert!(!is_yaml_document(text.lines()), "{text}");
        }
        assert!(Arc::ptr_eq(
            language(Path::new("a.py"), ["a: true"].into_iter()).unwrap(),
            &GRAMMARS["py"]
        ));
    }

    #[test]
    fn content_detection_uses_each_side_of_a_rename_independently() {
        let mut file = sample("after.custom", "[true]\nadditional text");
        file.before = "before.unknown".into();
        file.lines[0].kind = Kind::Context;
        file.lines[0].old = Some(1);
        file.lines[1].kind = Kind::Delete;
        file.lines[1].old = Some(2);
        file.lines[1].new = None;
        highlight(&mut file);
        assert_eq!(token_at(&file.lines[0], "true", Side::Base), None);
        assert_eq!(
            token_at(&file.lines[0], "true", Side::Source),
            Some("constant.builtin")
        );
    }

    #[test]
    fn markdown_highlights_prose_and_fenced_python() {
        for name in ["review.md", "review.markdown"] {
            let f = sample(
                name,
                "# Review\n\n*important* and [details](https://example.org) and `code`\n\n```python\ndef review():\n    return 1\n```",
            );
            for (line, word, token) in [
                (0, "Review", "text.title"),
                (2, "important", "text.emphasis"),
                (2, "details", "text.reference"),
                (2, "https", "text.uri"),
                (2, "code", "text.literal"),
                (5, "def", "keyword"),
                (6, "1", "number"),
            ] {
                assert_eq!(
                    token_at(&f.lines[line], word, Side::Source),
                    Some(token),
                    "{name}: {word}"
                );
            }
        }
    }

    #[test]
    fn native_languages_share_source_diff_and_markdown_captures() {
        for (name, language, code, keyword) in [
            ("main.swift", "swift", "func review() {}", "func"),
            ("main.go", "go", "func review() {}", "func"),
            ("main.kt", "kotlin", "fun review() {}", "fun"),
            ("script.kts", "kotlin", "val review = 1", "val"),
            ("main.rs", "rust", "fn review() {}", "fn"),
        ] {
            let mut file = sample(name, code);
            assert_eq!(
                token_at(&file.lines[0], keyword, Side::Source),
                Some("keyword"),
                "{name}"
            );
            file.lines[0].old = Some(1);
            file.lines[0].kind = Kind::Context;
            highlight(&mut file);
            assert_eq!(
                token_at(&file.lines[0], keyword, Side::Base),
                Some("keyword")
            );
            let fence = sample("review.md", &format!("```{language}\n{code}\n```"));
            assert_eq!(
                token_at(&fence.lines[1], keyword, Side::Source),
                Some("keyword"),
                "{language} fence"
            );
        }
    }

    #[test]
    fn renamed_context_uses_each_versions_language() {
        let mut f = sample("after.py", "# review");
        f.before = "before.txt".into();
        f.lines[0].kind = Kind::Context;
        f.lines[0].old = Some(1);
        highlight(&mut f);
        assert_eq!(
            token_at(&f.lines[0], "review", Side::Source),
            Some("comment")
        );
        assert_eq!(token_at(&f.lines[0], "review", Side::Base), None);
    }
}

#[cfg(test)]
#[test]
fn syntax_cache_keys_include_language_and_large_sources_stay_plain() {
    use crate::search::Block;
    let cache = SharedCache::default();
    let source = Block::source("const value = 42;\n");
    let for_path =
        |name: &str| highlight_block(Path::new(name), &source, Some("blob"), &cache).unwrap();
    let first = for_path("a.ts");
    assert!(!first.tokens[0].is_empty());
    assert!(Arc::ptr_eq(&first, &for_path("renamed.ts")));
    assert!(!Arc::ptr_eq(&first, &for_path("renamed.rs")));
    assert!(
        grammar(
            Path::new("long.ts"),
            &Block::source(&"a".repeat(MAX_LINE_BYTES + 1))
        )
        .is_none()
    );
    assert!(
        grammar(
            Path::new("large.ts"),
            &Block::source(&("x".repeat(2048) + "\n").repeat(1024))
        )
        .is_none()
    );
    let mut entries = cache.lock().unwrap();
    for i in 0..520 {
        entries.insert((i.to_string(), "test".into()), first.clone());
    }
    assert!(entries.bytes <= CACHE_BYTES && entries.items.len() <= 512);
    assert!(entries.get(&("0".into(), "test".into())).is_none());
}
