//! Identify embedded regions by host node. Group fragments from a single host
//! before parsing to preserve syntax across interpolations.
use super::{GRAMMARS, Grammar, injected_language, typescript};
use std::{ops::Range, sync::LazyLock};
use tree_sitter::Node;

pub(super) fn patterns(profile: &str) -> &'static str {
    match profile {
        "md" => {
            "(fenced_code_block) @embed.fence [(inline) (pipe_table_cell)] @embed.markdown_inline (html_block) @embed.html (minus_metadata) @embed.yaml (plus_metadata) @embed.toml"
        }
        "markdown_inline" => "(html_tag) @embed.html (latex_block) @embed.latex",
        "ts" | "tsx" | "js" | "jsx" => {
            "(comment) @embed.comment (regex_pattern) @embed.regex [(template_string) (string)] @embed.literal"
        }
        "py" => "(comment) @embed.comment (string) @embed.python",
        "html" | "angular" => {
            "(script_element (raw_text) @embed.script) (style_element (raw_text) @embed.css) (attribute_value) @embed.attr (comment) @embed.comment"
        }
        "rs" => {
            "[(line_comment) (block_comment)] @embed.comment (macro_invocation (token_tree) @embed.macro) (string_content) @embed.rust"
        }
        "go" => {
            "(comment) @embed.comment [(raw_string_literal_content) (interpreted_string_literal_content)] @embed.go"
        }
        "yaml" => "(comment) @embed.comment [(block_scalar) (string_scalar)] @embed.yaml_script",
        "scss" => "(comment) @embed.sass",
        "css" | "jsonc" | "bash" => "(comment) @embed.comment",
        _ => "",
    }
}

pub(super) fn component_part(node: Node) -> bool {
    if !matches!(node.kind(), "identifier" | "property_identifier" | ".") {
        return false;
    }
    let mut parent = node.parent();
    let mut member = false;
    while let Some(n) = parent {
        match n.kind() {
            "member_expression" => {
                member = true;
                parent = n.parent();
            }
            "jsx_opening_element" | "jsx_closing_element" | "jsx_self_closing_element" => {
                return member;
            }
            _ => break,
        }
    }
    false
}

pub(super) struct Region {
    pub grammar: Option<&'static Grammar>,
    pub parts: Vec<tree_sitter::Range>,
    pub split_fence: bool,
    pub fallback: Vec<(Range<usize>, usize)>,
}

fn before<'a>(node: Node, source: &'a str) -> Option<&'a str> {
    let comment = node.prev_named_sibling()?;
    (comment.kind() == "comment")
        .then(|| source[comment.byte_range()].trim_matches(['/', '*', '#', ' ', '\t']))
}

fn literal<'a>(node: Node, source: &'a str) -> Option<&'a str> {
    if let Some(name @ ("sql" | "css" | "html" | "gql" | "graphql" | "glsl" | "wgsl")) =
        before(node, source)
    {
        return Some(name);
    }
    let mut parent = node.parent()?;
    if parent.kind() == "arguments" || parent.kind() == "array" {
        parent = parent.parent()?;
    }
    if parent.kind() == "pair" {
        let key = &source[parent.child_by_field_name("key")?.byte_range()];
        let call = parent.parent()?.parent()?.parent()?;
        let callee = &source[call.child_by_field_name("function")?.byte_range()];
        return match (callee, key) {
            ("css", _) | ("Component", "styles") => Some("css"),
            ("Component", "template") => Some("angular"),
            _ => None,
        };
    }
    if parent.kind() != "call_expression" {
        return None;
    }
    let name = &source[parent.child_by_field_name("function")?.byte_range()];
    if node.parent()?.kind() == "arguments" && !matches!(name, "gql" | "graphql" | "iso") {
        return None;
    }
    match name {
        "mathml" | "svg" | "raw" => Some("html"),
        n if n.starts_with("styled.") || n.starts_with("styled(") => Some("css"),
        "html" | "css" | "js" | "ts" | "json" | "yaml" | "yml" | "sql" | "graphql" | "gql"
        | "glsl" | "wgsl" => Some(name),
        _ => None,
    }
}

fn enclosing_call<'a>(n: Node, source: &'a str) -> Option<&'a str> {
    let call = n.parent()?.parent()?.parent()?;
    let callee = call
        .child_by_field_name("function")
        .or_else(|| call.child_by_field_name("macro"))?;
    Some(&source[callee.byte_range()])
}

fn target<'a>(kind: &'a str, n: Node, s: &'a str) -> Option<&'a str> {
    let text = |node: Node| &s[node.byte_range()];
    match kind {
        "literal" => literal(n, s),
        "sass" if text(n).contains('@') => Some("jsdoc"),
        "sass" => Some("comment"),
        "comment" if text(n).starts_with("/**") => Some("jsdoc"),
        "comment" if !text(n).contains([':', '(', '@']) && !text(n).contains("TODO") => None,
        "python" => {
            let mut host = n;
            for _ in 0..5 {
                if before(host, s).is_some_and(|name| name.eq_ignore_ascii_case("sql")) {
                    return Some("sql");
                }
                host = host.parent()?;
                if !matches!(
                    host.kind(),
                    "assignment" | "expression_statement" | "block" | "argument_list"
                ) {
                    break;
                }
            }
            None
        }
        "go" => before(n.parent()?, s)
            .or_else(|| before(n.parent()?.parent()?, s))
            .or_else(|| {
                enclosing_call(n, s)?
                    .starts_with("regexp.")
                    .then_some("regex")
            }),
        "rust" => match enclosing_call(n, s)?.rsplit("::").next()? {
            "sql" => Some("sql"),
            "regex" | "bytes_regex" | "new"
                if enclosing_call(n, s)?.to_lowercase().contains("regex") =>
            {
                Some("regex")
            }
            _ => None,
        },
        "macro" => match text(n.parent()?.child_by_field_name("macro")?)
            .rsplit("::")
            .next()?
        {
            "view" | "html" => Some("html"),
            "json" => Some("json"),
            "sql" if !text(n).contains('"') => Some("sql"),
            "sql" | "regex" | "bytes_regex" => None,
            _ => Some("rs"),
        },
        "yaml_script" => {
            let mut parent = n;
            for _ in 0..4 {
                parent = parent.parent()?;
                if parent.kind() == "block_mapping_pair" {
                    return (text(parent.child_by_field_name("key")?) == "script"
                        && text(parent.parent()?.parent()?.parent()?.parent()?)
                            .contains("actions/github-script"))
                    .then_some("js");
                }
            }
            None
        }
        "attr" => {
            let mut attribute = n.parent()?;
            if attribute.kind() == "quoted_attribute_value" {
                attribute = attribute.parent()?;
            }
            match text(attribute.named_child(0)?) {
                "style" => Some("css"),
                a if a.starts_with("on") => Some("js"),
                _ => None,
            }
        }
        "script" => {
            let tag = text(n.parent()?.named_child(0)?);
            if tag.contains("json") {
                Some("json")
            } else if tag.contains("typescript") || tag.contains("lang=\"ts\"") {
                Some("ts")
            } else {
                Some("js")
            }
        }
        other => Some(other),
    }
}

fn csv_tokens(text: &str, start: usize) -> Vec<(Range<usize>, usize)> {
    static CSV: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r#""(?:""|[^"])*"|[^,\r\n]+|,"#).unwrap());
    CSV.find_iter(text)
        .take(4096)
        .map(|m| {
            let key = match m.as_str() {
                "," => "punctuation",
                s if s.trim().parse::<f64>().is_ok() => "number",
                _ => "string",
            };
            (
                start + m.start()..start + m.end(),
                typescript::lookup(key).unwrap(),
            )
        })
        .collect()
}

const MAX_REGION_BYTES: usize = 512 * 1024;

// The first quote prefix precedes code_fence_content. The remaining prefixes
// are its children, alongside punctuation that belongs to the code itself.
fn fence_parts(code: Node) -> Vec<tree_sitter::Range> {
    let mut rest = code.range();
    let mut parts = Vec::new();
    for child in code.named_children(&mut code.walk()) {
        if child.kind() != "block_continuation" || child.byte_range().is_empty() {
            continue;
        }
        if rest.start_byte < child.start_byte() {
            parts.push(tree_sitter::Range {
                end_byte: child.start_byte(),
                end_point: child.start_position(),
                ..rest
            });
        }
        rest.start_byte = child.end_byte();
        rest.start_point = child.end_position();
    }
    if rest.start_byte < rest.end_byte {
        parts.push(rest);
    }
    parts
}

pub(super) fn region(key: &str, node: Node, source: &str) -> Option<Region> {
    let kind = key.strip_prefix("embed.")?;
    let mut cursor = node.walk();
    let (lang, parts) = match kind {
        "fence" => {
            let info = node
                .named_children(&mut cursor)
                .find(|n| n.kind() == "info_string")?;
            let code = node
                .named_children(&mut cursor)
                .find(|n| n.kind() == "code_fence_content")?;
            if code.byte_range().len() > MAX_REGION_BYTES {
                return None;
            }
            (
                &source[info.named_child(0)?.byte_range()],
                fence_parts(code),
            )
        }
        "literal" | "python" => {
            let lang = target(kind, node, source)?;
            let parts = node
                .named_children(&mut cursor)
                .filter(|n| matches!(n.kind(), "string_fragment" | "string_content"))
                .take(128)
                .map(|n| n.range())
                .collect();
            (lang, parts)
        }
        _ => (target(kind, node, source)?, vec![node.range()]),
    };
    let first = parts.first()?;
    if parts.last()?.end_byte - first.start_byte > MAX_REGION_BYTES {
        return None;
    }
    let grammar = injected_language(&GRAMMARS, lang);
    let mut fallback = vec![];
    if grammar.is_none() {
        if lang != "csv" {
            return None;
        }
        for part in &parts {
            fallback.extend(csv_tokens(
                &source[part.start_byte..part.end_byte],
                part.start_byte,
            ));
        }
    }
    Some(Region {
        grammar,
        split_fence: kind == "fence" && parts.len() > 1,
        parts,
        fallback,
    })
}
