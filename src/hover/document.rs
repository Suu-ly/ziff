//! A styled paragraph keeps its display geometry separate from the bytes selected for copying.
use markdown::mdast::{AlignKind, Node};
use std::{collections::HashMap, ops::Range};

#[derive(Clone, Default)]
pub struct Marks {
    pub code: bool,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub link: Option<String>,
}

pub struct Span {
    pub range: Range<usize>,
    pub marks: Marks,
}

#[derive(Default)]
pub struct Paragraph {
    pub text: String,
    pub spans: Vec<Span>,
}

impl Paragraph {
    fn push(&mut self, text: &str, marks: Marks) {
        if text.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(text);
        self.spans.push(Span {
            range: start..self.text.len(),
            marks,
        });
    }

    fn inline(&mut self, node: &Node, mut marks: Marks, refs: &HashMap<String, String>) {
        match node {
            Node::Text(n) => return self.push(&n.value.replace('\n', " "), marks),
            Node::Html(n) => return self.push(&n.value, marks),
            Node::InlineCode(n) => {
                marks.code = true;
                return self.push(&n.value, marks);
            }
            Node::Break(_) => return self.push("\n", marks),
            Node::Emphasis(_) => marks.italic = true,
            Node::Strong(_) => marks.bold = true,
            Node::Delete(_) => marks.strike = true,
            Node::Link(n) => marks.link = Some(n.url.clone()),
            Node::LinkReference(n) => marks.link = refs.get(&n.identifier).cloned(),
            Node::Image(n) => {
                marks.link = Some(n.url.clone());
                return self.push(&n.alt, marks);
            }
            Node::ImageReference(n) => {
                marks.link = refs.get(&n.identifier).cloned();
                return self.push(&n.alt, marks);
            }
            _ => {}
        }
        if let Some(children) = node.children() {
            for child in children {
                self.inline(child, marks.clone(), refs);
            }
        }
    }
}

pub enum DocBlock {
    Paragraph {
        text: Paragraph,
        heading: Option<u8>,
    },
    Rule,
    Code(Vec<crate::git::Line>),
    Table {
        align: Vec<AlignKind>,
        rows: Vec<Vec<Paragraph>>,
    },
    Quote(Vec<DocBlock>),
    List(Vec<(String, Vec<DocBlock>)>),
}

impl DocBlock {
    pub fn plain(value: &str) -> Self {
        let mut text = Paragraph::default();
        text.push(value, Marks::default());
        Self::Paragraph {
            text,
            heading: None,
        }
    }
}

pub fn block(node: &Node, source: &str, refs: &HashMap<String, String>) -> DocBlock {
    let children = |nodes: &[Node]| nodes.iter().map(|n| block(n, source, refs)).collect();
    match node {
        Node::Code(code) => DocBlock::Code(crate::syntax::highlight_snippet(
            &code.value,
            code.lang.as_deref().unwrap_or(""),
        )),
        Node::Table(table) => DocBlock::Table {
            align: table.align.clone(),
            rows: table
                .children
                .iter()
                .enumerate()
                .map(|(row, node)| {
                    node.children()
                        .into_iter()
                        .flatten()
                        .map(|cell| {
                            let mut text = Paragraph::default();
                            text.inline(
                                cell,
                                Marks {
                                    bold: row == 0,
                                    ..Default::default()
                                },
                                refs,
                            );
                            text
                        })
                        .collect()
                })
                .collect(),
        },
        Node::List(list) => DocBlock::List(
            list.children
                .iter()
                .enumerate()
                .map(|(i, item)| {
                    let checked = if let Node::ListItem(item) = item {
                        item.checked
                    } else {
                        None
                    };
                    let prefix = if let Some(checked) = checked {
                        if checked { "☑" } else { "☐" }.into()
                    } else if list.ordered {
                        format!("{}.", list.start.unwrap_or(1) as usize + i)
                    } else {
                        "•".into()
                    };
                    (prefix, children(item.children().unwrap()))
                })
                .collect(),
        ),
        Node::Blockquote(q) => DocBlock::Quote(children(&q.children)),
        Node::Heading(_) | Node::Paragraph(_) => {
            let heading = if let Node::Heading(h) = node {
                Some(h.depth)
            } else {
                None
            };
            let mut text = Paragraph::default();
            text.inline(
                node,
                Marks {
                    bold: heading.is_some(),
                    ..Default::default()
                },
                refs,
            );
            DocBlock::Paragraph { text, heading }
        }
        Node::ThematicBreak(_) => DocBlock::Rule,
        _ => DocBlock::plain(
            node.position()
                .map_or("", |p| &source[p.start.offset..p.end.offset]),
        ),
    }
}
