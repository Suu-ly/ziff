//! Server-independent Markdown and syntax highlighting for hover cards.
pub mod document;
pub use document::DocBlock as Block;
use serde_json::Value;

pub(crate) fn contents(value: &Value) -> Vec<Block> {
    if let Some(parts) = value.as_array() {
        return parts.iter().flat_map(contents).collect();
    }
    let Some(text) = value
        .as_str()
        .or_else(|| value["value"].as_str())
        .filter(|text| !text.trim().is_empty())
    else {
        return Vec::new();
    };
    if let Some(language) = value["language"].as_str() {
        return vec![Block::Code(crate::syntax::highlight_snippet(
            text, language,
        ))];
    }
    if value["kind"] == "plaintext" {
        return vec![Block::plain(text)];
    }
    blocks(text)
}

pub fn blocks(text: &str) -> Vec<Block> {
    use markdown::mdast::Node;
    let Ok(Node::Root(root)) = markdown::to_mdast(text, &markdown::ParseOptions::gfm()) else {
        return vec![Block::plain(text)];
    };
    let refs = root
        .children
        .iter()
        .filter_map(|n| match n {
            Node::Definition(d) => Some((d.identifier.clone(), d.url.clone())),
            _ => None,
        })
        .collect();
    root.children
        .iter()
        .filter(|node| !matches!(node, Node::Definition(_)))
        .map(|node| document::block(node, text, &refs))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn hover_contents_keep_documentation_and_themeable_code() {
        for empty in [
            Value::Null,
            json!(""),
            json!([]),
            json!({"kind":"markdown", "value":" "}),
        ] {
            assert!(contents(&empty).is_empty());
        }
        let plain = contents(&json!({"kind":"plaintext","value":"**literal**\nUnicode λ"}));
        assert!(matches!(&plain[..], [Block::Paragraph {text, ..}]
            if text.text == "**literal**\nUnicode λ" && !text.spans[0].marks.bold));
        let contents = contents(
            &json!([{"language":"typescript","value":"const mode: string"}, "**Mode** documentation."]),
        );
        assert!(
            matches!(&contents[..], [Block::Code(lines), Block::Paragraph {text: doc, ..}]
            if !lines[0].tokens.is_empty() && doc.text == "Mode documentation." && doc.spans[0].marks.bold)
        );
    }
}
