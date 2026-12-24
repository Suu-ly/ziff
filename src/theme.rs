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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub enum ColorChoice {
    #[default]
    Theme,
    Blue,
    Teal,
    Rose,
    Lilac,
    Custom(u32),
}
impl ColorChoice {
    #[cfg(test)]
    pub const PRESETS: [Self; 5] = [Self::Theme, Self::Blue, Self::Teal, Self::Rose, Self::Lilac];
    pub fn from_color(color: gpui::Hsla) -> Self {
        let c = color.to_rgb();
        let byte = |channel: f32| (channel * 255.).round() as u32;
        Self::Custom((byte(c.r) << 16) | (byte(c.g) << 8) | byte(c.b))
    }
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

fn contrast(left: u32, right: u32) -> f64 {
    let (a, b) = (luminance(left), luminance(right));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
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
    pub panel: u32,
    pub layer: u32,
    pub text: u32,
    pub dim: u32,
    pub code_text: u32,
    pub code_dim: u32,
    pub border: u32,
    pub accent: u32,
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
impl Palette {
    // Lift the tinted layer itself so custom backgrounds keep their hue.
    // Light themes already distinguish their floating surfaces with shadow.
    pub fn for_menu(mut self) -> Self {
        if self.dark {
            self.layer = mix(self.layer, 0xffffff, 3);
            self.adjust_floating_ink(self.layer);
        }
        self
    }

    pub fn for_dialog(mut self) -> Self {
        if self.dark {
            self.panel = mix(self.layer, 0xffffff, 7);
            self.adjust_floating_ink(self.panel);
        }
        self
    }

    fn adjust_floating_ink(&mut self, surface: u32) {
        self.text = readable_ink(self.text, self.dark, |_| surface);
        self.dim = readable_ink(self.dim, self.dark, |_| surface);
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
        // background, foreground, comment, string, keyword, function, type, constant, property
        let (dark, colors) = match name {
            "GitHub Dark" => (
                true,
                [
                    0x0d1117, 0xe6edf3, 0x8b949e, 0xa5d6ff, 0xff7b72, 0xd2a8ff, 0xffa657, 0x79c0ff,
                    0x7ee787,
                ],
            ),
            "Monokai" => (
                true,
                [
                    0x272822, 0xf8f8f2, 0x989683, 0xe6db74, 0xf92672, 0xa6e22e, 0x66d9ef, 0xae81ff,
                    0xfd971f,
                ],
            ),
            "VS Code Default Dark" => (
                true,
                [
                    0x121314, 0xbbbebf, 0x8b949e, 0xa5d6ff, 0xff7b72, 0xd2a8ff, 0xffa657, 0x79c0ff,
                    0x7ee787,
                ],
            ),
            "VS Code Default Light" => (
                false,
                [
                    0xffffff, 0x202020, 0x6e7781, 0x0a3069, 0xcf222e, 0x8250df, 0x953800, 0x0550ae,
                    0x116329,
                ],
            ),
            "Material Default" => (
                true,
                [
                    0x263238, 0xeeffff, 0x84979f, 0xc3e88d, 0xc792ea, 0x82aaff, 0xffcb6b, 0xf78c6c,
                    0x89ddff,
                ],
            ),
            "VS Code Dark+" => (
                true,
                [
                    0x1e1e1e, 0xd4d4d4, 0x6a9955, 0xce9178, 0x569cd6, 0xdcdcaa, 0x4ec9b0, 0xb5cea8,
                    0x9cdcfe,
                ],
            ),
            "VS Code Light+" => (
                false,
                [
                    0xffffff, 0x000000, 0x008000, 0xa31515, 0x0000ff, 0x795e26, 0x267f99, 0x098658,
                    0x001080,
                ],
            ),
            "Material Ocean" => (
                true,
                [
                    0x0f111a, 0xabb2bf, 0x717a99, 0xc3e88d, 0xc792ea, 0x82aaff, 0xffcb6b, 0xf78c6c,
                    0x89ddff,
                ],
            ),
            "Ayu Dark" => (
                true,
                [
                    0x0b0e14, 0xbfbdb6, 0x878b91, 0xaad94c, 0xff8f40, 0xffb454, 0x59c2ff, 0xd2a6ff,
                    0x73b8ff,
                ],
            ),
            "Ayu Mirage" => (
                true,
                [
                    0x1f2430, 0xcccac2, 0x888e9c, 0xd5ff80, 0xffad66, 0xffd173, 0x73d0ff, 0xdfbfff,
                    0x80bfff,
                ],
            ),
            "Ayu Light" => (
                false,
                [
                    0xfafafa, 0x575f66, 0x787d81, 0x618600, 0xb64c00, 0x966600, 0x167baa, 0x9354ab,
                    0x2877a4,
                ],
            ),
            "Dracula" => (
                true,
                [
                    0x282a36, 0xf8f8f2, 0x8998c6, 0xf1fa8c, 0xff79c6, 0x50fa7b, 0x8be9fd, 0xbd93f9,
                    0xffb86c,
                ],
            ),
            "Solarized Dark" => (
                true,
                [
                    0x002b36, 0x93a1a1, 0x839496, 0x2aa198, 0x859900, 0x268bd2, 0xb58900, 0xd33682,
                    0xcb4b16,
                ],
            ),
            "Solarized Light" => (
                false,
                [
                    0xfdf6e3, 0x586e75, 0x657b83, 0x208781, 0x707d00, 0x2176ac, 0x947000, 0xb52f6e,
                    0xb44918,
                ],
            ),
            _ => (
                false,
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
        let tone = |choice: ColorChoice| {
            readable_ink(choice.seed(name, dark), dark, |ink| mix(bg, ink, 20))
        };
        let accent = tone(interface.accent);
        let tint_hover = mix(bg, accent, 25);
        let tint_pressed = mix(bg, accent, 30);
        let (panel, layer) = match interface.background {
            ColorChoice::Theme => (bg, mix(bg, if dark { 0xffffff } else { 0 }, 6)),
            choice => {
                let surface = tone(choice);
                (mix(bg, surface, 5), mix(bg, surface, 10))
            }
        };
        let code_dim = mix(text, bg, 34);
        let plus = if dark { 0x58d19a } else { 0x177047 };
        let minus = if dark { 0xff9299 } else { 0xb63b4d };
        Self {
            bg,
            panel,
            layer,
            text: readable_ink(text, dark, |_| layer),
            dim: readable_ink(code_dim, dark, |_| layer),
            code_text: text,
            code_dim,
            border: mix(bg, text, 19),
            accent,
            on_accent: if contrast(accent, 0) >= contrast(accent, 0xffffff) {
                0
            } else {
                0xffffff
            },
            tint: mix(bg, accent, 20),
            tint_hover,
            tint_pressed,
            tint_hover_ink: readable_ink(accent, dark, |_| tint_hover),
            tint_pressed_ink: readable_ink(accent, dark, |_| tint_pressed),
            plus,
            minus,
            add_bg: mix(bg, plus, 11),
            del_bg: mix(bg, minus, 11),
            find: mix(
                bg,
                if dark { 0xffbf55 } else { 0xffbc25 },
                if dark { 38 } else { 52 },
            ),
            dark,
            syntax: [comment, string, keyword, function, ty, constant, property],
        }
    }
    pub fn warning(&self) -> u32 {
        self.warning_on(self.layer)
    }

    pub(crate) fn warning_on(&self, surface: u32) -> u32 {
        readable_ink(
            if self.dark { 0xffa657 } else { 0xb54b00 },
            self.dark,
            |_| surface,
        )
    }

    // Picker labels are shaped before GPUI applies hover styles. Use ink
    // that works on both backgrounds without reshaping on pointer movement.
    pub(crate) fn for_row(self, selected: bool) -> Self {
        if !selected {
            return self;
        }
        let ink = |color| readable_ink(color, self.dark, |_| self.tint_hover);
        Self {
            text: ink(self.text),
            dim: ink(self.dim),
            plus: ink(self.plus),
            minus: ink(self.minus),
            ..self
        }
    }

    pub(crate) fn row_hover(&self, selected: bool) -> u32 {
        if selected {
            self.tint_hover
        } else {
            self.layer
        }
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
        mix(self.bg, self.layer, 46)
    }

    pub fn copy_hover(&self) -> (u32, u32) {
        let surface = mix(self.tint, self.accent, 12);
        let ink = if contrast(self.text, surface) >= 4.5 {
            self.text
        } else if self.dark {
            0xffffff
        } else {
            0
        };
        (surface, ink)
    }
    pub fn action_bg(&self, pressed: bool) -> u32 {
        mix(
            self.accent,
            self.on_accent ^ 0xffffff,
            if pressed { 16 } else { 8 },
        )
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

    #[test]
    fn floating_surfaces_keep_the_theme_and_readable_labels() {
        for &name in THEMES {
            for system_dark in [false, true] {
                for background in [ColorChoice::Theme, ColorChoice::Teal] {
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
                        for ink in [palette.text, palette.dim] {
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

    #[test]
    fn selected_rows_and_buttons_keep_their_accent_and_contrast() {
        for &name in THEMES {
            for system_dark in [false, true] {
                let choices = ColorChoice::PRESETS
                    .into_iter()
                    .chain([0, 0xffffff, 0xff00ff, 0x777777].map(ColorChoice::Custom));
                for accent in choices {
                    let p = Palette::with_colors(
                        name,
                        system_dark,
                        InterfaceColors {
                            accent,
                            background: ColorChoice::Teal,
                        },
                    );
                    assert_eq!(p.row_hover(false), p.layer);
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
        let choices = ColorChoice::PRESETS
            .into_iter()
            .chain([0, 0xffffff, 0xff00ff, 0x777777].map(ColorChoice::Custom));
        for &name in THEMES {
            for system_dark in [false, true] {
                let theme = Palette::new(name, system_dark);
                let palette_for = |accent, background| {
                    Palette::with_colors(name, system_dark, InterfaceColors { accent, background })
                };
                for accent in choices.clone() {
                    let controls = palette_for(accent, ColorChoice::Theme);
                    assert_eq!((controls.panel, controls.layer), (theme.panel, theme.layer));
                    for background in choices.clone() {
                        let palette = palette_for(accent, background);
                        assert_eq!(
                            (palette.accent, palette.tint),
                            (controls.accent, controls.tint)
                        );
                        if background == ColorChoice::Theme {
                            assert_eq!(palette.panel, theme.bg);
                            assert_eq!(
                                palette.layer,
                                mix(theme.bg, if palette.dark { 0xffffff } else { 0 }, 6)
                            );
                        } else {
                            let tone = palette_for(background, background).accent;
                            assert_eq!(palette.panel, mix(theme.bg, tone, 5));
                            assert_eq!(palette.layer, mix(theme.bg, tone, 10));
                        }
                        assert_eq!(
                            (palette.bg, palette.code_text, palette.code_dim),
                            (theme.bg, theme.code_text, theme.code_dim)
                        );
                        assert_eq!(palette.syntax, theme.syntax);
                        assert!(contrast(palette.on_accent, palette.accent) >= 4.5);
                        assert_eq!(
                            (
                                palette.add_bg,
                                palette.del_bg,
                                palette.note_bg(),
                                palette.find
                            ),
                            (theme.add_bg, theme.del_bg, theme.note_bg(), theme.find)
                        );
                        for surface in [palette.panel, palette.layer] {
                            assert!(contrast(palette.text, surface) >= 4.5);
                            assert!(contrast(palette.dim, surface) >= 4.5);
                            assert!(contrast(palette.accent, surface) >= 3.);
                        }
                    }
                }
            }
        }
    }
}
