//! Declarations belong to a blob. References depend on the rest of the
//! revision, so only the former can go in the shared syntax cache.
use crate::lsp::Position;
use std::ops::Range;
use tree_sitter::{Language, Node, Parser};

#[derive(Default, Debug)]
pub(crate) struct Marks(Vec<Mark>);

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    row: usize,
    pub bytes: Range<usize>,
}

impl Marks {
    fn push(&mut self, name: Node<'_>) {
        let start = name.start_position();
        let end = name.end_position();
        if start.row == end.row && start.column < end.column && is_name(name) {
            self.0.push(Mark {
                row: start.row,
                bytes: start.column..end.column,
            });
        }
    }

    fn finish(mut self) -> Self {
        self.0
            .sort_unstable_by_key(|m| (m.row, m.bytes.start, m.bytes.end));
        self.0.dedup();
        self
    }

    pub fn line(&self, row: usize) -> &[Mark] {
        let rest = &self.0[self.0.partition_point(|m| m.row < row)..];
        &rest[..rest.partition_point(|m| m.row == row)]
    }

    pub fn bytes(&self) -> usize {
        self.0.capacity() * size_of::<Mark>()
    }
}

fn is_name(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "identifier"
            | "type_identifier"
            | "property_identifier"
            | "private_property_identifier"
            | "shorthand_property_identifier"
            | "shorthand_property_identifier_pattern"
    )
}

fn tagged(comment: &str) -> bool {
    let Some(body) = comment
        .strip_prefix("/**")
        .and_then(|s| s.strip_suffix("*/"))
    else {
        return false;
    };
    body.lines().any(|line| {
        let line = line.trim_start().trim_start_matches('*').trim_start();
        line.split_whitespace().any(|word| word == "@deprecated")
    })
}

// Walk only the binding side of destructuring. Source properties and default
// expressions can refer to unrelated symbols with the same spelling.
fn binding(node: Node<'_>, marks: &mut Marks) {
    let child = match node.kind() {
        "object_pattern" | "array_pattern" => {
            for item in node.named_children(&mut node.walk()) {
                binding(item, marks);
            }
            return;
        }
        "pair_pattern" => node.child_by_field_name("value"),
        "assignment_pattern" | "object_assignment_pattern" => node.child_by_field_name("left"),
        "rest_pattern" => node.named_child(0),
        _ => return marks.push(node),
    };
    if let Some(child) = child {
        binding(child, marks);
    }
}

fn declaration(node: Node<'_>, marks: &mut Marks) {
    let field = match node.kind() {
        "export_statement" | "ambient_declaration" => {
            if let Some(inner) = node
                .child_by_field_name("declaration")
                .or_else(|| node.named_child(0))
            {
                declaration(inner, marks);
            }
            return;
        }
        "lexical_declaration" | "variable_declaration" => {
            for binding in node.named_children(&mut node.walk()) {
                if binding.kind() == "variable_declarator" {
                    declaration(binding, marks);
                }
            }
            return;
        }
        "variable_declarator" => {
            if let Some(name) = node.child_by_field_name("name") {
                binding(name, marks);
            }
            return;
        }
        "function_declaration"
        | "function_signature"
        | "generator_function_declaration"
        | "class_declaration"
        | "abstract_class_declaration"
        | "method_definition"
        | "method_signature"
        | "abstract_method_signature"
        | "public_field_definition"
        | "property_signature"
        | "interface_declaration"
        | "type_alias_declaration"
        | "enum_declaration"
        | "enum_assignment" => "name",
        "field_definition" => "property",
        "pair" => "key",
        _ => return,
    };
    if let Some(name) = node.child_by_field_name(field) {
        marks.push(name);
    }
}

fn parse(text: &str, language: &Language) -> Option<tree_sitter::Tree> {
    let mut parser = Parser::new();
    parser.set_language(language).ok()?;
    parser.parse(text, None)
}

pub(crate) fn declarations(text: &str, language: &Language) -> Marks {
    let mut marks = Marks::default();
    if !text.contains("@deprecated") {
        return marks;
    }
    let Some(tree) = parse(text, language) else {
        return marks;
    };
    for node in super::named_nodes(tree.root_node()) {
        if node.kind() != "comment" || !tagged(&text[node.byte_range()]) {
            continue;
        }
        let mut next = node.next_named_sibling();
        while let Some(sibling) = next {
            if sibling.kind() != "decorator" {
                declaration(sibling, &mut marks);
                break;
            }
            next = sibling.next_named_sibling();
        }
    }
    marks.finish()
}

pub(crate) fn references(text: &str, language: &Language, ranges: &[Range<Position>]) -> Marks {
    let mut marks = Marks::default();
    if ranges.is_empty() {
        return marks;
    }
    let Some(tree) = parse(text, language) else {
        return marks;
    };
    let lines: Vec<_> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let offset = |p: Position| {
        let start = *lines.get(p.line)?;
        let end = lines.get(p.line + 1).map_or(text.len(), |i| i - 1);
        crate::lsp::byte_at_utf16(&text[start..end], p.utf16).map(|col| start + col)
    };
    for range in ranges {
        let (Some(start), Some(end)) = (offset(range.start), offset(range.end)) else {
            continue;
        };
        if start >= end {
            continue;
        }
        let Some(node) = tree.root_node().named_descendant_for_byte_range(start, end) else {
            continue;
        };
        // tsgo may report the entire "old as alias" specifier. Only the two
        // names are deprecated. A partial or malformed range must not mark a parent.
        if node.byte_range() != (start..end) {
            continue;
        }
        match node.kind() {
            "import_specifier" | "export_specifier" => {
                for field in ["name", "alias"] {
                    if let Some(name) = node.child_by_field_name(field) {
                        marks.push(name);
                    }
                }
            }
            "member_expression" => {
                if let Some(name) = node.child_by_field_name("property") {
                    marks.push(name);
                }
            }
            _ => marks.push(node),
        }
    }
    marks.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names<'a>(source: &'a str, marks: &Marks) -> Vec<&'a str> {
        let rows: Vec<_> = source.lines().collect();
        marks
            .0
            .iter()
            .map(|mark| &rows[mark.row][mark.bytes.clone()])
            .collect()
    }

    #[test]
    fn jsdoc_marks_only_documented_declarations() {
        let source = r#"
/** @deprecated */
export const legacy = 42, second = 4;
/**
 * Replaced by better.
 * @deprecated Use better.
 */
export function oldFn() { return legacy; }
/** @deprecated */
export default class Old {
    /** @deprecated */
    field = 2;
    /** @deprecated */
    method() { return this.field; }
    live() {}
}
/** Legacy bindings. @deprecated replace these. */
const {a: renamed, local = fallback, ...tail} = value;
const doc = "/** @deprecated */";
/* @deprecated */ const modern = 3;
// @deprecated
const current = legacy;
/** @deprecatedSoon */ const other = 1;
/** @deprecated */ oldFn();
const later = 5;
"#;
        for lang in [
            tree_sitter_javascript::LANGUAGE,
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
            tree_sitter_typescript::LANGUAGE_TSX,
        ] {
            let marks = declarations(source, &lang.into());
            assert_eq!(
                names(source, &marks),
                [
                    "legacy", "second", "oldFn", "Old", "field", "method", "renamed", "local",
                    "tail"
                ]
            );
        }
    }

    #[test]
    fn jsdoc_supports_typescript_members_and_shared_script_cache() {
        use crate::syntax::{SharedCache, highlight_block};
        let source = r#"export interface Api {
    /** @deprecated */ oldProp?: number;
    /** @deprecated */ oldMethod(): void;
}
/** @deprecated */ export declare const oldValue: Api;
"#;
        let block = crate::search::Block::source(source);
        let cache = SharedCache::default();
        let lookup = |path: &str| {
            highlight_block(std::path::Path::new(path), &block, Some("blob"), &cache).unwrap()
        };
        let table = lookup("api.d.ts");
        assert_eq!(
            names(source, &table.declarations),
            ["oldProp", "oldMethod", "oldValue"]
        );
        assert!(std::sync::Arc::ptr_eq(&table, &lookup("moved.mts")));
        assert!(lookup("api.md").declarations.0.is_empty());
        let long = crate::search::Block::source(&format!("{source}{}", "x".repeat(32769)));
        let paged = highlight_block(std::path::Path::new("big.ts"), &long, None, &cache).unwrap();
        assert!(paged.paged.is_some());
        assert!(paged.script.is_none() && paged.declarations.0.is_empty());
    }

    #[test]
    fn diagnostic_ranges_skip_keywords_shadowed_names_and_invalid_offsets() {
        let source = "import {legacy as alias} from './api';\n'🦀'; alias();\nfunction f(alias: string) { return alias; }";
        let range = |line, from, to| Position { line, utf16: from }..Position { line, utf16: to };
        let marks = references(
            source,
            &tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            &[
                range(1, 6, 11),
                range(0, 8, 23),
                range(1, 6, 11),
                range(1, 2, 11),
                range(1, 7, 10),
                range(2, 0, 999),
                range(99, 0, 1),
            ],
        );
        assert_eq!(names(source, &marks), ["legacy", "alias", "alias"]);
        assert!(marks.line(2).is_empty());
    }
}
