//! VS Code token rules resolved by scripts/typescript-themes.cjs. Decode them
//! once, keeping per-token rendering and theme switches independent of parsing.
use crate::syntax::{grammar, typescript::CAPTURES};
use gpui::{FontStyle, FontWeight, HighlightStyle, StrikethroughStyle, UnderlineStyle, px, rgb};
use std::{collections::HashMap, sync::LazyLock};

#[derive(Clone, Copy)]
pub(super) struct Style {
    color: u32,
    alpha: u32,
    italic: bool,
    bold: bool,
    underline: bool,
    strikethrough: bool,
}

impl Style {
    fn parse(value: &str) -> Self {
        let mut parts = value.split_ascii_whitespace();
        let hex = parts.next().unwrap();
        let color = u32::from_str_radix(&hex[..6], 16).unwrap();
        let alpha = if hex.len() == 6 {
            255
        } else {
            u32::from_str_radix(&hex[6..], 16).unwrap()
        };
        let mut style = Self {
            color,
            alpha,
            italic: false,
            bold: false,
            underline: false,
            strikethrough: false,
        };
        for part in parts {
            match part {
                "italic" => style.italic = true,
                "bold" => style.bold = true,
                "strikethrough" => style.strikethrough = true,
                "underline" => style.underline = true,
                _ => panic!("Unknown bundled token style {part}"),
            }
        }
        style
    }

    pub(super) fn color(self, background: u32) -> u32 {
        if self.alpha == 255 {
            return self.color;
        }
        // GPUI blends translucent highlights against the base text. Resolve
        // translucent Ayu inks against the editor surface instead.
        let blend = |shift: u32| {
            let fg = (self.color >> shift) & 255;
            let bg = (background >> shift) & 255;
            (fg * self.alpha + bg * (255 - self.alpha) + 127) / 255
        };
        (blend(16) << 16) | (blend(8) << 8) | blend(0)
    }

    pub(super) fn highlight(self, background: u32) -> HighlightStyle {
        HighlightStyle {
            color: Some(rgb(self.color(background)).into()),
            font_style: self.italic.then_some(FontStyle::Italic),
            font_weight: self.bold.then_some(FontWeight::BOLD),
            strikethrough: self.strikethrough.then_some(StrikethroughStyle {
                thickness: px(1.),
                color: None,
            }),
            underline: self.underline.then_some(UnderlineStyle {
                thickness: px(1.),
                color: None,
                wavy: false,
            }),
            ..Default::default()
        }
    }
}

fn styles(rules: HashMap<String, String>) -> Vec<Style> {
    let mut by_name = HashMap::new();
    for (description, names) in &rules {
        let style = Style::parse(description);
        for name in names.split_ascii_whitespace() {
            assert!(
                by_name.insert(name, style).is_none(),
                "Duplicate token style {name}"
            );
        }
    }
    let mut styles: Vec<_> = CAPTURES.iter().map(|name| by_name[name]).collect();
    for &profile in grammar::PROFILES {
        for raw in 0..grammar::STRIDE {
            let role = grammar::name(raw);
            let parent = match role {
                "constructor" => "type",
                "namespace" | "label" => "variable",
                "variable.builtin" => "variable.this",
                _ => role.split('.').next().unwrap(),
            };
            let style = by_name
                .get(format!("{profile}:{role}").as_str())
                .or_else(|| by_name.get(format!("{profile}:{parent}").as_str()))
                .or_else(|| by_name.get(role))
                .or_else(|| by_name.get(parent))
                .unwrap_or(&by_name["foreground"]);
            styles.push(*style);
        }
    }
    styles
}

pub(super) fn for_theme(name: &str) -> &'static [Style] {
    static THEMES: LazyLock<HashMap<String, Vec<Style>>> = LazyLock::new(|| {
        let data = include_str!("../../assets/themes/typescript.json");
        let themes: HashMap<String, HashMap<String, String>> = serde_json::from_str(data).unwrap();
        themes
            .into_iter()
            .map(|(name, rules)| (name, styles(rules)))
            .collect()
    });
    THEMES.get(name).unwrap_or_else(|| &THEMES["GitHub Light"])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{syntax::highlight_snippet, theme::Palette};

    #[test]
    fn switching_themes_recolors_cached_typescript_and_jsx() {
        let ts = highlight_snippet("function Card(props: Props) { return props; }", "ts");
        let tsx = highlight_snippet("const view = <Card title='Hi'><span /></Card>;", "tsx");
        let token = |line: &crate::git::Line, word: &str| {
            let offset = line.text.find(word).unwrap();
            line.tokens
                .iter()
                .find(|(range, _)| range.contains(&offset))
                .unwrap()
                .1
        };
        let ids = [
            token(&ts[0], "function"),
            token(&ts[0], "Card"),
            token(&ts[0], "props"),
            token(&ts[0], "return"),
            token(&tsx[0], "Card"),
            token(&tsx[0], "title"),
            token(&tsx[0], "span"),
        ];
        // VS Code declaration, function, parameter, control flow, component,
        // JSX attribute and intrinsic tag, sampled with the same grammar inputs.
        for (name, expected) in [
            (
                "GitHub Light",
                [
                    0xcf222e, 0x6639ba, 0x953800, 0xcf222e, 0x0550ae, 0x0550ae, 0x0550ae,
                ],
            ),
            (
                "GitHub Dark",
                [
                    0xff7b72, 0xd2a8ff, 0xffa657, 0xff7b72, 0x7ee787, 0x79c0ff, 0x7ee787,
                ],
            ),
            (
                "Monokai",
                [
                    0x66d9ef, 0xa6e22e, 0xfd971f, 0xf92672, 0x66d9ef, 0xa6e22e, 0xf92672,
                ],
            ),
            (
                "Monokai Light",
                [
                    0x28c6e4, 0x6aaf19, 0xfd971f, 0xf92672, 0x28c6e4, 0x6aaf19, 0xf92672,
                ],
            ),
            (
                "VS Code Default Dark",
                [
                    0x569cd6, 0xd2a8ff, 0xffa657, 0x569cd6, 0x7ee787, 0x9cdcfe, 0x7ee787,
                ],
            ),
            (
                "VS Code Default Light",
                [
                    0x0550ae, 0x8250df, 0x953800, 0x0550ae, 0x116329, 0xe50000, 0x116329,
                ],
            ),
            (
                "VS Code Dark+",
                [
                    0x569cd6, 0xdcdcaa, 0x9cdcfe, 0xc586c0, 0x4ec9b0, 0x9cdcfe, 0x569cd6,
                ],
            ),
            (
                "VS Code Light+",
                [
                    0x0000ff, 0x795e26, 0x001080, 0xaf00db, 0x267f99, 0xe50000, 0x800000,
                ],
            ),
            (
                "Material Default",
                [
                    0xc792ea, 0x82aaff, 0xeeffff, 0x89ddff, 0xffcb6b, 0xc792ea, 0xf07178,
                ],
            ),
            (
                "Material Ocean",
                [
                    0xc792ea, 0x82aaff, 0xbabed8, 0x89ddff, 0xffcb6b, 0xc792ea, 0xf07178,
                ],
            ),
            (
                "Ayu Dark",
                [
                    0xff8f40, 0xffb454, 0xd2a6ff, 0xff8f40, 0x59c2ff, 0xffb454, 0x39bae6,
                ],
            ),
            (
                "Ayu Mirage",
                [
                    0xffa659, 0xffcd66, 0xdfbfff, 0xffa659, 0x73d0ff, 0xffcd66, 0x5ccfe6,
                ],
            ),
            (
                "Ayu Light",
                [
                    0xfa8532, 0xeba400, 0xa37acc, 0xfa8532, 0x22a4e6, 0xeba400, 0x55b4d4,
                ],
            ),
            (
                "Dracula",
                [
                    0xff79c6, 0x50fa7b, 0xffb86c, 0xff79c6, 0x8be9fd, 0x50fa7b, 0xff79c6,
                ],
            ),
            (
                "Solarized Dark",
                [
                    0x93a1a1, 0x268bd2, 0x839496, 0x859900, 0x859900, 0x93a1a1, 0x268bd2,
                ],
            ),
            (
                "Solarized Light",
                [
                    0x586e75, 0x268bd2, 0x657b83, 0x859900, 0x859900, 0x93a1a1, 0x268bd2,
                ],
            ),
        ] {
            let p = Palette::new(name, false);
            assert_eq!(ids.map(|id| p.token(id)), expected, "{name}");
            assert_eq!(
                ids.map(|id| p.token_style(id).color),
                expected.map(|c| Some(rgb(c).into())),
                "{name}"
            );
        }
        for (dark, name) in [(false, "GitHub Light"), (true, "GitHub Dark")] {
            let system = Palette::new("GitHub · System", dark);
            let fixed = Palette::new(name, dark);
            assert_eq!(
                ids.map(|id| system.token_style(id)),
                ids.map(|id| fixed.token_style(id))
            );
        }
        let style = |theme, index: usize| Palette::new(theme, false).token_style(ids[index]);
        assert_eq!(
            style("Solarized Dark", 0).font_weight,
            Some(FontWeight::BOLD)
        );
        assert_eq!(style("Dracula", 5).font_style, Some(FontStyle::Italic));
        assert_eq!(style("Ayu Light", 2).font_style, None);
        assert_eq!(style("Monokai", 2).font_style, Some(FontStyle::Italic));
    }
}
