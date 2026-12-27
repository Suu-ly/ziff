use crate::viewer::Viewer;
use gpui::*;

pub const CARD_RADIUS: f32 = 20.;
pub const CARD_BOTTOM: f32 = 12.;
pub const HEADER_HEIGHT: f32 = 40.;
pub fn gap_after(next: usize, row_count: usize) -> f32 {
    if next < row_count { 8. } else { 0. }
}

pub(crate) struct CardFrame {
    pub file: usize,
    pub bounds: Bounds<Pixels>,
    outline: Option<u32>,
}

impl CardFrame {
    pub fn pin_header(&mut self, viewport_top: Pixels, height: Pixels) -> Pixels {
        let bottom = self.bounds.bottom_right();
        let y = viewport_top.min(bottom.y - height);
        self.bounds = Bounds::from_corners(point(self.bounds.left(), y), bottom);
        y
    }

    pub fn paint(&self, backdrop: u32, w: &mut Window) {
        mask_corners(self.bounds, backdrop, w);
        if let Some(color) = self.outline {
            w.paint_quad(
                outline(self.bounds, rgb(color), BorderStyle::default())
                    .border_widths(crate::zoom::border_width(w))
                    .corner_radii(w.rem_size() * (CARD_RADIUS / 16.)),
            );
        }
    }
}

impl Viewer {
    // List rows remain virtualized. Only visit the first and last row of each
    // visible file; an unmeasured end is necessarily beyond the viewport.
    pub(crate) fn visible_cards(&self, viewport: Bounds<Pixels>) -> Vec<CardFrame> {
        let mut cards = Vec::new();
        let mut index = self.scroll.logical_scroll_top().item_ix;
        while let Some(row) = self.rows.get(index) {
            let file = row.file();
            let Some(first) = self.scroll.bounds_for_item(index) else {
                break;
            };
            if first.top() >= viewport.bottom() {
                break;
            }
            let next = self.rows.partition_point(|r| r.file() <= file);
            let bottom = self
                .scroll
                .bounds_for_item(next - 1)
                .map_or(viewport.bottom() + self.state.zoom.px(CARD_RADIUS), |b| {
                    b.bottom() - self.state.zoom.px(gap_after(next, self.rows.len()))
                });
            if bottom > viewport.top() {
                cards.push(CardFrame {
                    file,
                    bounds: Bounds::from_corners(
                        point(viewport.left(), first.top()),
                        point(viewport.right(), bottom),
                    ),
                    outline: self.colors.file_outline(self.review.files[file].status),
                });
            }
            index = next;
        }
        cards
    }
}

// GPUI content masks are rectangular. Cover just the four outer corners with
// the surrounding surface, including where scrolling code passes behind a cap.
pub(crate) fn mask_corners(bounds: Bounds<Pixels>, backdrop: u32, w: &mut Window) {
    let radius = (w.rem_size() * (CARD_RADIUS / 16.))
        .min(bounds.size.height / 2.)
        .min(bounds.size.width / 2.);
    if radius <= px(0.) {
        return;
    }
    let tangent = radius * (1. - 0.552_284_8);
    let mut path = PathBuilder::fill();
    for (corner, dx, dy) in [
        (bounds.origin, 1., 1.),
        (bounds.top_right(), -1., 1.),
        (bounds.bottom_right(), -1., -1.),
        (bounds.bottom_left(), 1., -1.),
    ] {
        let toward_x = |x| point(corner.x + x * dx, corner.y);
        let toward_y = |y| point(corner.x, corner.y + y * dy);
        path.move_to(corner);
        path.line_to(toward_y(radius));
        path.cubic_bezier_to(toward_x(radius), toward_y(tangent), toward_x(tangent));
        path.close();
    }
    if let Ok(path) = path.build() {
        w.paint_path(path, rgb(backdrop));
    }
}
