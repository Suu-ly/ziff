//! Keep inline hover colors out of ordinary controls. Check only the callback,
//! since its receiver often sets a perfectly valid resting color.
use crate::syntax::named_nodes;
use std::{fs, path::Path};
use tree_sitter::{Node, Parser};

// Each exception permits exactly one property in one callback location.
const EXCEPTIONS: &[(&str, &str, &str, &str)] = &[
    // The divider reveals a narrow drag indicator without filling the hit area.
    ("interface.rs", "sidebar_divider", "group_hover", "bg"),
    // Keep the swatch's sample color visible inside its outline.
    (
        "interface/color_picker.rs",
        "hue_row",
        "hover",
        "border_color",
    ),
];

fn method(node: Node<'_>) -> Option<Node<'_>> {
    if node.kind() != "call_expression" {
        return None;
    }
    node.child_by_field_name("function")?
        .child_by_field_name("field")
}

fn hover_callback<'tree, 'src>(
    call: Node<'tree>,
    source: &'src str,
) -> Option<(&'src str, Node<'tree>)> {
    let name = &source[method(call)?.byte_range()];
    let count = match name {
        "hover" => 1,
        "group_hover" => 2,
        _ => return None,
    };
    let args = call.child_by_field_name("arguments")?;
    let mut cursor = args.walk();
    let mut args = args
        .named_children(&mut cursor)
        .filter(|node| !node.is_extra());
    let callback = args.nth(count - 1)?;
    args.next().is_none().then_some((name, callback))
}

fn enclosing_function<'a>(node: Node, source: &'a str) -> Option<&'a str> {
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

#[derive(Debug, PartialEq)]
struct InlineColor<'a> {
    function: &'a str,
    trigger: &'a str,
    property: &'a str,
    line: usize,
}

fn inline_colors(source: &str) -> Vec<InlineColor<'_>> {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_rust::LANGUAGE.into())
        .unwrap();
    let tree = parser.parse(source, None).unwrap();
    let mut colors = Vec::new();
    for call in named_nodes(tree.root_node()) {
        let Some((trigger, callback)) = hover_callback(call, source) else {
            continue;
        };
        let Some(function) = enclosing_function(call, source) else {
            continue;
        };
        for field in named_nodes(callback).filter_map(method) {
            let property = &source[field.byte_range()];
            if matches!(property, "bg" | "text_color" | "border_color") {
                colors.push(InlineColor {
                    function,
                    trigger,
                    property,
                    line: field.start_position().row + 1,
                });
            }
        }
    }
    colors
}

fn visit_sources(dir: &Path, visit: &mut impl FnMut(&Path)) {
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

#[test]
fn recurring_hover_colors_use_shared_styles() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut remaining = EXCEPTIONS.to_vec();
    let mut errors = Vec::new();
    visit_sources(&root, &mut |path| {
        let source = fs::read_to_string(path).unwrap();
        if !source.contains("hover") {
            return;
        }
        let file = path.strip_prefix(&root).unwrap().to_str().unwrap();
        for color in inline_colors(&source) {
            let key = (file, color.function, color.trigger, color.property);
            if let Some(i) = remaining.iter().position(|&exception| exception == key) {
                remaining.swap_remove(i);
            } else {
                errors.push(format!(
                    "src/{file}:{} in {}: inline .{}() inside .{}(). Use a shared callback from interface/hover_style.rs or document a specialized exception.",
                    color.line, color.function, color.property, color.trigger
                ));
            }
        }
    });
    for (file, function, trigger, property) in remaining {
        errors.push(format!(
            "Remove stale exception in src/{file} {function}: {trigger}.{property}"
        ));
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
fn detects_only_color_changes_inside_hover_callbacks() {
    let source = r#"
        fn component() {
            button.bg(base).hover(hover_style::control(false, p));
            icon.group_hover("row", |s| s.visible());
            server.hover(&tools, word);
            div.on_hover(|s| s.bg(other));
            // button.hover(|s| s.bg(fill))
            let text = ".hover(|s| s.text_color(ink))";
            button.hover(move |s| s
                .bg(fill)
                .text_color(ink));
            icon.group_hover("row", |s| { s.border_color(line) }, /* end */);
        }
        #[cfg(test)]
        mod tests { fn sample() { div.hover(|s| s.bg(fill)); } }
    "#;
    let mut colors = inline_colors(source);
    colors.sort_by_key(|color| color.line);
    let expected = |trigger, property, line| InlineColor {
        function: "component",
        trigger,
        property,
        line,
    };
    assert_eq!(
        colors,
        [
            expected("hover", "bg", 10),
            expected("hover", "text_color", 11),
            expected("group_hover", "border_color", 12),
        ]
    );
}
