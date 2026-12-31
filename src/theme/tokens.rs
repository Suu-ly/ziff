//! Shared interface colors. Keep the public Palette fields available to integrations.
//! Resolve aliases on the supplied palette so dialog, menu and row contrast is retained.
use super::{HOVER_PERCENT, Palette, mix, mix_per_mille, recover_saturation};
use gpui::{Hsla, black, rgb};

#[derive(Clone, Copy)]
pub(crate) enum Surface {
    Layer,
    SidePanel,
    Menu,
    Dialog,
    Header,
    HiddenLines,
}

impl Surface {
    pub(crate) const INPUT: Self = Self::Layer;
    pub(crate) const ACTIVE_TAB: Self = Self::Layer;
    pub(crate) const HUNK_LABEL: Self = Self::Header;
    pub(crate) const SHORTCUT_BADGE: Self = Self::Header;
    pub(crate) const ATTRIBUTION_BADGE: Self = Self::Header;
    pub(crate) const INLINE_CODE: Self = Self::Header;
    pub(crate) const FLOATING_FIND: Self = Self::Dialog;

    pub(super) fn color(self, source: u32, dark: bool) -> u32 {
        // Tenths of a percent of white in dark themes and black in light themes.
        let (white, black) = match self {
            Self::Layer => (60, 60),
            Self::SidePanel | Self::Menu => (36, 36),
            Self::Dialog => (48, 32),
            Self::Header => (48, 60),
            Self::HiddenLines => (32, 32),
        };
        let blend = if dark {
            mix_per_mille(source, 0xffffff, white)
        } else {
            mix_per_mille(source, 0, black)
        };
        recover_saturation(source, blend)
    }
}

pub(crate) struct DiffColors {
    pub ink: u32,
    pub background: u32,
}

pub(crate) const DISABLED_CONTENT_OPACITY: f32 = 0.38;

pub(crate) fn dialog_backdrop() -> Hsla {
    black().opacity(0.32)
}

pub(crate) fn separator_color(color: u32) -> Hsla {
    Hsla::from(rgb(color)).opacity(0.75)
}

impl Palette {
    pub(crate) fn surface(&self, role: Surface) -> u32 {
        match role {
            Surface::Layer => self.layer,
            Surface::Header => self.header,
            Surface::SidePanel => role.color(self.panel, self.dark),
            Surface::Menu | Surface::Dialog | Surface::HiddenLines => {
                role.color(self.bg, self.dark)
            }
        }
    }

    // Text and icons
    pub(crate) fn control_text(&self, selected: bool) -> u32 {
        if selected { self.accent } else { self.text }
    }

    pub(crate) fn disabled_text(&self) -> Hsla {
        Hsla::from(rgb(self.text)).opacity(DISABLED_CONTENT_OPACITY)
    }

    // Borders
    pub(crate) fn comparison_divider(&self) -> u32 {
        self.surface(Surface::Header)
    }

    pub(crate) fn sidebar_resize_indicator(&self) -> u32 {
        self.sidebar_border
    }

    pub(crate) fn focus_ring(&self) -> u32 {
        self.accent
    }

    // A focus outline on a filled accent button or swatch needs distinct ink.
    pub(crate) fn strong_outline(&self) -> u32 {
        self.text
    }

    pub(crate) fn swatch_border(&self) -> Hsla {
        Hsla::from(rgb(self.strong_outline())).opacity(0.14)
    }

    pub(crate) fn input_border(&self, focused: bool) -> u32 {
        if focused {
            self.focus_ring()
        } else {
            self.surface(Surface::INPUT)
        }
    }

    // Interaction overlays stay translucent so they composite over the actual parent.
    pub(crate) fn disabled_fill(&self) -> Hsla {
        Hsla::from(rgb(self.text)).opacity(0.12)
    }

    pub(crate) fn hover_overlay(&self) -> Hsla {
        Hsla::from(rgb(self.text)).opacity(HOVER_PERCENT as f32 / 100.)
    }

    pub(crate) fn pressed_overlay(&self) -> Hsla {
        Hsla::from(rgb(self.accent)).opacity(0.24)
    }

    pub(crate) fn scrollbar_thumb(&self, dragging: bool) -> Hsla {
        Hsla::from(rgb(self.text)).opacity(if dragging { 0.35 } else { 0.25 })
    }

    pub(crate) fn switch_colors(&self, progress: f32) -> (u32, u32) {
        let percent = (progress.clamp(0., 1.) * 100.).round() as u32;
        (
            mix(self.sidebar_border, self.accent_fill, percent),
            mix(self.bg, self.on_accent, percent),
        )
    }

    pub(crate) fn picker_backdrop(&self, anchored: bool) -> Hsla {
        if anchored {
            black().opacity(if self.dark { 0.25 } else { 0.12 })
        } else {
            dialog_backdrop()
        }
    }

    pub(crate) fn text_selection(&self) -> u32 {
        self.tint
    }

    pub(crate) fn inactive_slider_track(&self) -> u32 {
        mix(self.panel, self.text, if self.dark { 18 } else { 10 })
    }

    // Diff and feedback
    pub(crate) fn addition(&self) -> DiffColors {
        DiffColors {
            ink: self.plus,
            background: self.add_bg,
        }
    }

    pub(crate) fn deletion(&self) -> DiffColors {
        DiffColors {
            ink: self.minus,
            background: self.del_bg,
        }
    }

    pub(crate) fn success(&self) -> u32 {
        self.addition().ink
    }

    pub(crate) fn error(&self) -> u32 {
        self.deletion().ink
    }

    pub(crate) fn symbol_highlight(&self) -> u32 {
        mix(self.bg, self.accent, if self.dark { 30 } else { 19 })
    }

    pub(crate) fn inactive_match(&self) -> u32 {
        mix(self.bg, self.find, 50)
    }
}
