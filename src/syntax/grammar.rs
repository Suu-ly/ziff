//! Compile only languages we encounter. A profile identifies the query and
//! theme rules, even when multiple profiles use the same parser.
use super::{CAPTURES, typescript};
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, OnceLock},
};
use tree_sitter::{Language, Query};

pub(super) type Grammars = HashMap<&'static str, Arc<Grammar>>;
pub(super) static GRAMMARS: LazyLock<Grammars> = LazyLock::new(registry);

pub(crate) struct Grammar {
    pub(crate) language: Language,
    pub(super) language_name: &'static str,
    rules: Vec<&'static str>,
    compiled: OnceLock<Rules>,
}

pub(super) struct Rules {
    pub query: Query,
    pub roles: Vec<Option<usize>>,
}

impl Grammar {
    pub(super) fn rules(&self) -> &Rules {
        self.compiled.get_or_init(|| {
            let query = Query::new(&self.language, &self.rules.join("\n"))
                .unwrap_or_else(|err| panic!("Invalid {} query: {err}", self.language_name));
            let roles = query
                .capture_names()
                .iter()
                .map(|name| role(self.language_name, name))
                .collect();
            Rules { query, roles }
        })
    }
}

// The first block of IDs is reserved for shared UI styles and TS/TSX.
// Other languages use the same roles with distinct theme lookup offsets.
pub(crate) const PROFILES: &[&str] = &[
    "js", "jsx", "py", "css", "scss", "less", "go", "kt", "swift", "rs", "json", "jsonc", "yaml",
    "html", "bash", "md", "sql", "graphql", "xml", "lua", "toml", "latex", "angular", "wgsl",
    "glsl", "jsdoc",
];
pub(crate) const STRIDE: usize = CAPTURES.len() + typescript::CAPTURES.len();

pub(crate) fn name(token: usize) -> &'static str {
    let raw = token % STRIDE;
    CAPTURES
        .get(raw)
        .copied()
        .unwrap_or_else(|| typescript::name(raw))
}

pub(super) fn offset(profile: &str) -> usize {
    let key = if profile == "markdown_inline" {
        "md"
    } else {
        profile
    };
    PROFILES
        .iter()
        .position(|p| *p == key)
        .map_or(0, |i| (i + 1) * STRIDE)
}

fn role(profile: &str, name: &str) -> Option<usize> {
    let mut key = match name {
        "none" | "embedded" => return Some(typescript::context("scope.template")),
        "escape" => "string.escape",
        "variable.member" | "field" => "property",
        "conditional" | "storageclass" => "keyword",
        "float" => "number",
        "parameter" => "variable.parameter",
        "punctuation.bracket" if profile == "html" => "punctuation",
        "punctuation.delimiter" | "punctuation.special" => "punctuation",
        n if n.starts_with("scope.") => return Some(typescript::context(n)),
        n => n,
    };
    loop {
        if matches!(profile, "ts" | "tsx" | "js" | "jsx" | "regex")
            && let Some(id) = typescript::lookup(key)
        {
            return Some(id);
        }
        if let Some(id) = CAPTURES.iter().position(|s| *s == key) {
            return Some(id);
        }
        if let Some(id) = typescript::lookup(key) {
            return Some(id);
        }
        key = key.rsplit_once('.')?.0;
    }
}

fn registry() -> Grammars {
    let mut map = Grammars::new();
    let mut add = |names: &[&'static str], language: Language, mut rules: Vec<&'static str>| {
        rules.push(super::embedded::patterns(names[0]));
        let grammar = Arc::new(Grammar {
            language,
            language_name: names[0],
            rules,
            compiled: OnceLock::new(),
        });
        for &name in names {
            map.insert(name, grammar.clone());
        }
    };
    macro_rules! query {
        ($name:literal) => {
            include_str!(concat!("../../assets/queries/", $name, ".scm"))
        };
    }
    let mut ts = vec![
        query!("typescript-scopes"),
        tree_sitter_javascript::HIGHLIGHT_QUERY,
        tree_sitter_typescript::HIGHLIGHTS_QUERY,
        query!("typescript"),
    ];
    add(
        &["ts", "mts", "cts"],
        tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        ts.clone(),
    );
    let jsx = [tree_sitter_javascript::JSX_HIGHLIGHT_QUERY, query!("tsx")];
    ts.extend(jsx);
    add(&["tsx"], tree_sitter_typescript::LANGUAGE_TSX.into(), ts);
    let mut js = vec![
        query!("typescript-scopes"),
        tree_sitter_javascript::HIGHLIGHT_QUERY,
        query!("javascript"),
    ];
    js.extend(jsx);
    for names in [&["js", "cjs", "mjs"][..], &["jsx"]] {
        add(names, tree_sitter_javascript::LANGUAGE.into(), js.clone());
    }
    add(
        &["css"],
        tree_sitter_css::LANGUAGE.into(),
        vec![
            tree_sitter_css::HIGHLIGHTS_QUERY,
            query!("style"),
            query!("css"),
        ],
    );
    add(
        &["scss"],
        tree_sitter_scss_modern::LANGUAGE.into(),
        vec![tree_sitter_scss_modern::HIGHLIGHTS_QUERY, query!("style")],
    );
    add(
        &["less"],
        tree_sitter_less::language(),
        vec![tree_sitter_less::HIGHLIGHTS_QUERY, query!("style")],
    );
    add(
        &["py", "pyi", "python"],
        tree_sitter_python::LANGUAGE.into(),
        vec![tree_sitter_python::HIGHLIGHTS_QUERY, query!("python")],
    );
    add(
        &["md", "markdown"],
        tree_sitter_md::LANGUAGE.into(),
        vec![tree_sitter_md::HIGHLIGHT_QUERY_BLOCK],
    );
    add(
        &["markdown_inline"],
        tree_sitter_md::INLINE_LANGUAGE.into(),
        vec![
            tree_sitter_md::HIGHLIGHT_QUERY_INLINE,
            "(strikethrough) @text.strikethrough",
        ],
    );
    add(
        &["swift"],
        tree_sitter_swift::LANGUAGE.into(),
        vec![tree_sitter_swift::HIGHLIGHTS_QUERY, query!("swift")],
    );
    add(
        &["go"],
        tree_sitter_go::LANGUAGE.into(),
        vec![tree_sitter_go::HIGHLIGHTS_QUERY, query!("go")],
    );
    add(
        &["kt", "kts", "kotlin"],
        tree_sitter_kotlin_ng::LANGUAGE.into(),
        vec!["(identifier) @variable", query!("kotlin")],
    );
    add(
        &["rs"],
        tree_sitter_rust::LANGUAGE.into(),
        vec![
            "(identifier) @variable",
            tree_sitter_rust::HIGHLIGHTS_QUERY,
            query!("rust"),
        ],
    );
    for key in ["json", "jsonc"] {
        add(
            &[key],
            tree_sitter_json::LANGUAGE.into(),
            vec![
                tree_sitter_json::HIGHLIGHTS_QUERY,
                r#"(pair key: (string) @property) [(true) (false)] @boolean ["," ":" "[" "]" "{" "}"] @punctuation"#,
            ],
        );
    }
    add(
        &["html", "htm", "svg"],
        tree_sitter_html::LANGUAGE.into(),
        vec![tree_sitter_html::HIGHLIGHTS_QUERY, query!("html")],
    );
    add(
        &["yaml", "yml"],
        tree_sitter_yaml::LANGUAGE.into(),
        vec![
            tree_sitter_yaml::HIGHLIGHTS_QUERY,
            "[(alias_name) (anchor_name)] @type (escape_sequence) @string.escape",
        ],
    );
    add(
        &["bash", "sh", "zsh"],
        tree_sitter_bash::LANGUAGE.into(),
        vec![tree_sitter_bash::HIGHLIGHT_QUERY, query!("bash")],
    );
    add(
        &["sql"],
        tree_sitter_sequel::LANGUAGE.into(),
        vec![tree_sitter_sequel::HIGHLIGHTS_QUERY],
    );
    add(
        &["graphql", "gql"],
        tree_sitter_graphql::LANGUAGE.into(),
        vec![query!("graphql")],
    );
    add(
        &["jsdoc"],
        tree_sitter_jsdoc::LANGUAGE.into(),
        vec![
            tree_sitter_jsdoc::HIGHLIGHTS_QUERY,
            "(tag (identifier) @variable.parameter)",
        ],
    );
    add(
        &["regex"],
        tree_sitter_regex::LANGUAGE.into(),
        vec![query!("regex")],
    );
    add(
        &["comment"],
        tree_sitter_comment::LANGUAGE.into(),
        vec!["(name) @keyword (uri) @text.uri"],
    );
    add(
        &["toml"],
        tree_sitter_toml_ng::LANGUAGE.into(),
        vec![tree_sitter_toml_ng::HIGHLIGHTS_QUERY],
    );
    add(
        &["xml"],
        tree_sitter_xml::LANGUAGE_XML.into(),
        vec![tree_sitter_xml::XML_HIGHLIGHT_QUERY],
    );
    add(
        &["lua"],
        tree_sitter_lua::LANGUAGE.into(),
        vec![tree_sitter_lua::HIGHLIGHTS_QUERY],
    );
    add(
        &["glsl"],
        tree_sitter_glsl::LANGUAGE_GLSL.into(),
        vec![query!("glsl")],
    );
    add(
        &["wgsl", "wesl"],
        tree_sitter_wgsl_bevy::LANGUAGE.into(),
        vec![query!("shader")],
    );
    add(
        &["angular"],
        tree_sitter_angular::language(),
        vec![
            query!("markup"),
            "(identifier) @variable (control_keyword) @keyword (number) @number",
        ],
    );
    add(
        &["latex", "tex"],
        codebook_tree_sitter_latex::LANGUAGE.into(),
        vec![query!("latex")],
    );
    map
}

#[test]
fn every_query_compiles() {
    for grammar in GRAMMARS.values() {
        grammar.rules();
    }
}
