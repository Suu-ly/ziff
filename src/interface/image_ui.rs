use super::*;
use crate::image_preview::{Blob, DisplayFrame, FrameRequest, HEIGHT, Location, Pair};
use std::sync::{Arc, LazyLock};

impl Viewer {
    pub(super) fn svg_toggle(&self, file: usize, cx: &Context<Self>) -> AnyElement {
        let to_preview = !self.previews.showing(file);
        let (name, action, glyph) = if to_preview {
            ("Preview", "Show SVG preview", Symbol::Svg)
        } else {
            ("Text", "Show text diff", Symbol::AlignLeft)
        };
        let id = ("svg-toggle", file);
        let p = self.colors;
        if to_preview && self.inline_draft.is_some_and(|(fi, _, _)| fi == file) {
            return button_frame(id)
                .size(dp(ICON_BUTTON_SIZE))
                .map(disabled_style::block_parent)
                .child(disabled_style::icon(glyph, p))
                .tooltip(|w, cx| {
                    gpui_component::tooltip::Tooltip::new(
                        "Finish editing the note to preview this SVG",
                    )
                    .build(w, cx)
                })
                .into_any_element();
        }
        let button = icon_control(id, action, glyph, false, p);
        let button = self
            .header_control(Location::Diff(file), button, cx, move |v, cx| {
                v.set_svg_mode(file, to_preview, cx);
            })
            .debug_selector(move || format!("svg-{name}-{file}"));
        list_button(button, !self.files.enabled)
    }

    pub(super) fn file_svg_toggle(
        &self,
        tab: crate::snapshot::TabId,
        text: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let (action, icon) = if text {
            ("Show SVG preview", Symbol::Svg)
        } else {
            ("Show SVG text", Symbol::AlignLeft)
        };
        let button = icon_control("file-svg-toggle", action, icon, false, self.colors);
        self.header_control(Location::Tab(tab), button, cx, move |v, cx| {
            v.set_file_svg_text(!text, cx);
        })
    }

    pub(super) fn playback_button<H: ParentElement>(
        &self,
        header: H,
        location: Location,
        pair: Pair,
        cx: &Context<Self>,
    ) -> H {
        let Some(paused) = self.previews.playback(location, pair) else {
            return header;
        };
        let (action, icon) = if paused {
            ("Play animation", Symbol::Play)
        } else {
            ("Pause animation", Symbol::Pause)
        };
        let id = match location {
            Location::Diff(file) => ("diff-playback", file),
            Location::Tab(tab) => ("file-playback", tab.0),
        };
        let button = icon_control(id, action, icon, false, self.colors);
        header.child(
            self.header_control(location, button, cx, move |v, cx| {
                if v.previews.playback(location, pair) == Some(paused) {
                    v.previews.toggle(location, cx.background_executor().now());
                }
            })
            .map(|button| match location {
                Location::Diff(_) => list_button(button, !self.files.enabled),
                Location::Tab(_) => button.tab_stop(self.files.enabled).into_any_element(),
            }),
        )
    }

    pub(super) fn image_canvas(
        &self,
        location: Location,
        pair: Pair,
        blob: Blob,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.colors;
        let container = div().flex().min_h_0().min_w_0().overflow_hidden();
        if self.previews.failed(blob) {
            return container
                .items_center()
                .justify_center()
                .child(error_message("Preview unavailable", p));
        }
        let view = cx.entity();
        container.child(
            canvas(
                move |bounds, w, cx| {
                    if !w.content_mask().bounds.intersects(&bounds)
                        || bounds.size.width <= px(0.)
                        || bounds.size.height <= px(0.)
                    {
                        return None;
                    }
                    let viewer = view.read(cx);
                    if matches!(location, Location::Tab(_)) != viewer.files.enabled {
                        return viewer.previews.still_frame(location, blob);
                    }
                    let request = FrameRequest {
                        location,
                        pair,
                        blob,
                        scale: w.scale_factor(),
                        active: w.is_window_active(),
                        viewport_height: w.viewport_size().height.into(),
                    };
                    view.update(cx, |v, cx| {
                        v.previews.frame(v.review.object_root(), request, cx)
                    })
                },
                move |bounds, frame, w, _| {
                    if let Some(frame) = frame {
                        paint_preview(bounds, frame, p.dark, w);
                    }
                },
            )
            .size_full(),
        )
    }

    pub(super) fn image_comparison(&self, file: usize, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let pair = self.previews.pair(file).expect("preview row has Git blobs");
        let sides = [("Target", pair.target), ("Source", pair.source)];
        div()
            .flex()
            .w_full()
            .min_w_0()
            .bg(rgb(p.bg))
            .children(sides.into_iter().filter_map(|(name, blob)| {
                let blob = blob?;
                let kind = if blob.svg() { "svg" } else { "image" };
                // Let the taller fitted box size the row, then stretch both
                // canvases equally. Taffy recomputes the fit as the pane resizes.
                let sizing = if let Some(preferred) = self.previews.preferred_size(blob) {
                    let limit = preferred.fit(preferred.width, HEIGHT);
                    let mut sizing = div()
                        .w_full()
                        .max_w(px(limit.width))
                        .max_h(px(limit.height));
                    sizing.style().aspect_ratio = Some(preferred.width / preferred.height);
                    sizing
                } else {
                    div().h(px(if self.previews.failed(blob) {
                        f32::from(self.state.zoom.px(40.))
                    } else {
                        HEIGHT
                    }))
                };
                let image = div()
                    .relative()
                    .w_full()
                    .max_h(px(HEIGHT))
                    .flex_grow()
                    .child(sizing)
                    .child(
                        self.image_canvas(Location::Diff(file), pair, blob, cx)
                            .absolute()
                            .inset_0(),
                    )
                    .debug_selector(move || format!("{kind}-{name}-{file}"));
                Some(
                    column()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .p_2()
                        .gap_1()
                        .when(name == "Source" && pair.target.is_some(), |s| {
                            s.border_l_1().border_color(rgb(p.comparison_divider()))
                        })
                        .child(label(name, p.dim).text_center())
                        .child(image),
                )
            }))
    }
}

fn paint_preview(bounds: Bounds<Pixels>, frame: DisplayFrame, dark: bool, w: &mut Window) {
    let fitted = frame
        .preferred
        .fit(bounds.size.width.into(), bounds.size.height.into());
    let target = Bounds::centered_at(bounds.center(), size(px(fitted.width), px(fitted.height)));
    paint_checkerboard(target, dark, w);
    let _ = w.paint_image(target, Default::default(), frame.image, frame.index, false);
}

// GPUI 0.2 does not yet have a checkerboard fill. Tile one small translucent
// texture over the theme background, clipped to the fitted image rectangle.
fn paint_checkerboard(bounds: Bounds<Pixels>, dark: bool, w: &mut Window) {
    const TILE: u32 = 192;
    static TILES: LazyLock<[Arc<RenderImage>; 2]> = LazyLock::new(|| {
        [0, 255].map(|value| {
            let pixels = image::RgbaImage::from_fn(TILE, TILE, |x, y| {
                let alpha = if (x / 12 + y / 12) % 2 == 0 { 0 } else { 16 };
                image::Rgba([value, value, value, alpha])
            });
            Arc::new(RenderImage::new([image::Frame::new(pixels)]))
        })
    });
    let tile = &TILES[usize::from(dark)];
    let length = px(TILE as f32);
    w.with_content_mask(Some(ContentMask { bounds }), |w| {
        let mut y = bounds.top();
        while y < bounds.bottom() {
            let mut x = bounds.left();
            while x < bounds.right() {
                let rect = Bounds::new(point(x, y), size(length, length));
                let _ = w.paint_image(rect, Default::default(), tile.clone(), 0, false);
                x += length;
            }
            y += length;
        }
    });
}
