//! Keep the choice of size, line height and weight in interface/typography.rs.
use super::source::{enclosing_function, method, rust_tree, visit_sources};
use crate::syntax::named_nodes;
use std::{fs, path::Path};
use tree_sitter::Node;

fn override_site(node: Node<'_>) -> Option<(Node<'_>, Node<'_>)> {
    match node.kind() {
        "call_expression" => Some((method(node)?, node.child_by_field_name("arguments")?)),
        "field_initializer" => Some((
            node.child_by_field_name("field")?,
            node.child_by_field_name("value")?,
        )),
        "assignment_expression" | "compound_assignment_expr" => Some((
            node.child_by_field_name("left")?
                .child_by_field_name("field")?,
            node.child_by_field_name("right")?,
        )),
        _ => None,
    }
}

fn sets_typography(property: &str, value: Node<'_>, source: &str) -> bool {
    if value.kind() != "arguments" {
        let expression = &source[value.byte_range()];
        return match property {
            "font_size" => !expression.ends_with(".size") && !expression.ends_with(".font_size"),
            "font_weight" => !expression.ends_with(".weight"),
            // Other data structures can have unrelated numeric weights.
            "weight" => expression.contains("FontWeight"),
            "line_height" => {
                !expression.ends_with(".line_height()") && !expression.ends_with(".line_height")
            }
            _ => false,
        };
    }

    let mut cursor = value.walk();
    let mut args = value.named_children(&mut cursor).filter(|n| !n.is_extra());
    match property {
        "text_size" | "font_size" | "font_weight" | "line_height" => args.next().is_some(),
        "text_xs" | "text_sm" | "text_base" | "text_lg" | "text_xl" | "text_2xl" | "text_3xl"
        | "input_text_size" | "button_text_size" | "font_thin" | "font_extralight"
        | "font_light" | "font_normal" | "font_medium" | "font_semibold" | "font_bold"
        | "font_extrabold" | "font_black" => true,
        // Custom drawing may reuse a measured font size. Catch literal sizes
        // in the size argument without flagging unrelated widths or offsets.
        "shape_text" | "shape_line" => args.nth(1).is_some_and(|size| {
            named_nodes(size).any(|n| matches!(n.kind(), "float_literal" | "integer_literal"))
        }),
        _ => false,
    }
}

fn permitted(file: &str, function: &str, property: &str, expression: &str) -> bool {
    match (file, function, property) {
        // Markdown has its own heading scale and explicit emphasis.
        ("interface/hover_docs.rs", "paragraph_style", "text_size") => expression == "(dp(size))",
        ("interface/hover_docs.rs", "paragraph_style", "line_height") => {
            expression == "(dp(size * 1.5))"
        }
        ("interface/hover_docs.rs", "hover_fragment", "font_weight") => {
            expression == "(FontWeight::BOLD)"
        }
        // Syntax highlighting preserves explicit bold tokens.
        ("theme/language_styles.rs", "highlight", "font_weight") => {
            expression == "self.bold.then_some(FontWeight::BOLD)"
        }
        // These set the rem baseline or scale an already shaped line.
        ("viewer.rs", "set_theme" | "apply_zoom", "font_size") => {
            matches!(expression, "self.state.zoom.px(16.)" | "zoom.px(16.)")
        }
        ("interface/popup_ui.rs", "scaled_layout", "font_size") => {
            expression == "raw.font_size * scale"
        }
        _ => false,
    }
}

fn overrides<'a>(file: &str, source: &'a str) -> Vec<(usize, &'a str)> {
    let tree = rust_tree(source);
    let mut violations = Vec::new();
    for node in named_nodes(tree.root_node()) {
        let Some((field, value)) = override_site(node) else {
            continue;
        };
        let property = &source[field.byte_range()];
        if !sets_typography(property, value, source) {
            continue;
        }
        let Some(function) = enclosing_function(node, source) else {
            continue;
        };
        if !permitted(file, function, property, &source[value.byte_range()]) {
            violations.push((field.start_position().row + 1, property));
        }
    }
    violations.sort_unstable();
    violations
}

#[test]
fn ui_text_uses_typography_roles() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut errors = Vec::new();
    visit_sources(&root, &mut |path| {
        let file = path.strip_prefix(&root).unwrap().to_str().unwrap();
        if file == "interface/typography.rs" {
            return;
        }
        for (line, property) in overrides(file, &fs::read_to_string(path).unwrap()) {
            errors.push(format!("src/{file}:{line}: inline {property}"));
        }
    });
    errors.sort();
    assert!(
        errors.is_empty(),
        "Use .typography(Typography::…) or resolve a role for custom drawing. See src/interface/typography.rs.\n{}",
        errors.join("\n")
    );
}

#[test]
fn detects_overrides_but_allows_measurements_and_role_metrics() {
    let source = r#"
        fn component() {
            div().typography(Typography::BodySmall).text_size(dp(12.))
                .line_height(height).font_weight(FontWeight::MEDIUM);
            div().text_sm().font_semibold();
            let style = TextStyle { font_size: px(12.).into(), font_weight: metrics.weight, ..base };
            run.font.weight = FontWeight::SEMIBOLD;
            run.font.weight = metrics.weight;
            let height = layout.line_height();
            w.shape_line(text, zoom.px(12.), &runs, None);
            w.shape_text(text, metrics.size, &runs, Some(px(120.)), None);
            let style = TextStyle { font_size: metrics.size, line_height: metrics.line_height, ..base };
            edge.weight = 5;
            style.line_height = dp(18.).into();
            // div().text_xs()
            let example = ".font_weight(weight)";
        }
        #[cfg(test)]
        mod tests { fn sample() { div().text_lg(); } }
    "#;
    assert_eq!(
        overrides("interface.rs", source),
        [
            (3, "text_size"),
            (4, "font_weight"),
            (4, "line_height"),
            (5, "font_semibold"),
            (5, "text_sm"),
            (6, "font_size"),
            (7, "weight"),
            (10, "shape_line"),
            (14, "line_height"),
        ]
    );
}
