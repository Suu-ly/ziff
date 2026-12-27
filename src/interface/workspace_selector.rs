use super::*;
use std::{cell::Cell, rc::Rc};

const OPTIONS: [(&str, Symbol); 2] = [("Diff", Symbol::Diff), ("File", Symbol::File)];
const ICON_SIZE: u8 = 12;

// Only the moving frame needs a second pass. Measure the real controls so the
// two inks share the same glyph origins at every zoom and interface font.
#[derive(Default)]
struct SlidingIndicator {
    progress: f32,
    buttons: Cell<[Bounds<Pixels>; 2]>,
    contents: [Cell<SegmentLayout>; 2],
    target: Cell<Option<HitboxId>>,
}

#[derive(Clone, Copy, Default)]
struct SegmentLayout {
    icon: Bounds<Pixels>,
    label: Bounds<Pixels>,
    line_height: Pixels,
}

fn segment_content(index: usize, ink: u32, moving: Option<&Rc<SlidingIndicator>>) -> Div {
    let (name, icon) = OPTIONS[index];
    let label = StyledText::new(name);
    let content = row().gap_1().child(
        icon.icon_at(ink, ICON_SIZE)
            .debug_selector(move || format!("{name} mode icon")),
    );
    let Some(indicator) = moving else {
        return content.child(label);
    };
    let indicator = indicator.clone();
    let layout = label.layout().clone();
    content
        .child(label)
        .on_children_prepainted(move |children, _, _| {
            // Window::line_height rounds to whole pixels. The text element keeps
            // fractional leading, which must match for both inks to share a baseline.
            indicator.contents[index].set(SegmentLayout {
                icon: children[0],
                label: layout.bounds(),
                line_height: layout.line_height(),
            });
        })
}

impl Viewer {
    pub(super) fn workspace_selector(&self, frame: WorkspaceFrame, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let target = usize::from(frame.active == WorkspaceMode::File);
        let moving = frame.progress.map(|progress| {
            Rc::new(SlidingIndicator {
                progress,
                ..Default::default()
            })
        });
        let mut group = button_typography(row(), cx)
            .debug_selector(|| "Workspace view switcher".into())
            .gap_1()
            .bg(rgb(p.panel))
            .h(dp(TAB_HEIGHT))
            .p(self.state.zoom.px(VIEW_SELECTOR_INSET) - p.border_width)
            .border(p.border_width)
            .border_color(rgb(p.sidebar_border))
            .flex_shrink_0()
            .rounded_full();

        for (index, (name, _)) in OPTIONS.into_iter().enumerate() {
            let id = ("review-mode", index);
            let selected = index == target && moving.is_none();
            // The moving pill owns the target's fill, including its hover state.
            let segment = if index == target && moving.is_some() {
                button_shape(id, p)
                    .text_color(rgb(p.text))
                    .focus(move |s| s.border_color(rgb(p.focus_ring())))
            } else {
                control(id, selected, p)
            };
            let ink = if selected { p.accent } else { p.dim };
            group = group.child(
                segment
                    .debug_selector(move || format!("{name} view"))
                    .h(dp(TAB_HEIGHT - 2. * VIEW_SELECTOR_INSET))
                    .px_3()
                    .child(segment_content(index, ink, moving.as_ref()))
                    .on_click(cx.listener(move |v, _, w, cx| {
                        cx.stop_propagation();
                        v.switch_view(index == 1, w, cx);
                    })),
            );
        }

        group.when_some(moving, |group, indicator| {
            indicator.attach(group, target, p)
        })
    }
}

impl SlidingIndicator {
    fn attach(self: Rc<Self>, group: Div, target: usize, p: Palette) -> Div {
        let measured = self.clone();
        group
            .on_children_prepainted(move |buttons, w, _| {
                measured.buttons.set([buttons[0], buttons[1]]);
                measured.target.set(Some(
                    w.insert_hitbox(buttons[target], HitboxBehavior::Normal).id,
                ));
            })
            .child(
                canvas(|_, _, _| (), move |_, _, w, cx| self.paint(p, w, cx))
                    .absolute()
                    .inset_0(),
            )
    }
}

fn indicator_bounds([diff, file]: [Bounds<Pixels>; 2], progress: f32) -> Bounds<Pixels> {
    let left = diff.left() + (file.left() - diff.left()) * progress;
    let right = diff.right() + (file.right() - diff.right()) * progress;
    Bounds::from_corners(point(left, diff.top()), point(right, diff.bottom()))
}

// GPUI clips to rectangles. Sample the semicircular ends at device pixel
// centers and merge adjacent rows with identical coverage.
fn pill_masks(pill: Bounds<Pixels>, scale: f32) -> Vec<Bounds<Pixels>> {
    let radius = f32::from(pill.size.height) * scale / 2.;
    let mut masks: Vec<Bounds<Pixels>> = Vec::new();
    for y in 0..(radius * 2.).round() as i32 {
        let dy = y as f32 + 0.5 - radius;
        let inset = (radius - (radius * radius - dy * dy).max(0.).sqrt()) / scale;
        let left = ((pill.left() + px(inset)) * scale).round() / scale;
        let right = ((pill.right() - px(inset)) * scale).round() / scale;
        let top = pill.top() + px(y as f32 / scale);
        let bottom = pill.top() + px((y + 1) as f32 / scale);
        if let Some(last) = masks.last_mut()
            && last.left() == left
            && last.right() == right
        {
            last.size.height = bottom - last.top();
        } else {
            masks.push(Bounds::from_corners(point(left, top), point(right, bottom)));
        }
    }
    masks
}

impl SlidingIndicator {
    fn paint(&self, p: Palette, w: &mut Window, cx: &mut App) {
        let bounds = indicator_bounds(self.buttons.get(), self.progress);
        let (fill_color, ink) = if self.target.get().is_some_and(|hit| hit.is_hovered(w)) {
            (p.tint_hover, p.tint_hover_ink)
        } else {
            (p.tint, p.accent)
        };
        w.paint_quad(fill(bounds, rgb(fill_color)).corner_radii(bounds.size.height / 2.));

        let masks = pill_masks(bounds, w.scale_factor());
        let style = w.text_style();
        let font_size = style.font_size.to_pixels(w.rem_size());
        for ((name, symbol), content) in OPTIONS.into_iter().zip(&self.contents) {
            let SegmentLayout {
                icon,
                label,
                line_height,
            } = content.get();
            // Allow for glyph overhang beyond the text's advance width.
            let text_bounds = label.dilate(px(1.));
            if icon.intersects(&bounds) {
                let path = symbol.path_at(ICON_SIZE);
                reveal(icon, &masks, w, |w| {
                    let _ = w.paint_svg(
                        icon,
                        path.clone(),
                        Default::default(),
                        rgb(p.accent).into(),
                        cx,
                    );
                });
            }
            if text_bounds.intersects(&bounds) {
                let mut run = style.to_run(name.len());
                run.color = rgb(ink).into();
                let line = w
                    .text_system()
                    .shape_line(name.into(), font_size, &[run], None);
                reveal(text_bounds, &masks, w, |w| {
                    let _ = line.paint(label.origin, line_height, w, cx);
                });
            }
        }
    }
}

fn reveal(
    content: Bounds<Pixels>,
    masks: &[Bounds<Pixels>],
    w: &mut Window,
    mut paint: impl FnMut(&mut Window),
) {
    // Only split a glyph run into strips while a curved edge crosses it.
    let rows = masks
        .iter()
        .filter(|m| m.bottom() > content.top() && m.top() < content.bottom());
    if rows
        .clone()
        .all(|m| m.left() <= content.left() && content.right() <= m.right())
    {
        paint(w);
        return;
    }
    for &bounds in rows.filter(|m| m.intersects(&content)) {
        w.with_content_mask(Some(ContentMask { bounds }), &mut paint);
    }
}

#[cfg(test)]
mod tests {
    use super::{OPTIONS, SlidingIndicator, indicator_bounds, pill_masks, segment_content};
    use gpui::{AvailableSpace, Bounds, Styled, point, px, relative, size};
    use std::{cell::Cell, rc::Rc};

    #[gpui::test]
    fn reveal_preserves_label_origin_and_fractional_line_height(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        let space = size(AvailableSpace::MaxContent, AvailableSpace::MaxContent);
        let indicator = Rc::new(SlidingIndicator::default());
        for font_size in [9., 12., 13.2, 15., 24.] {
            for index in 0..OPTIONS.len() {
                let label = Rc::new(Cell::new(Bounds::default()));
                let resting = label.clone();
                let content = |moving| {
                    segment_content(index, 0, moving)
                        .text_size(px(font_size))
                        .line_height(relative(1.35))
                };
                cx.draw(point(px(8.), px(3.)), space, |_, _| {
                    content(None).on_children_prepainted(move |children, _, _| {
                        resting.set(children[1]);
                    })
                });
                cx.draw(point(px(8.), px(3.)), space, |_, _| {
                    content(Some(&indicator))
                });
                let moving = indicator.contents[index].get();
                assert_eq!(moving.label, label.get());
                assert_eq!(moving.line_height, px(font_size * 1.35));
            }
        }
    }

    #[test]
    fn indicator_tracks_both_edges_of_unequal_buttons() {
        let diff = Bounds::new(point(px(3.), px(3.)), size(px(62.), px(24.)));
        let file = Bounds::new(point(px(69.), px(3.)), size(px(58.), px(24.)));
        let buttons = [diff, file];
        assert_eq!(indicator_bounds(buttons, 0.), diff);
        assert_eq!(indicator_bounds(buttons, 1.), file);
        let halfway = indicator_bounds(buttons, 0.5);
        assert_eq!(halfway.left(), px(36.));
        assert_eq!(halfway.right(), px(96.));
    }

    #[test]
    fn reveal_covers_each_pixel_inside_the_rounded_indicator_once() {
        for scale in [1., 2.] {
            for height in [18., 24., 33., 48.] {
                let pill = Bounds::new(point(px(8.25), px(5.)), size(px(65.), px(height)));
                let masks = pill_masks(pill, scale);
                let radius = pill.size.height / 2.;
                for y in 0..(height * scale) as i32 {
                    for x in 0..(80. * scale) as i32 {
                        let sample = point(
                            px((x as f32 + 0.5) / scale),
                            pill.top() + px((y as f32 + 0.5) / scale),
                        );
                        let center = sample.x.clamp(pill.left() + radius, pill.right() - radius);
                        let distance = f32::from(sample.x - center)
                            .hypot(f32::from(sample.y - pill.center().y));
                        let count = masks.iter().filter(|mask| mask.contains(&sample)).count();
                        assert_eq!(
                            count,
                            usize::from(distance < f32::from(radius)),
                            "{sample:?} in {pill:?} at {scale}x"
                        );
                    }
                }
            }
        }
    }
}
