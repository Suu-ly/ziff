//! Material 3 disabled colors composite independently over the actual surface.
use crate::{icons::Symbol, theme::Palette};
use gpui::{CursorStyle, Div, Hsla, MouseButton, Stateful, Svg, prelude::*, rgb};

const FILL_OPACITY: f32 = 0.12;
const CONTENT_OPACITY: f32 = 0.38;

pub(super) fn text(p: Palette) -> Hsla {
    Hsla::from(rgb(p.text)).opacity(CONTENT_OPACITY)
}

pub(super) fn icon(symbol: Symbol, p: Palette) -> Svg {
    symbol.icon(p.text).text_color(text(p))
}

pub(super) fn filled(p: Palette) -> impl FnOnce(Stateful<Div>) -> Stateful<Div> {
    move |frame| {
        frame
            .bg(Hsla::from(rgb(p.text)).opacity(FILL_OPACITY))
            .text_color(text(p))
    }
}

// A disabled child shouldn't pass its click through to a clickable card or row.
pub(super) fn block_parent<T: InteractiveElement + Styled>(element: T) -> T {
    element
        .cursor(CursorStyle::Arrow)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{interface::button_frame, theme::THEMES};

    #[test]
    fn disabled_colors_use_the_foreground_at_independent_opacities() {
        for &name in THEMES {
            let palette = Palette::new(name, false);
            for p in [palette, palette.for_dialog()] {
                let ink = Hsla::from(rgb(p.text));
                let mut button = button_frame("disabled").map(filled(p));
                assert_eq!(button.style().background, Some(ink.opacity(0.12).into()));
                assert_eq!(
                    button.text_style().as_ref().unwrap().color,
                    Some(ink.opacity(0.38))
                );
                let mut glyph = icon(Symbol::Copy, p);
                assert_eq!(
                    glyph.text_style().as_ref().unwrap().color,
                    Some(ink.opacity(0.38))
                );
            }
        }
    }
}
