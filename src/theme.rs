pub const THEMES: &[&str] = &[
    "GitHub · System",
    "GitHub Light",
    "GitHub Dark",
    "Monokai",
    "VS Code Default Dark",
    "VS Code Default Light",
    "VS Code Dark+",
    "VS Code Light+",
    "Material Default",
    "Material Ocean",
    "Ayu Dark",
    "Ayu Mirage",
    "Ayu Light",
    "Dracula",
    "Solarized Dark",
    "Solarized Light",
];

/// Store the control positions, since RGB loses hue on gray and saturation on black or white.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct Swatch {
    pub hue: u8,
    pub lightness: u8,
    pub saturation: u8,
}

impl Swatch {
    pub const HUES: u8 = 10;
    pub const MAX: u8 = 10;

    pub(crate) fn hue_label(hue: u8) -> String {
        format!("Hue {}°", u16::from(hue) * 360 / u16::from(Self::HUES))
    }

    pub fn nearest(rgb: u32) -> Self {
        let color = gpui::Hsla::from(gpui::rgb(rgb));
        Self {
            hue: (color.h * Self::HUES as f32).round() as u8 % Self::HUES,
            lightness: (color.l * Self::MAX as f32).round() as u8,
            saturation: (color.s * Self::MAX as f32).round() as u8,
        }
    }

    pub fn normalized(self) -> Self {
        Self {
            hue: self.hue % Self::HUES,
            lightness: self.lightness.min(Self::MAX),
            saturation: self.saturation.min(Self::MAX),
        }
    }

    pub fn rgb(self) -> u32 {
        let value = self.normalized();
        color_rgb(gpui::hsla(
            value.hue as f32 / Self::HUES as f32,
            value.saturation as f32 / Self::MAX as f32,
            value.lightness as f32 / Self::MAX as f32,
            1.,
        ))
    }
}

pub(crate) fn color_rgb(color: gpui::Hsla) -> u32 {
    let c = color.to_rgb();
    let byte = |channel: f32| (channel * 255.).round() as u32;
    (byte(c.r) << 16) | (byte(c.g) << 8) | byte(c.b)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub enum ColorChoice {
    #[default]
    Theme,
    Blue,
    Teal,
    Rose,
    Lilac,
    Custom(u32),
    Hsl(Swatch),
}
impl ColorChoice {
    #[cfg(test)]
    pub const PRESETS: [Self; 5] = [Self::Theme, Self::Blue, Self::Teal, Self::Rose, Self::Lilac];
    pub fn label(self) -> &'static str {
        match self {
            Self::Theme => "Follow code theme",
            _ => "Choose a swatch",
        }
    }
    pub fn seed(self, theme: &str, dark: bool) -> u32 {
        match self {
            Self::Theme if theme.starts_with("Ayu") => 0xffad48,
            Self::Theme if theme.starts_with("Material") => 0x80cbc4,
            Self::Theme if theme.starts_with("Solarized") => 0x2aa198,
            Self::Theme if theme == "Dracula" => 0xbd93f9,
            Self::Theme if theme == "Monokai" => 0xa6e22e,
            Self::Theme if theme.starts_with("VS Code") => 0x007acc,
            Self::Theme => {
                if dark {
                    0x58a6ff
                } else {
                    0x0969da
                }
            }
            Self::Blue => 0x4789e3,
            Self::Teal => 0x259a88,
            Self::Rose => 0xd05d86,
            Self::Lilac => {
                if dark {
                    0xc7baff
                } else {
                    0x584786
                }
            }
            Self::Custom(rgb) => rgb & 0xffffff,
            Self::Hsl(swatch) => swatch.rgb(),
        }
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(from = "SavedColors")]
pub struct InterfaceColors {
    pub accent: ColorChoice,
    pub background: ColorChoice,
}

#[derive(serde::Deserialize)]
struct SavedColors {
    #[serde(default)]
    accent: ColorChoice,
    background: Option<ColorChoice>,
}

impl From<SavedColors> for InterfaceColors {
    fn from(saved: SavedColors) -> Self {
        Self {
            accent: saved.accent,
            // Older preferences used the accent to tint interface surfaces.
            background: saved.background.unwrap_or(saved.accent),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorSetting {
    Accent,
    Background,
}

impl ColorSetting {
    pub fn title(self) -> &'static str {
        match self {
            Self::Accent => "Accent color",
            Self::Background => "Background color",
        }
    }
}

impl std::ops::Index<ColorSetting> for InterfaceColors {
    type Output = ColorChoice;
    fn index(&self, setting: ColorSetting) -> &ColorChoice {
        match setting {
            ColorSetting::Accent => &self.accent,
            ColorSetting::Background => &self.background,
        }
    }
}

impl std::ops::IndexMut<ColorSetting> for InterfaceColors {
    fn index_mut(&mut self, setting: ColorSetting) -> &mut ColorChoice {
        match setting {
            ColorSetting::Accent => &mut self.accent,
            ColorSetting::Background => &mut self.background,
        }
    }
}

fn luminance(color: u32) -> f64 {
    let channel = |shift| {
        let v = f64::from((color >> shift) & 255u32) / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
}

pub(crate) fn contrast(left: u32, right: u32) -> f64 {
    let (a, b) = (luminance(left), luminance(right));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

pub(crate) fn contrasting_ink(surface: u32) -> u32 {
    if contrast(surface, 0) >= contrast(surface, 0xffffff) {
        0
    } else {
        0xffffff
    }
}

fn readable_ink(seed: u32, dark: bool, background: impl Fn(u32) -> u32) -> u32 {
    let end = if dark { 0xffffff } else { 0 };
    (0..=100)
        .map(|amount| mix(seed, end, amount))
        .find(|&ink| contrast(ink, background(ink)) >= 4.5)
        .unwrap_or(end)
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: u32,
    // The background picker needs the original sidebar even when a swatch tints the panel.
    pub theme_sidebar: u32,
    pub panel: u32,
    pub layer: u32,
    pub header: u32,
    pub text: u32,
    pub dim: u32,
    pub code_text: u32,
    pub code_dim: u32,
    pub border: u32,
    // Accent ink is contrast-adjusted for labels, icons and focus rings.
    pub accent: u32,
    pub accent_fill: u32,
    pub tint: u32,
    pub tint_hover: u32,
    pub tint_pressed: u32,
    pub tint_hover_ink: u32,
    pub tint_pressed_ink: u32,
    pub on_accent: u32,
    pub plus: u32,
    pub minus: u32,
    pub add_bg: u32,
    pub del_bg: u32,
    pub find: u32,
    pub dark: bool,
    syntax: [u32; 7],
}
pub(crate) fn mix(a: u32, b: u32, p: u32) -> u32 {
    let c = |shift: u32| (((a >> shift) & 255) * (100 - p) + ((b >> shift) & 255) * p) / 100;
    (c(16) << 16) | (c(8) << 8) | c(0)
}

// Material 3 uses the control's foreground as an 8% hover state layer.
const HOVER_PERCENT: u32 = 8;
pub(crate) const HOVER_OPACITY: f32 = HOVER_PERCENT as f32 / 100.;

fn hover(background: u32, foreground: u32) -> u32 {
    mix(background, foreground, HOVER_PERCENT)
}

fn selection_tint(background: u32, fill: u32) -> u32 {
    let tint = mix(background, fill, 20);
    if contrast(tint, background) < 1.05 {
        mix(tint, contrasting_ink(background), 8)
    } else {
        tint
    }
}

impl Palette {
    // Lift the tinted layer itself so custom backgrounds keep their hue.
    // Light themes already distinguish their floating surfaces with shadow.
    pub fn for_menu(mut self) -> Self {
        if self.dark {
            self.layer = mix(self.layer, 0xffffff, 3);
        }
        self.with_readable_labels(self.layer)
    }

    pub fn for_dialog(mut self) -> Self {
        if self.dark {
            self.panel = mix(self.layer, 0xffffff, 7);
        }
        self.with_controls_on(self.panel)
    }

    fn with_controls_on(self, surface: u32) -> Self {
        let mut palette = self.with_readable_labels(surface);
        palette.text = readable_ink(palette.text, self.dark, |ink| hover(surface, ink));
        palette
    }

    fn with_readable_labels(self, surface: u32) -> Self {
        let ink = |color| readable_ink(color, self.dark, |_| surface);
        Self {
            text: ink(self.text),
            dim: ink(self.dim),
            plus: ink(self.plus),
            minus: ink(self.minus),
            ..self
        }
    }

    pub fn new(name: &str, system_dark: bool) -> Self {
        Self::with_colors(name, system_dark, InterfaceColors::default())
    }
    pub fn with_colors(name: &str, system_dark: bool, interface: InterfaceColors) -> Self {
        let name = if name == THEMES[0] && system_dark {
            "GitHub Dark"
        } else {
            name
        };
        // Use VS Code's sideBar.background, including the inherited defaults for Dark+ and Light+.
        // Editor colors are background, foreground, comment, string, keyword, function, type,
        // constant and property.
        let (dark, theme_sidebar, colors) = match name {
            "GitHub Dark" => (
                true,
                0x010409,
                [
                    0x0d1117, 0xe6edf3, 0x8b949e, 0xa5d6ff, 0xff7b72, 0xd2a8ff, 0xffa657, 0x79c0ff,
                    0x7ee787,
                ],
            ),
            "Monokai" => (
                true,
                0x1e1f1c,
                [
                    0x272822, 0xf8f8f2, 0x989683, 0xe6db74, 0xf92672, 0xa6e22e, 0x66d9ef, 0xae81ff,
                    0xfd971f,
                ],
            ),
            "VS Code Default Dark" => (
                true,
                0x191a1b,
                [
                    0x121314, 0xbbbebf, 0x8b949e, 0xa5d6ff, 0xff7b72, 0xd2a8ff, 0xffa657, 0x79c0ff,
                    0x7ee787,
                ],
            ),
            "VS Code Default Light" => (
                false,
                0xfafafd,
                [
                    0xffffff, 0x202020, 0x6e7781, 0x0a3069, 0xcf222e, 0x8250df, 0x953800, 0x0550ae,
                    0x116329,
                ],
            ),
            "Material Default" => (
                true,
                0x263238,
                [
                    0x263238, 0xeeffff, 0x84979f, 0xc3e88d, 0xc792ea, 0x82aaff, 0xffcb6b, 0xf78c6c,
                    0x89ddff,
                ],
            ),
            "VS Code Dark+" => (
                true,
                0x252526,
                [
                    0x1e1e1e, 0xd4d4d4, 0x6a9955, 0xce9178, 0x569cd6, 0xdcdcaa, 0x4ec9b0, 0xb5cea8,
                    0x9cdcfe,
                ],
            ),
            "VS Code Light+" => (
                false,
                0xf3f3f3,
                [
                    0xffffff, 0x000000, 0x008000, 0xa31515, 0x0000ff, 0x795e26, 0x267f99, 0x098658,
                    0x001080,
                ],
            ),
            "Material Ocean" => (
                true,
                0x0f111a,
                [
                    0x0f111a, 0xabb2bf, 0x717a99, 0xc3e88d, 0xc792ea, 0x82aaff, 0xffcb6b, 0xf78c6c,
                    0x89ddff,
                ],
            ),
            "Ayu Dark" => (
                true,
                0x0d1017,
                [
                    0x10141c, 0xbfbdb6, 0x878b91, 0xaad94c, 0xff8f40, 0xffb454, 0x59c2ff, 0xd2a6ff,
                    0x73b8ff,
                ],
            ),
            "Ayu Mirage" => (
                true,
                0x1f2430,
                [
                    0x242936, 0xcccac2, 0x888e9c, 0xd5ff80, 0xffad66, 0xffd173, 0x73d0ff, 0xdfbfff,
                    0x80bfff,
                ],
            ),
            "Ayu Light" => (
                false,
                0xf8f9fa,
                [
                    0xfcfcfc, 0x575f66, 0x787d81, 0x618600, 0xb64c00, 0x966600, 0x167baa, 0x9354ab,
                    0x2877a4,
                ],
            ),
            "Dracula" => (
                true,
                0x21222c,
                [
                    0x282a36, 0xf8f8f2, 0x8998c6, 0xf1fa8c, 0xff79c6, 0x50fa7b, 0x8be9fd, 0xbd93f9,
                    0xffb86c,
                ],
            ),
            "Solarized Dark" => (
                true,
                0x00212b,
                [
                    0x002b36, 0x93a1a1, 0x839496, 0x2aa198, 0x859900, 0x268bd2, 0xb58900, 0xd33682,
                    0xcb4b16,
                ],
            ),
            "Solarized Light" => (
                false,
                0xeee8d5,
                [
                    0xfdf6e3, 0x586e75, 0x657b83, 0x208781, 0x707d00, 0x2176ac, 0x947000, 0xb52f6e,
                    0xb44918,
                ],
            ),
            _ => (
                false,
                0xf6f8fa,
                [
                    0xffffff, 0x1f2328, 0x59636e, 0x0a3069, 0xcf222e, 0x8250df, 0x953800, 0x0550ae,
                    0x116329,
                ],
            ),
        };
        let [
            bg,
            text,
            comment,
            string,
            keyword,
            function,
            ty,
            constant,
            property,
        ] = colors;
        // A swatch tints each of the theme's own surfaces equally. Only ink
        // colors need contrast correction, so use the original swatch here.
        let tint_surface = |base| match interface.background {
            ColorChoice::Theme => base,
            choice => mix(base, choice.seed(name, dark), 8),
        };
        let bg = tint_surface(bg);
        let panel = tint_surface(theme_sidebar);
        let raised = |base| mix(base, if dark { 0xffffff } else { 0 }, 6);
        let layer = raised(panel);
        let header = raised(bg);
        let seed = interface.accent.seed(name, dark);
        let accent_fill = if dark {
            readable_ink(seed, dark, |ink| mix(bg, ink, 20))
        } else {
            seed
        };
        let tint = selection_tint(bg, accent_fill);
        let accent = readable_ink(accent_fill, dark, |_| tint);
        let accent = readable_ink(accent, dark, |_| panel);
        let tint_hover = hover(tint, accent);
        let tint_pressed = mix(tint, accent, 12);
        let code_dim = mix(text, bg, 34);
        let plus = if dark { 0x58d19a } else { 0x177047 };
        let minus = if dark { 0xff9299 } else { 0xb63b4d };
        let add_bg = mix(bg, plus, 11);
        let del_bg = mix(bg, minus, 11);
        Self {
            bg,
            theme_sidebar,
            panel,
            layer,
            header,
            text,
            dim: code_dim,
            code_text: readable_ink(text, dark, |_| bg),
            code_dim: readable_ink(code_dim, dark, |_| bg),
            border: mix(bg, text, 19),
            accent,
            accent_fill,
            on_accent: contrasting_ink(accent_fill),
            tint,
            tint_hover,
            tint_pressed,
            tint_hover_ink: readable_ink(accent, dark, |_| tint_hover),
            tint_pressed_ink: readable_ink(accent, dark, |_| tint_pressed),
            plus: readable_ink(plus, dark, |_| add_bg),
            minus: readable_ink(minus, dark, |_| del_bg),
            add_bg,
            del_bg,
            find: mix(
                bg,
                if dark { 0xffbf55 } else { 0xffbc25 },
                if dark { 38 } else { 52 },
            ),
            dark,
            syntax: [comment, string, keyword, function, ty, constant, property],
        }
        .with_controls_on(layer)
        .with_controls_on(header)
    }

    pub(crate) fn side_panel(&self) -> u32 {
        mix(self.panel, if self.dark { 0xffffff } else { 0 }, 5)
    }

    pub(crate) fn accent_outline(&self, surface: u32) -> Option<u32> {
        (contrast(self.accent_fill, surface) < 3.).then_some(self.accent)
    }

    pub fn warning(&self) -> u32 {
        readable_ink(self.warning_on(self.layer), self.dark, |_| self.panel)
    }

    pub(crate) fn warning_on(&self, surface: u32) -> u32 {
        readable_ink(
            if self.dark { 0xffa657 } else { 0xb54b00 },
            self.dark,
            |_| surface,
        )
    }

    // Row labels are shaped before GPUI applies hover styles. Use ink
    // that works on both backgrounds without reshaping on pointer movement.
    pub(crate) fn for_row(self, selected: bool) -> Self {
        self.with_readable_labels(self.row_hover(selected))
    }

    pub(crate) fn row_hover(&self, selected: bool) -> u32 {
        if selected {
            self.tint_hover
        } else {
            // Use the stable theme foreground even after adjusting row labels.
            hover(self.panel, self.code_text)
        }
    }

    pub(crate) fn for_tabs(self) -> Self {
        Self {
            dim: self.for_row(false).dim,
            ..self.with_readable_labels(self.tab_hover(true))
        }
    }

    pub(crate) fn tab_hover(&self, active: bool) -> u32 {
        self.neutral_hover(if active { self.layer } else { self.panel })
    }

    pub(crate) fn neutral_hover(&self, surface: u32) -> u32 {
        hover(surface, self.text)
    }

    pub fn note_bg(&self) -> u32 {
        mix(
            self.bg,
            if self.dark { 0xff8435 } else { 0xe96c18 },
            if self.dark { 30 } else { 26 },
        )
    }
    pub fn tree_guide(&self) -> u32 {
        mix(self.panel, self.border, 46)
    }
    pub fn gap_surface(&self) -> u32 {
        mix(self.bg, self.header, 60)
    }

    pub fn action_colors(&self, pressed: bool) -> (u32, u32) {
        let surface = if pressed {
            mix(self.accent_fill, self.on_accent, 12)
        } else {
            hover(self.accent_fill, self.on_accent)
        };
        (surface, contrasting_ink(surface))
    }
    pub fn file_outline(&self, status: char) -> Option<u32> {
        match status {
            'A' => Some(mix(self.bg, self.plus, 35)),
            'D' => Some(mix(self.bg, self.minus, 35)),
            _ => None,
        }
    }
    pub fn token(&self, kind: usize) -> u32 {
        match kind {
            0 => self.syntax[0],
            1 | 2 => self.syntax[1],
            3 | 4 => self.syntax[2],
            5 | 6 => self.syntax[3],
            7 | 8 => self.syntax[4],
            9..=11 => self.syntax[5],
            12..=15 => self.syntax[6],
            17 | 19 => self.syntax[4], // Markdown titles and strong emphasis
            18 => self.syntax[2],
            20 | 21 | 24 => self.syntax[6], // Links and labels
            22 => self.syntax[1],           // Literal code
            23 => self.syntax[5],           // Booleans
            _ => self.code_dim,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choices() -> impl Iterator<Item = ColorChoice> + Clone {
        ColorChoice::PRESETS.into_iter().chain(
            [
                0, 0xffffff, 0xfffdf7, 0x777777, 0xff00ff, 0x00ffff, 0xffff00, 0x22c55e,
            ]
            .map(ColorChoice::Custom),
        )
    }

    #[test]
    fn light_accents_use_the_original_swatch_for_fills_and_tints() {
        let ayu = Palette::new("Ayu Light", false);
        assert_eq!((ayu.accent_fill, ayu.tint), (0xffad48, 0xfcecd8));
        assert_ne!(ayu.accent_fill, ayu.accent);
        let github = |color| {
            Palette::with_colors(
                "GitHub Light",
                false,
                InterfaceColors {
                    accent: ColorChoice::Custom(color),
                    ..Default::default()
                },
            )
        };
        let green = github(0x22c55e);
        assert_eq!((green.accent_fill, green.tint), (0x22c55e, 0xd2f3de));
        let white = github(0xffffff);
        assert_eq!(white.accent_fill, 0xffffff);
        assert!(white.accent_outline(white.panel).is_some());
        assert!(contrast(white.bg, white.tint) >= 1.05);
    }

    #[test]
    fn github_dark_keeps_editor_contrast_separate_from_floating_surfaces() {
        let p = Palette::new("GitHub Dark", false);
        assert_eq!(p.side_panel(), 0x0d1015);
        assert_eq!(p.header, 0x1b1f24);
        assert_eq!(p.gap_surface(), 0x15191e);
        assert_eq!(p.for_menu().layer, 0x171a1d);
        let dialog = p.for_dialog();
        assert_eq!(dialog.panel, 0x202327);
        assert_eq!(dialog.for_row(false).row_hover(false), 0x2f3337);
    }

    #[test]
    fn follow_code_theme_uses_the_editor_and_sidebar_backgrounds() {
        for &name in THEMES {
            for system_dark in [false, true] {
                let (editor, sidebar) = match name {
                    "GitHub · System" if system_dark => (0x0d1117, 0x010409),
                    "GitHub · System" | "GitHub Light" => (0xffffff, 0xf6f8fa),
                    "GitHub Dark" => (0x0d1117, 0x010409),
                    "Monokai" => (0x272822, 0x1e1f1c),
                    "VS Code Default Dark" => (0x121314, 0x191a1b),
                    "VS Code Default Light" => (0xffffff, 0xfafafd),
                    "VS Code Dark+" => (0x1e1e1e, 0x252526),
                    "VS Code Light+" => (0xffffff, 0xf3f3f3),
                    "Material Default" => (0x263238, 0x263238),
                    "Material Ocean" => (0x0f111a, 0x0f111a),
                    "Ayu Dark" => (0x10141c, 0x0d1017),
                    "Ayu Mirage" => (0x242936, 0x1f2430),
                    "Ayu Light" => (0xfcfcfc, 0xf8f9fa),
                    "Dracula" => (0x282a36, 0x21222c),
                    "Solarized Dark" => (0x002b36, 0x00212b),
                    "Solarized Light" => (0xfdf6e3, 0xeee8d5),
                    _ => panic!("Missing background expectations for {name}"),
                };
                let palette = Palette::new(name, system_dark);
                assert_eq!(palette.bg, editor, "{name}");
                assert_eq!(palette.panel, sidebar, "{name}");
                let end = if palette.dark { 0xffffff } else { 0 };
                assert_eq!(palette.layer, mix(sidebar, end, 6), "{name}");
                let header = mix(editor, end, 6);
                assert_eq!(palette.header, header, "{name}");
                assert_eq!(palette.gap_surface(), mix(editor, header, 60), "{name}");
            }
        }
    }

    #[test]
    fn floating_surfaces_keep_the_theme_and_readable_labels() {
        for &name in THEMES {
            for system_dark in [false, true] {
                for background in choices() {
                    let p = Palette::with_colors(
                        name,
                        system_dark,
                        InterfaceColors {
                            background,
                            ..Default::default()
                        },
                    );
                    let menu = p.for_menu();
                    let dialog = p.for_dialog();
                    if p.dark {
                        assert!(luminance(p.layer) < luminance(menu.layer));
                        assert!(luminance(menu.layer) < luminance(dialog.panel));
                    } else {
                        assert_eq!(menu.layer, p.layer);
                        assert_eq!(dialog.panel, p.panel);
                    }
                    for (palette, surface) in [(menu, menu.layer), (dialog, dialog.panel)] {
                        assert_eq!(palette.accent, p.accent);
                        for ink in [palette.text, palette.dim, palette.warning(), palette.minus] {
                            assert!(
                                contrast(ink, surface) >= 4.5,
                                "{name} {ink:x} on {surface:x}"
                            );
                        }
                    }
                    for base in [p, dialog] {
                        let row = base.for_row(false);
                        let hover = row.row_hover(false);
                        assert_eq!(hover, base.row_hover(false));
                        assert_eq!(luminance(hover) > luminance(base.panel), p.dark, "{name}");
                        assert_ne!(hover, base.panel);
                        for surface in [base.panel, hover] {
                            for ink in [
                                row.text,
                                row.dim,
                                row.plus,
                                row.minus,
                                row.warning_on(hover),
                            ] {
                                assert!(
                                    contrast(ink, surface) >= 4.5,
                                    "{name} {ink:x} on {surface:x}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn selected_rows_and_buttons_keep_their_accent_and_contrast() {
        for &name in THEMES {
            for system_dark in [false, true] {
                for accent in choices() {
                    let p = Palette::with_colors(
                        name,
                        system_dark,
                        InterfaceColors {
                            accent,
                            background: ColorChoice::Teal,
                        },
                    );
                    assert_eq!(p.row_hover(true), p.tint_hover);
                    assert_ne!(p.tint_hover, p.layer);
                    assert_ne!(p.tint_hover, p.tint);
                    assert_ne!(p.tint_pressed, p.tint_hover);
                    let row = p.for_row(true);
                    for bg in [p.tint, p.tint_hover] {
                        for ink in [
                            row.text,
                            row.dim,
                            row.plus,
                            row.minus,
                            row.warning_on(p.tint_hover),
                        ] {
                            assert!(
                                contrast(ink, bg) >= 4.5,
                                "{name} {accent:?} {ink:x} on {bg:x}"
                            );
                        }
                    }
                    for (bg, ink) in [
                        (p.tint_hover, p.tint_hover_ink),
                        (p.tint_pressed, p.tint_pressed_ink),
                    ] {
                        assert!(
                            contrast(ink, bg) >= 4.5,
                            "{name} {accent:?} {ink:x} on {bg:x}"
                        );
                        assert!(
                            contrast(p.accent, bg) >= 3.,
                            "{name} {accent:?} accent icon on {bg:x}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn interface_color_choices_are_independent_in_every_theme() {
        for &name in THEMES {
            for system_dark in [false, true] {
                let theme = Palette::new(name, system_dark);
                let palette_for = |accent, background| {
                    Palette::with_colors(name, system_dark, InterfaceColors { accent, background })
                };
                for background in choices() {
                    let base = palette_for(ColorChoice::Theme, background);
                    let tinted = |color| match background {
                        ColorChoice::Theme => color,
                        choice => mix(color, choice.seed(name, theme.dark), 8),
                    };
                    let end = if theme.dark { 0xffffff } else { 0 };
                    let editor = tinted(theme.bg);
                    let panel = tinted(theme.panel);
                    let header = mix(editor, end, 6);
                    for accent in choices() {
                        let p = palette_for(accent, background);
                        assert_eq!(p.theme_sidebar, theme.panel);
                        assert_eq!((p.bg, p.panel), (editor, panel));
                        assert_eq!(p.layer, mix(panel, end, 6));
                        assert_eq!(p.side_panel(), mix(panel, end, 5));
                        assert_eq!(p.header, header);
                        assert_eq!(p.gap_surface(), mix(editor, header, 60));
                        if contrast(theme.code_text, editor) >= 4.5 {
                            assert_eq!(p.code_text, theme.code_text);
                        }
                        assert!(contrast(p.code_text, editor) >= 4.5);
                        assert!(contrast(p.code_dim, editor) >= 4.5);
                        assert_eq!(p.syntax, theme.syntax);
                        assert!(contrast(p.plus, p.add_bg) >= 4.5);
                        assert!(contrast(p.minus, p.del_bg) >= 4.5);
                        if p.dark {
                            assert_eq!(p.accent_fill, p.accent);
                        } else {
                            assert_eq!(p.accent_fill, accent.seed(name, false));
                        }
                        let tint = mix(editor, p.accent_fill, 20);
                        if contrast(tint, editor) >= 1.05 {
                            assert_eq!(p.tint, tint);
                        }
                        assert!(contrast(p.tint, editor) >= 1.05);
                        assert_eq!(p.tint_hover, mix(p.tint, p.accent, 8));
                        assert_eq!(p.action_colors(false).0, mix(p.accent_fill, p.on_accent, 8));
                        assert!(contrast(p.on_accent, p.accent_fill) >= 4.5);
                        assert!(contrast(p.accent, p.tint) >= 4.5);
                        assert_eq!(
                            (p.add_bg, p.del_bg, p.note_bg(), p.find),
                            (base.add_bg, base.del_bg, base.note_bg(), base.find)
                        );
                        assert!(
                            contrast(p.accent, p.panel) >= 4.5,
                            "{name} {background:?} {accent:?} panel label"
                        );
                        for surface in [
                            p.bg,
                            p.panel,
                            p.side_panel(),
                            p.layer,
                            p.header,
                            p.gap_surface(),
                        ] {
                            let edge = p.accent_outline(surface).unwrap_or(p.accent_fill);
                            assert!(
                                contrast(edge, surface) >= 3.,
                                "{name} {edge:x} on {surface:x}"
                            );
                            assert!(contrast(p.text, surface) >= 4.5, "{name} {surface:x}");
                            assert!(contrast(p.dim, surface) >= 4.5, "{name} {surface:x}");
                            assert!(contrast(p.accent, surface) >= 3., "{name} {surface:x}");
                            assert!(
                                contrast(p.text, p.neutral_hover(surface)) >= 4.5,
                                "{name} {background:?} hovered button on {surface:x}"
                            );
                        }
                        let dialog = p.for_dialog();
                        assert!(
                            contrast(dialog.text, dialog.neutral_hover(dialog.panel)) >= 4.5,
                            "{name} {background:?} dialog button"
                        );
                        let tabs = p.for_tabs();
                        assert_eq!(tabs.layer, p.layer);
                        assert_eq!(tabs.dim, p.for_row(false).dim);
                        assert_ne!(tabs.border, tabs.layer);
                        for active in [false, true] {
                            let hover = tabs.tab_hover(active);
                            let resting = if active { tabs.layer } else { tabs.panel };
                            let ink = if active { tabs.text } else { tabs.dim };
                            assert_eq!(hover, mix(resting, tabs.text, 8));
                            assert_ne!(hover, resting);
                            assert_ne!(hover, tabs.tab_hover(!active));
                            assert!(
                                contrast(ink, resting) >= 4.5 && contrast(ink, hover) >= 4.5,
                                "{name} {background:?} {accent:?} tab {hover:x}"
                            );
                        }
                    }
                }
            }
        }
    }
}
