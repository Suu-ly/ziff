use super::*;
use lyon_path::{LineCap, LineJoin};

pub(super) enum ButtonIcon {
    Static(Symbol),
    Fold(f32),
    Sidebar(f32),
}

impl From<Symbol> for ButtonIcon {
    fn from(symbol: Symbol) -> Self {
        Self::Static(symbol)
    }
}

impl ButtonIcon {
    pub(super) fn fold(folded: bool, progress: Option<f32>) -> Self {
        match progress {
            Some(p) => Self::Fold(p),
            None if folded => Symbol::Expand.into(),
            None => Symbol::Collapse.into(),
        }
    }

    pub(super) fn sidebar(hidden: bool, progress: Option<f32>) -> Self {
        match progress {
            Some(p) => Self::Sidebar(p),
            None if hidden => Symbol::ShowSidebar.into(),
            None => Symbol::HideSidebar.into(),
        }
    }

    pub(super) fn element(self, palette: Palette, selected: bool) -> AnyElement {
        let color = palette.control_text(selected);
        match self {
            Self::Static(Symbol::Loading) => spinner(palette.text, 16).into_any_element(),
            Self::Static(icon) => icon.icon(color).into_any_element(),
            Self::Fold(p) => animated(color, move |path| fold(path, p)),
            Self::Sidebar(p) => animated(color, move |path| sidebar(path, p)),
        }
    }
}

// Match the Tabler assets' 24-unit view box and 1.5 dp round strokes at 16 dp.
fn animated(color: u32, draw: impl FnOnce(&mut PathBuilder) + 'static) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, w, _| {
            w.request_animation_frame();
            let scale = f32::from(bounds.size.width) / 24.;
            let stroke = StrokeOptions::default()
                .with_line_width(2.25 * scale)
                .with_line_cap(LineCap::Round)
                .with_line_join(LineJoin::Round);
            let mut path = PathBuilder::default().with_style(PathStyle::Stroke(stroke));
            draw(&mut path);
            path.scale(scale);
            path.translate(bounds.origin);
            if let Ok(path) = path.build() {
                w.paint_path(path, rgb(color));
            }
        },
    )
    .size(dp(16.))
    .flex_shrink_0()
    .into_any_element()
}

fn at(x: f32, y: f32) -> Point<Pixels> {
    point(px(x), px(y))
}

fn fold(path: &mut PathBuilder, p: f32) {
    let top = 9. - 6. * p;
    let bottom = 24. - top;
    for side in [-1., 1.] {
        let x = |offset: f32| 12. + side * offset;
        path.move_to(at(x(6.), top));
        path.line_to(at(x(7.), top));
        path.arc_to(at(2., 2.), px(0.), false, side > 0., at(x(9.), top + 2.));
        path.line_to(at(x(9.), bottom - 2.));
        path.arc_to(at(2., 2.), px(0.), false, side > 0., at(x(7.), bottom));
        path.line_to(at(x(6.), bottom));
    }
    for direction in [-1., 1.] {
        let y = |offset: f32| 12. + direction * offset;
        path.move_to(at(12., y(9.)));
        path.line_to(at(12., y(2.)));
        path.move_to(at(9., y(5. + p)));
        path.line_to(at(12., y(2. + 7. * p)));
        path.line_to(at(15., y(5. + p)));
    }
}

fn sidebar(path: &mut PathBuilder, p: f32) {
    path.move_to(at(4., 6.));
    path.arc_to(at(2., 2.), px(0.), false, true, at(6., 4.));
    path.line_to(at(18., 4.));
    path.arc_to(at(2., 2.), px(0.), false, true, at(20., 6.));
    path.line_to(at(20., 18.));
    path.arc_to(at(2., 2.), px(0.), false, true, at(18., 20.));
    path.line_to(at(6., 20.));
    path.arc_to(at(2., 2.), px(0.), false, true, at(4., 18.));
    path.close();
    path.move_to(at(9., 4.));
    path.line_to(at(9., 20.));
    path.move_to(at(15. - p, 10.));
    path.line_to(at(13. + 3. * p, 12.));
    path.line_to(at(15. - p, 14.));
}
