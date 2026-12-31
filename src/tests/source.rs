//! Rust syntax helpers shared by tests that enforce UI conventions.
use std::{fs, path::Path};
use tree_sitter::{Node, Parser, Tree};

pub(super) fn rust_tree(source: &str) -> Tree {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_rust::LANGUAGE.into())
        .unwrap();
    parser.parse(source, None).unwrap()
}

pub(super) fn method(node: Node<'_>) -> Option<Node<'_>> {
    if node.kind() != "call_expression" {
        return None;
    }
    node.child_by_field_name("function")?
        .child_by_field_name("field")
}

pub(super) fn enclosing_function<'a>(node: Node, source: &'a str) -> Option<&'a str> {
    let mut function = None;
    for parent in std::iter::successors(node.parent(), |n| n.parent()) {
        if !matches!(parent.kind(), "function_item" | "mod_item") {
            continue;
        }
        let attributes =
            std::iter::successors(parent.prev_named_sibling(), |n| n.prev_named_sibling())
                .take_while(|n| n.kind() == "attribute_item" || n.is_extra());
        for attr in attributes {
            if matches!(
                &source[attr.byte_range()],
                "#[cfg(test)]" | "#[test]" | "#[gpui::test]"
            ) {
                return None;
            }
        }
        if parent.kind() == "function_item" && function.is_none() {
            function = parent
                .child_by_field_name("name")
                .map(|n| &source[n.byte_range()]);
        }
    }
    Some(function.unwrap_or("<module>"))
}

pub(super) fn visit_sources(dir: &Path, visit: &mut impl FnMut(&Path)) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if entry.file_name() == "tests" || entry.file_name() == "tests.rs" {
            continue;
        }
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            visit_sources(&path, visit);
        } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "rs") {
            visit(&path);
        }
    }
}
