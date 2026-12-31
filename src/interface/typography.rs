//! Typography is defined at 100% zoom. GPUI resolves rems during layout;
//! callers that shape their own glyphs resolve the same metrics to pixels.
use crate::zoom::{Zoom, dp};
use gpui::{FontWeight, Pixels, Styled};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Typography {
    TitleLarge,
    TitleMedium,
    TitleSmall,
    LabelLarge,
    LabelMedium,
    LabelSmall,
    FontPreview,
    BodyMedium,
    BodySmall,
    BodyCompact,
    BodyTiny,
    Code,
    LineNumber,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct Metrics<T> {
    pub size: T,
    pub line_height: T,
    pub weight: FontWeight,
}

impl Typography {
    pub fn style(self) -> Metrics<f32> {
        let (size, line_height, weight) = match self {
            Self::TitleLarge => (22., 28., FontWeight::MEDIUM),
            Self::TitleMedium => (18., 24., FontWeight::MEDIUM),
            Self::TitleSmall => (16., 20., FontWeight::MEDIUM),
            Self::LabelLarge => (14., 20., FontWeight::MEDIUM),
            Self::LabelMedium => (12., 16., FontWeight::MEDIUM),
            Self::LabelSmall => (11., 16., FontWeight::MEDIUM),
            Self::FontPreview => (15., 22., FontWeight::NORMAL),
            Self::BodyMedium => (14., 20., FontWeight::NORMAL),
            Self::BodySmall | Self::Code => (12., 18., FontWeight::NORMAL),
            Self::BodyCompact => (12., 16., FontWeight::NORMAL),
            Self::BodyTiny => (11., 16., FontWeight::NORMAL),
            Self::LineNumber => (10., 18., FontWeight::NORMAL),
        };
        Metrics {
            size,
            line_height,
            weight,
        }
    }

    pub fn resolve(self, zoom: Zoom) -> Metrics<Pixels> {
        self.style().map(|value| zoom.px(value))
    }

    pub fn at_rem(self, rem: Pixels) -> Metrics<Pixels> {
        self.style().map(|value| dp(value).to_pixels(rem))
    }
}

impl<T> Metrics<T> {
    fn map<U>(self, convert: impl Fn(T) -> U) -> Metrics<U> {
        Metrics {
            size: convert(self.size),
            line_height: convert(self.line_height),
            weight: self.weight,
        }
    }
}

pub(super) trait TypographyExt: Styled {
    fn typography(self, role: Typography) -> Self {
        let style = role.style().map(dp);
        self.text_size(style.size)
            .line_height(style.line_height)
            .font_weight(style.weight)
    }

    // An animated popup changes the surrounding rem size. Its editable text
    // stays at the final size to keep the caret and shaped glyphs in sync.
    fn typography_px(self, style: Metrics<Pixels>) -> Self {
        self.text_size(style.size)
            .line_height(style.line_height)
            .font_weight(style.weight)
    }
}

impl<T: Styled> TypographyExt for T {}

#[cfg(test)]
mod tests {
    use super::{Typography::*, TypographyExt, Zoom, dp};
    use gpui::{
        AvailableSpace, FontWeight, ParentElement, Styled, StyledText, div, point, px, size,
    };

    #[gpui::test]
    fn role_metrics_match_layout_and_custom_drawing_at_every_zoom(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        let space = size(AvailableSpace::MaxContent, AvailableSpace::MaxContent);
        let mut zoom = Zoom::default().stepped(-1).stepped(-1);
        loop {
            let rem = zoom.px(16.);
            cx.update(|w, _| w.set_rem_size(rem));
            for (role, font, height, weight) in [
                (TitleLarge, 22., 28., 500.),
                (TitleMedium, 18., 24., 500.),
                (TitleSmall, 16., 20., 500.),
                (LabelLarge, 14., 20., 500.),
                (LabelMedium, 12., 16., 500.),
                (LabelSmall, 11., 16., 500.),
                (FontPreview, 15., 22., 400.),
                (BodyMedium, 14., 20., 400.),
                (BodySmall, 12., 18., 400.),
                (BodyCompact, 12., 16., 400.),
                (BodyTiny, 11., 16., 400.),
                (Code, 12., 18., 400.),
                (LineNumber, 10., 18., 400.),
            ] {
                let metrics = role.resolve(zoom);
                assert_eq!(metrics, role.at_rem(rem));
                assert_eq!(metrics.size, zoom.px(font));
                assert_eq!(metrics.line_height, zoom.px(height));
                assert_eq!(metrics.weight, FontWeight(weight));
                let mut element = div().typography(role);
                let style = element.text_style().as_ref().unwrap();
                assert_eq!(style.font_size, Some(dp(font).into()));
                assert_eq!(style.font_weight, Some(metrics.weight));
                let text = StyledText::new("Ag");
                let layout = text.layout().clone();
                cx.draw(point(px(0.), px(0.)), space, |_, _| element.child(text));
                assert!(
                    (layout.line_height() - metrics.line_height).abs() < px(0.001),
                    "{role:?} at {zoom:?}"
                );
            }
            let next = zoom.stepped(1);
            if next == zoom {
                break;
            }
            zoom = next;
        }
    }
}
