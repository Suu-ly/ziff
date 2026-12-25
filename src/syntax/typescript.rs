//! Keep TS IDs distinct from the shared captures, including in Markdown fences.
//! Scope IDs are transient and never reach the renderer.
use super::CAPTURES as SHARED;
use std::{collections::HashMap, sync::LazyLock};

pub(crate) const CAPTURES: &[&str] = &[
    "comment",
    "string",
    "string.quote",
    "string.escape",
    "string.template",
    "punctuation.template",
    "regex.anchor",
    "regex.bracket",
    "regex.range",
    "regex.set",
    "regex.negation",
    "regex.character",
    "regex.escape",
    "regex.quantifier",
    "regex.group",
    "regex.alternative",
    "regex.delimiter",
    "regex.flags",
    "string.special",
    "keyword",
    "keyword.declaration",
    "keyword.modifier",
    "keyword.expression",
    "keyword.new",
    "operator",
    "function",
    "function.arrow",
    "function.method",
    "type",
    "type.class",
    "type.inherited",
    "type.parameter",
    "type.builtin",
    "number",
    "boolean",
    "constant.builtin",
    "constant",
    "variable",
    "variable.parameter",
    "variable.import",
    "variable.this",
    "variable.super",
    "property",
    "property.constant",
    "property.signature",
    "property.key",
    "punctuation",
    "punctuation.export",
    "punctuation.exportMember",
    "punctuation.embedded",
    "punctuation.innerBinding",
    "punctuation.bracket",
    "punctuation.inner",
    "punctuation.member",
    "punctuation.arguments",
    "punctuation.destructure",
    "punctuation.interpolation",
    "punctuation.block",
    "punctuation.accessor",
    "punctuation.call",
    "punctuation.key",
    "punctuation.binding",
    "tag",
    "type.component",
    "attribute",
    "punctuation.tag",
    "punctuation.jsx",
    "text.jsx",
    "punctuation.entity",
    "constant.entity",
];

const CONTEXTS: &[&str] = &[
    "scope.block",
    "scope.jsx",
    "scope.template",
    "scope.export",
    "scope.object",
];

pub(super) fn context(name: &str) -> usize {
    super::grammar::STRIDE + CONTEXTS.iter().position(|c| *c == name).unwrap()
}

static IDS: LazyLock<HashMap<&str, usize>> = LazyLock::new(|| {
    CAPTURES
        .iter()
        .enumerate()
        .map(|(i, &name)| (name, SHARED.len() + i))
        .collect()
});

pub(super) fn lookup(key: &str) -> Option<usize> {
    IDS.get(key).copied()
}

pub(super) fn name(token: usize) -> &'static str {
    CAPTURES[token - SHARED.len()]
}

// VS Code inherits styles from the enclosing scope for punctuation in
// function bodies, JSX expressions, and template substitutions.
pub(super) fn resolve(token: usize, context: usize) -> usize {
    if token < SHARED.len() {
        return token;
    }
    let capture = name(token);
    let context = CONTEXTS[context - super::grammar::STRIDE];
    match (context, capture) {
        ("scope.export", "punctuation.bracket") => IDS["punctuation.export"],
        ("scope.export", "punctuation.accessor") => IDS["punctuation.exportMember"],
        ("scope.block", "punctuation.destructure") => IDS["punctuation.innerBinding"],
        ("scope.jsx" | "scope.object", "punctuation.call") => IDS["punctuation.embedded"],
        ("scope.template", "punctuation.accessor") => IDS["punctuation.interpolation"],
        ("scope.block", "punctuation.call") => IDS["punctuation.arguments"],
        ("scope.block" | "scope.jsx" | "scope.object", "punctuation.accessor") => {
            IDS["punctuation.member"]
        }
        ("scope.block" | "scope.jsx" | "scope.object", "punctuation.bracket") => {
            IDS["punctuation.block"]
        }
        ("scope.block" | "scope.jsx" | "scope.object", "punctuation") => IDS["punctuation.inner"],
        _ => token,
    }
}
