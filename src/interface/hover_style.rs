//! Shared GPUI hover callbacks. Callers own the hit target, group and enabled state.
use crate::theme::{FilledSurface, Palette};
use gpui::{Div, StyleRefinement, prelude::*, rgb};

fn background(color: u32) -> impl FnOnce(StyleRefinement) -> StyleRefinement {
    move |style| style.bg(rgb(color))
}

pub(super) fn control(
    selected: bool,
    p: Palette,
) -> impl FnOnce(StyleRefinement) -> StyleRefinement {
    move |style| {
        if selected {
            style
                .bg(rgb(p.tint_hover))
                .text_color(rgb(p.tint_hover_ink))
        } else {
            // Composite over the actual parent, which may itself be hovered.
            style.bg(p.hover_overlay())
        }
    }
}

pub(super) fn sidebar_indicator(p: Palette) -> impl FnOnce(StyleRefinement) -> StyleRefinement {
    background(p.sidebar_resize_indicator())
}

pub(super) fn filled(
    surface: FilledSurface,
    p: Palette,
) -> impl FnOnce(StyleRefinement) -> StyleRefinement {
    background(p.filled_hover(surface))
}

pub(super) fn row(selected: bool, p: Palette) -> impl FnOnce(StyleRefinement) -> StyleRefinement {
    background(p.row_hover(selected))
}

pub(super) fn tab(active: bool, p: Palette) -> impl FnOnce(StyleRefinement) -> StyleRefinement {
    background(p.tab_hover(active))
}

pub(super) fn primary(p: Palette) -> impl FnOnce(StyleRefinement) -> StyleRefinement {
    let (fill, ink) = p.action_colors(false);
    move |style| style.bg(rgb(fill)).text_color(rgb(ink))
}

// A grouped control can paint the tint on the parent and its ink on separate children.
pub(super) fn tint_background(p: Palette) -> impl FnOnce(StyleRefinement) -> StyleRefinement {
    background(p.tint_hover)
}

pub(super) fn tint_ink(p: Palette) -> impl FnOnce(StyleRefinement) -> StyleRefinement {
    move |style| style.text_color(rgb(p.tint_hover_ink))
}

pub(super) fn row_badge(
    group: &'static str,
    selected: bool,
    p: Palette,
) -> impl FnOnce(Div) -> Div {
    let (hover, ink) = p.row_badge_colors(selected);
    move |badge| {
        badge
            .bg(rgb(p.shortcut_background(selected)))
            .text_color(rgb(ink))
            .when_some(hover, |badge, color| {
                badge.group_hover(group, background(color))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::THEMES;
    use gpui::Hsla;

    fn check(
        callback: impl FnOnce(StyleRefinement) -> StyleRefinement,
        expected: (Option<Hsla>, Option<u32>),
    ) {
        let style = callback(StyleRefinement::default());
        let (fill, ink) = expected;
        assert_eq!(style.background, fill.map(Into::into));
        assert_eq!(
            style.text.and_then(|text| text.color),
            ink.map(|c| rgb(c).into())
        );
    }

    #[test]
    fn callbacks_preserve_transparency_and_foreground_overrides() {
        let solid = |color| Some(Hsla::from(rgb(color)));
        for &name in THEMES {
            for system_dark in [false, true] {
                let p = Palette::new(name, system_dark);
                let dialog = p.for_dialog();
                let tabs = p.for_tabs();
                for surface in [p, dialog, tabs] {
                    let overlay = Hsla::from(rgb(surface.text)).opacity(0.08);
                    check(control(false, surface), (Some(overlay), None));
                    let tint = solid(surface.tint_hover);
                    let ink = Some(surface.tint_hover_ink);
                    check(control(true, surface), (tint, ink));
                    check(tint_background(surface), (tint, None));
                    check(tint_ink(surface), (None, ink));
                }
                for selected in [false, true] {
                    let palette = dialog.for_row(selected);
                    let mut badge = gpui::div().map(row_badge("shortcut-row", selected, palette));
                    assert_eq!(
                        badge.style().background,
                        Some(rgb(palette.shortcut_background(selected)).into())
                    );
                    check(
                        row(selected, palette),
                        (solid(palette.row_hover(selected)), None),
                    );
                    check(tab(selected, tabs), (solid(tabs.tab_hover(selected)), None));
                }
                for (surface, palette) in
                    [(FilledSurface::Panel, p), (FilledSurface::Dialog, dialog)]
                {
                    check(
                        filled(surface, palette),
                        (solid(palette.filled_hover(surface)), None),
                    );
                }
                let (bg, fg) = p.action_colors(false);
                check(primary(p), (solid(bg), Some(fg)));
            }
        }
    }
}
