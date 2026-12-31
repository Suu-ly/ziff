//! Keep inline hover colors out of ordinary controls. Check only the callback,
//! since its receiver often sets a perfectly valid resting color.
use super::source::{enclosing_function, method, rust_tree, visit_sources};
use crate::syntax::named_nodes;
use std::{fs, path::Path};
use tree_sitter::Node;

// Each exception permits exactly one property in one callback location.
const EXCEPTIONS: &[(&str, &str, &str, &str)] = &[
    // Keep the swatch's sample color visible inside its outline.
    (
        "interface/color_picker.rs",
        "hue_row",
        "hover",
        "border_color",
    ),
];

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

#[derive(Debug, PartialEq)]
struct InlineColor<'a> {
    function: &'a str,
    trigger: &'a str,
    property: &'a str,
    line: usize,
}

fn inline_colors(source: &str) -> Vec<InlineColor<'_>> {
    let tree = rust_tree(source);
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
