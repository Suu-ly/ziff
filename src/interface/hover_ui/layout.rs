use gpui::{Bounds, Pixels, Point, Size, point, px, size};

pub(super) struct ToastViewport {
    pub size: Size<Pixels>,
    pub inset: Pixels,
    pub width: Pixels,
    pub gap: Pixels,
    pub base: Pixels,
}

pub(super) struct MeasuredToast {
    pub height: Pixels,
    pub progress: f32,
    pub clipped: bool,
}

pub(super) struct Placement {
    pub origin: Point<Pixels>,
    pub clip: Option<Bounds<Pixels>>,
}

pub(super) struct Stack {
    pub bounds: Bounds<Pixels>,
    pub limit: Pixels,
    pub offset: Pixels,
    pub placements: Vec<Placement>,
}

impl ToastViewport {
    pub fn above_feedback(&self, index: usize) -> bool {
        index > 0 || self.base < self.size.height - self.inset
    }

    // The newest card is first. Its animated height moves every older card above it.
    pub fn place(&self, cards: &[MeasuredToast], requested: Pixels) -> Stack {
        let available = (self.base - self.inset).max(px(1.));
        let height = cards.iter().fold(px(0.), |h, card| {
            h + (card.height + self.gap) * card.progress
        });
        let limit = (height - self.gap - available).max(px(0.));
        let offset = requested.clamp(px(0.), limit);
        let mut bottom = self.base + offset;
        let mut placements = Vec::with_capacity(cards.len());
        for (index, card) in cards.iter().enumerate() {
            let extra = if card.clipped {
                px(0.)
            } else {
                self.size.height - self.base
            };
            let y = bottom - card.height * card.progress + extra * (1. - card.progress);
            let sliding = (self.above_feedback(index) || card.clipped) && card.progress < 1.;
            let clip = (sliding || limit > px(0.)).then(|| {
                let start = if limit > px(0.) { self.inset } else { px(0.) };
                let end = if sliding {
                    bottom.min(self.base)
                } else {
                    self.base
                };
                Bounds::new(
                    point(px(0.), start),
                    size(self.size.width, (end - start).max(px(0.))),
                )
            });
            placements.push(Placement {
                origin: point(self.inset, y),
                clip,
            });
            bottom -= (card.height + self.gap) * card.progress;
        }
        Stack {
            bounds: Bounds::new(point(self.inset, self.inset), size(self.width, available)),
            limit,
            offset,
            placements,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animated_cards_slide_to_the_window_edge_or_stop_above_feedback() {
        for scale in [0.75, 1., 1.25, 2.] {
            let unit = |n: f32| px(n * scale);
            let mut view = ToastViewport {
                size: size(unit(800.), unit(500.)),
                width: unit(352.),
                inset: unit(16.),
                gap: unit(8.),
                base: unit(484.),
            };
            let mut cards = [
                MeasuredToast {
                    height: unit(48.),
                    progress: 0.5,
                    clipped: false,
                },
                MeasuredToast {
                    height: unit(60.),
                    progress: 0.5,
                    clipped: true,
                },
            ];
            let stack = view.place(&cards, unit(200.));
            assert_eq!(stack.offset, px(0.));
            assert_eq!(stack.placements[0].origin, point(unit(16.), unit(468.)));
            assert!(stack.placements[0].clip.is_none());
            assert_eq!(stack.placements[1].origin.y, unit(426.));
            assert_eq!(stack.placements[1].clip.unwrap().bottom(), unit(456.));
            view.base = unit(410.);
            cards[0].clipped = true;
            let stack = view.place(&cards, px(0.));
            assert_eq!(stack.placements[0].origin.y, unit(386.));
            assert_eq!(stack.placements[0].clip.unwrap().bottom(), view.base);
        }
    }

    #[test]
    fn scrolling_reaches_the_oldest_card_and_resets_after_resize() {
        let mut view = ToastViewport {
            size: size(px(320.), px(200.)),
            width: px(288.),
            inset: px(16.),
            gap: px(8.),
            base: px(184.),
        };
        let cards = [
            MeasuredToast {
                height: px(60.),
                progress: 1.,
                clipped: false,
            },
            MeasuredToast {
                height: px(200.),
                progress: 1.,
                clipped: true,
            },
        ];
        let stack = view.place(&cards, px(500.));
        assert_eq!(stack.limit, px(100.));
        assert_eq!(stack.offset, stack.limit);
        assert_eq!(stack.placements[1].origin.y, view.inset);
        assert_eq!(stack.placements[0].clip.unwrap().bottom(), view.base);
        assert_eq!(stack.bounds.size, size(px(288.), px(168.)));
        view.size.height = px(400.);
        view.base = px(384.);
        let stack = view.place(&cards, stack.offset);
        assert_eq!(stack.offset, px(0.));
        assert!(stack.placements.iter().all(|p| p.clip.is_none()));
    }
}
