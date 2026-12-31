use crate::image_preview::Location;
use crate::navigation::{PickerKind, RefSide};
use crate::selection::{SelectionDrag, SelectionUnit};
use crate::shortcuts::Command as Shortcut;
use crate::zoom::{border_width, dp};
mod color_picker;
pub(crate) mod context_ui;
mod counts;
use context_ui::DiffLocation;
mod disabled_style;
pub(crate) mod file_tabs;
mod files_ui;
pub(crate) mod find_ui;
mod group_ui;
mod hover_docs;
mod hover_style;
mod hover_ui;
use hover_ui::ToastLayout;
mod icon_motion;
use icon_motion::ButtonIcon;
mod image_ui;
pub(crate) mod keyboard;
mod navigation_ui;
mod notes_ui;
mod picker_text;
mod popup_ui;
use popup_ui::{Elevation, Placement};
mod scrollbar;
use scrollbar::TrackStyle;
pub(crate) mod selection_scroll;
mod shortcuts_ui;
mod startup;
mod tooltip_ui;
mod typography;
pub use tooltip_ui::TooltipExt;
#[cfg(test)]
pub(crate) use tooltip_ui::blame_footer_edge;
use typography::{Typography, TypographyExt};
mod workspace_selector;
mod workspace_ui;
use crate::{
    cards::{CARD_BOTTOM, CARD_RADIUS, HEADER_HEIGHT, gap_after},
    fonts::InterfaceFont,
    git::Kind,
    icons::Symbol,
    review_state::ReviewState,
    store::{self, Note, PRESETS, Pos, Side},
    theme::{self, ColorChoice, ColorSetting, FilledSurface, Palette, Surface, THEMES},
    viewer::*,
};
use gpui::{prelude::*, *};
use gpui_component::{
    Theme, ThemeMode,
    input::{Input, InputState},
};
use std::ops::Range;

const NOTE_ACTION_GAP: f32 = 12.;
const BUTTON_HEIGHT: f32 = 32.;

pub(crate) fn code_line_height(zoom: crate::zoom::Zoom) -> Pixels {
    Typography::Code.resolve(zoom).line_height
}

pub fn row() -> Div {
    div().flex().items_center()
}

// The Tabler check path has two strokes in a 1:2 length ratio.
fn animated_tick(
    color: u32,
    icon_size: u8,
    started: Option<std::time::Instant>,
) -> impl IntoElement {
    let Some(started) = started else {
        return Symbol::Check.icon_at(color, icon_size).into_any_element();
    };
    canvas(
        |_, _, _| (),
        move |bounds, _, w, cx| {
            let progress = crate::motion::check_progress(
                cx.background_executor()
                    .now()
                    .saturating_duration_since(started),
            );
            if progress < 1. {
                w.request_animation_frame();
            }
            if progress == 0. {
                return;
            }
            let unit = bounds.size.width / 24.;
            let at = |x: f32, y: f32| bounds.origin + point(unit * x, unit * y);
            let first = (progress * 3.).min(1.) * 5.;
            let second = (progress * 3. - 1.).max(0.) * 5.;
            let start = at(5., 12.);
            let elbow = at(5. + first, 12. + first);
            let end = at(10. + second, 17. - second);
            let width = bounds.size.width * (1.5 / f32::from(icon_size));
            let mut path = PathBuilder::stroke(width);
            path.move_to(start);
            path.line_to(elbow);
            if second > 0. {
                // Separate subpaths let the round end caps form a round join.
                path.move_to(elbow);
                path.line_to(end);
            }
            if let Ok(path) = path.build() {
                w.paint_path(path, rgb(color));
            }
            for center in [start, elbow]
                .into_iter()
                .chain((second > 0.).then_some(end))
            {
                w.paint_quad(
                    fill(Bounds::centered_at(center, size(width, width)), rgb(color))
                        .corner_radii(width * 0.5),
                );
            }
        },
    )
    .size(dp(f32::from(icon_size)))
    .flex_shrink_0()
    .into_any_element()
}

pub(crate) const EDITORS: [(&str, &str); 3] = [
    ("Cursor", "editors/cursor.svg"),
    ("VS Code", "editors/vscode.svg"),
    ("Antigravity", "editors/antigravity.svg"),
];

const TAB_HEIGHT: f32 = 30.;
const VIEW_SELECTOR_INSET: f32 = 3.;
const SEARCH_ROW_HEIGHT: f32 = 48.;
const ICON_BUTTON_SIZE: f32 = 32.;
const DIFF_BAND_PADDING: f32 = 4.;
const DIFF_BAND_SIDE_PADDING: f32 = 12.;
const DIFF_BAND_HEIGHT: f32 = ICON_BUTTON_SIZE + 2. * DIFF_BAND_PADDING;

fn search_row() -> Div {
    row()
        .h(dp(SEARCH_ROW_HEIGHT))
        .pb(dp(8.))
        .gap(dp(8.))
        .flex_shrink_0()
}
pub fn column() -> Div {
    div().flex().flex_col()
}
const POPUP_RADIUS: f32 = 20.;

fn popup_surface(id: impl Into<ElementId>, p: Palette, zoom: crate::zoom::Zoom) -> Stateful<Div> {
    column()
        .id(id)
        .shadow(Elevation::Dialog.shadows(zoom))
        .overflow_hidden()
        .bg(rgb(p.surface(Surface::Dialog)))
        .rounded(dp(POPUP_RADIUS))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

fn popup_backdrop(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .justify_center()
        .items_start()
}

const SETTINGS_OPTION_GAP: f32 = 2.;

fn settings_options() -> Div {
    column().w_full().min_w_0().gap(dp(SETTINGS_OPTION_GAP))
}
pub fn label(text: impl Into<SharedString>, color: u32) -> Div {
    div()
        .typography(Typography::BodyCompact)
        .text_color(rgb(color))
        .child(text.into())
}
#[derive(Clone, Copy)]
enum Severity {
    Success,
    Warning,
    Error,
}

impl Severity {
    fn name(self) -> &'static str {
        match self {
            Self::Success => "Success",
            Self::Warning => "Warning",
            Self::Error => "Error",
        }
    }

    fn color(self, p: Palette) -> u32 {
        match self {
            Self::Success => p.success(),
            Self::Warning => p.warning(),
            Self::Error => p.error(),
        }
    }
}

fn warning(text: impl Into<SharedString>, p: Palette) -> Div {
    notice(Severity::Warning, text.into(), p, None)
}

fn error_message(text: impl Into<SharedString>, p: Palette) -> Div {
    notice(Severity::Error, text.into(), p, None)
}

fn notice(
    severity: Severity,
    text: SharedString,
    p: Palette,
    transform: Option<Transformation>,
) -> Div {
    let content = label(text, severity.color(p)).whitespace_normal();
    notice_body(severity, content, Typography::BodySmall, p, transform)
}

const NOTICE_TEXT_INSET: f32 = 12. + 8.;

fn notice_body(
    severity: Severity,
    content: Div,
    role: Typography,
    p: Palette,
    transform: Option<Transformation>,
) -> Div {
    let name = severity.name();
    let symbol = match severity {
        Severity::Success => Symbol::Resolve,
        Severity::Warning | Severity::Error => Symbol::AlertTriangle,
    };
    // Reserve the icon and gap in the text column, so the wrapping width is
    // definite even inside a shrinking panel or a content-sized popup.
    column().min_w_0().child(
        column()
            .relative()
            .min_w_0()
            .pl(dp(NOTICE_TEXT_INSET))
            .child(
                symbol
                    .icon_at(severity.color(p), 12)
                    .when_some(transform, |icon, t| icon.with_transformation(t))
                    .absolute()
                    .left_0()
                    .top(dp((role.style().line_height - 12.) / 2.))
                    .debug_selector(move || format!("{name} icon")),
            )
            .child(
                content
                    .typography(role)
                    .debug_selector(move || format!("{name} text")),
            ),
    )
}
fn review_state_message(state: ReviewState, palette: Palette) -> Div {
    let path = SharedString::from(state.asset_path(palette));
    let title = state.title();
    column()
        // Release the previous palette's raster when the image changes.
        .image_cache(retain_all(path.clone()))
        .flex_1()
        .min_w_0()
        .items_center()
        .justify_center()
        .px(dp(12.))
        // The SVG inset and the label's line box also contribute to the visible gap.
        .gap(dp(4.))
        .child(
            img(path)
                .debug_selector(move || {
                    match state {
                        ReviewState::NoRepository => "Repository state illustration",
                        ReviewState::NoNotes => "Notes state illustration",
                        ReviewState::NoFiles => "File state illustration",
                        _ => "Review state illustration",
                    }
                    .into()
                })
                .w(dp(130.))
                .max_w_full()
                .h(dp(96.))
                .flex_shrink_0(),
        )
        .child(
            (if matches!(state, ReviewState::LoadError) {
                notice_body(
                    Severity::Error,
                    label(title, Severity::Error.color(palette)).whitespace_normal(),
                    Typography::LabelLarge,
                    palette,
                    None,
                )
            } else {
                label(title, palette.dim).typography(Typography::LabelLarge)
            })
            .debug_selector(|| title.into())
            .text_center(),
        )
}
const INPUT_INSET: f32 = 16.;

// Pickers use the caret alone. Find and filters draw their own focus borders.
fn borderless_input(field: &Entity<InputState>, cx: &App) -> Input {
    Input::new(field)
        .appearance(false)
        .bordered(false)
        .focus_bordered(false)
        .rounded_full()
        .border_0()
        .px(dp(INPUT_INSET))
        .py(dp(7.))
        .min_h(dp(36.))
        .max_h(dp(36.))
        .typography(Typography::BodySmall)
        .font_family(Theme::global(cx).font_family.clone())
}

fn filter_input(field: &Entity<InputState>, p: Palette, w: &Window, cx: &App) -> Input {
    let focused = field.read(cx).focus_handle(cx).is_focused(w);
    borderless_input(field, cx)
        .border(p.border_width)
        .border_color(rgb(p.input_border(focused)))
        .bg(rgb(p.panel))
}

pub fn button_frame(id: impl Into<ElementId>, p: Palette) -> Stateful<Div> {
    row()
        .id(id)
        .justify_center()
        .flex_shrink_0()
        .rounded_full()
        .border(p.border_width)
        .border_color(transparent_black())
}

fn button_shape(id: impl Into<ElementId>, p: Palette) -> Stateful<Div> {
    button_frame(id, p)
        .focusable()
        .tab_stop(true)
        .cursor_pointer()
}

fn control_press(selected: bool, p: Palette) -> impl FnOnce(StyleRefinement) -> StyleRefinement {
    move |style| {
        if selected {
            style
                .bg(rgb(p.tint_pressed))
                .text_color(rgb(p.tint_pressed_ink))
        } else {
            style.bg(p.pressed_overlay())
        }
    }
}

fn focus_border(p: Palette) -> impl FnOnce(Stateful<Div>) -> Stateful<Div> {
    move |button| {
        button.when(p.show_focus, |s| {
            s.focus(move |s| s.border_color(rgb(p.focus_ring())))
        })
    }
}

fn control_base(id: impl Into<ElementId>, selected: bool, p: Palette) -> Stateful<Div> {
    button_shape(id, p)
        .text_color(rgb(p.control_text(selected)))
        .when(selected, |s| s.bg(rgb(p.tint)))
        .active(control_press(selected, p))
        .map(focus_border(p))
}

pub fn control(id: impl Into<ElementId>, selected: bool, p: Palette) -> Stateful<Div> {
    control_base(id, selected, p).hover(hover_style::control(selected, p))
}

fn row_control(id: impl Into<ElementId>, selected: bool, p: Palette) -> Stateful<Div> {
    if selected {
        control(id, true, p)
    } else {
        control_base(id, false, p).hover(hover_style::row(false, p))
    }
}

fn filled_dialog_control(id: impl Into<ElementId>, selected: bool, p: Palette) -> Stateful<Div> {
    if selected {
        control(id, true, p)
    } else {
        control_base(id, false, p)
            .bg(rgb(p.surface(Surface::Layer)))
            .hover(hover_style::filled(FilledSurface::Dialog, p))
    }
}

fn button_typography(element: Div, cx: &App) -> Div {
    element
        .typography(Typography::LabelMedium)
        .font_family(Theme::global(cx).font_family.clone())
}

pub fn button_body(
    frame: Stateful<Div>,
    text: SharedString,
    color: u32,
    cx: &App,
) -> Stateful<Div> {
    frame
        .h(dp(BUTTON_HEIGHT))
        .px_3()
        .text_color(rgb(color))
        .debug_selector(|| text.to_string())
        .child(button_typography(div(), cx).child(text))
}

pub(crate) fn button(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    selected: bool,
    p: Palette,
    cx: &Context<Viewer>,
    click: impl Fn(&mut Viewer, &mut Window, &mut Context<Viewer>) + 'static,
) -> Stateful<Div> {
    let color = p.control_text(selected);
    button_body(control(id, selected, p), text.into(), color, cx).on_click(cx.listener(
        move |v, _, w, cx| {
            cx.stop_propagation();
            click(v, w, cx);
            cx.notify();
        },
    ))
}
const GROUP_INNER_RADIUS: f32 = 8.;

fn group_corner(selected_radius: f32, progress: f32) -> Rems {
    dp(GROUP_INNER_RADIUS + (selected_radius - GROUP_INNER_RADIUS) * progress)
}

fn option_corners((index, count): (usize, usize), progress: f32) -> (Rems, Rems) {
    let radius = |outer| {
        if outer {
            dp(20. + 2. * progress)
        } else {
            group_corner(22., progress)
        }
    };
    (radius(index == 0), radius(index + 1 == count))
}

fn choice_row(
    id: impl Into<ElementId>,
    name: &'static str,
    frame: crate::motion::ChoiceFrame,
    preview: impl IntoElement,
    position: (usize, usize),
    p: Palette,
) -> Stateful<Div> {
    let selected = frame.selected;
    let (top, bottom) = option_corners(position, frame.progress);
    row_control(id, selected, p.for_row(selected))
        .debug_selector(|| name.to_owned())
        .w_full()
        .h(dp(44.))
        .rounded_t(top)
        .rounded_b(bottom)
        .px_3()
        .gap_2()
        .bg(rgb(if selected { p.tint } else { p.panel }))
        .child(div().typography(Typography::LabelMedium).child(name))
        .child(div().flex_1())
        .child(preview)
        .child(row().size(dp(16.)).flex_shrink_0().when(selected, |r| {
            r.child(animated_tick(p.accent, 16, frame.tick_started))
        }))
}

fn sidebar_indicator_quad(
    mut bounds: Bounds<Pixels>,
    progress: f32,
    p: Palette,
) -> Option<PaintQuad> {
    if progress == 0. {
        return None;
    }
    bounds.size.width *= progress;
    Some(fill(bounds, rgb(p.sidebar_resize_indicator())).corner_radii(bounds.size.width * 0.5))
}

fn sidebar_resize_handle(p: Palette, dragging: bool) -> Div {
    // Keep GPUI's pixel-snapped line bounds separate from the full hover target.
    let line = std::rc::Rc::new(std::cell::Cell::new(Bounds::default()));
    let measured = line.clone();
    let overlay = canvas(
        |bounds, w, cx| {
            let hit = w.insert_hitbox(bounds, HitboxBehavior::Normal);
            let slide = w.use_state(cx, |_, _| crate::motion::Slide::short_panel(false));
            (hit, slide)
        },
        move |_, (hit, slide), w, cx| {
            let now = cx.background_executor().now();
            let progress = slide.update(cx, |slide, _| {
                slide.set_at(dragging || hit.is_hovered(w), now);
                if dragging {
                    slide.finish();
                }
                if slide.moving_at(now) {
                    w.request_animation_frame();
                }
                slide.value_at(now) as f32
            });
            if let Some(quad) = sidebar_indicator_quad(line.get(), progress, p) {
                w.paint_quad(quad);
            }
        },
    )
    .absolute()
    .inset_0();
    div()
        .child(
            div()
                .id("resize-indicator")
                .debug_selector(|| "Resize indicator".into())
                .w(dp(2.))
                .h_full(),
        )
        .on_children_prepainted(move |bounds, _, _| measured.set(bounds[0]))
        .child(overlay)
}

fn scroll_separator(
    edge: &crate::motion::ScrollEdge,
    scroll: ScrollHandle,
    color: u32,
    width: Pixels,
) -> impl IntoElement + Styled {
    fading_separator(edge, move || scroll.offset().y < px(0.), color, width)
}

fn fading_separator(
    edge: &crate::motion::ScrollEdge,
    clipped: impl Fn() -> bool + 'static,
    color: u32,
    width: Pixels,
) -> impl IntoElement + Styled {
    let edge = edge.clone();
    canvas(
        |_, _, _| (),
        move |bounds, _, w, _| {
            let scrolled = clipped();
            let opacity = edge.opacity(scrolled, std::time::Instant::now());
            if (scrolled && opacity < 1.) || (!scrolled && opacity > 0.) {
                w.request_animation_frame();
            }
            if opacity > 0. {
                w.paint_quad(fill(bounds, theme::separator_color(color).opacity(opacity)));
            }
        },
    )
    .absolute()
    .left_0()
    .w_full()
    .h(width)
}
// Paint inside the existing bounds without changing the control's size.
fn pill_outline(ink: u32, width: Pixels) -> Div {
    div()
        .absolute()
        .inset_0()
        .rounded_full()
        .border(width)
        .border_color(rgb(ink))
}

const BADGE_GAP: f32 = 2.;

fn header_badge(fill: Div, p: Palette) -> Div {
    // A border over the accent leaves a faint fringe at the anti-aliased outer edge.
    div()
        .flex_shrink_0()
        .rounded_full()
        .bg(rgb(p.panel))
        .p(dp(BADGE_GAP))
        .child(
            fill.relative()
                .rounded_full()
                .bg(rgb(p.accent_fill))
                .children(
                    p.accent_outline(p.panel)
                        .map(|ink| pill_outline(ink, p.border_width)),
                ),
        )
}

fn settings_badge(p: Palette) -> Div {
    let fill = div()
        .debug_selector(|| "Settings badge".into())
        .size(dp(6.));
    header_badge(fill, p).absolute().top(dp(2.)).right(dp(2.))
}

fn animated_switch(progress: f32, p: Palette) -> Div {
    let (track, thumb) = p.switch_colors(progress);
    row()
        .w(dp(26.))
        .h(dp(15.))
        .px(dp(3.))
        .rounded_full()
        .bg(rgb(track))
        .child(
            div()
                .flex_shrink_0()
                .ml(dp(11. * progress))
                .size(dp(9.))
                .rounded_full()
                .bg(rgb(thumb)),
        )
}

struct FileBadge {
    icon: Svg,
    label: &'static str,
}

impl FileBadge {
    fn with_tooltip(self, id: impl Into<ElementId>) -> Stateful<Div> {
        div()
            .id(id)
            .flex_shrink_0()
            .hover_tooltip(self.label)
            .child(self.icon)
    }
}

fn file_badge(status: char, p: Palette, size: u8) -> Option<FileBadge> {
    let (symbol, color, label) = match status {
        'A' => (Symbol::Added, p.addition().ink, "File added"),
        'D' => (Symbol::Deleted, p.deletion().ink, "File deleted"),
        'R' => (Symbol::Renamed, p.accent, "Renamed or moved"),
        _ => return None,
    };
    Some(FileBadge {
        icon: symbol.icon_at(color, size),
        label,
    })
}

pub fn spinner(color: u32, size: u8) -> impl IntoElement {
    Symbol::Loading
        .icon_at(color, size)
        .debug_selector(|| "Spinner".into())
        .with_animation(
            "loading",
            Animation::new(std::time::Duration::from_millis(800)).repeat(),
            |svg, turn| svg.with_transformation(Transformation::rotate(percentage(turn))),
        )
}

fn icon_button(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    glyph: impl Into<ButtonIcon>,
    selected: bool,
    p: Palette,
    cx: &Context<Viewer>,
    action: impl Fn(&mut Viewer, &mut Window, &mut Context<Viewer>) + 'static,
) -> Stateful<Div> {
    icon_control(id, name, glyph, selected, p).on_click(cx.listener(move |v, _, w, cx| {
        cx.stop_propagation();
        action(v, w, cx);
        cx.notify()
    }))
}

fn icon_control(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    glyph: impl Into<ButtonIcon>,
    selected: bool,
    p: Palette,
) -> Stateful<Div> {
    let name = name.into();
    let tip = name.clone();
    control(id, selected, p)
        .size(dp(ICON_BUTTON_SIZE))
        .relative()
        .debug_selector(|| name.to_string())
        .hover_tooltip(tip)
        .child(glyph.into().element(p, selected))
}

impl Viewer {
    fn branch_control(&self, side: RefSide, w: &Window, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let caption = side.caption();
        let (branch, pin) = self.revision_labels(side);
        let selected_branch = if branch.is_empty() {
            "Select branch"
        } else {
            branch
        };
        let segments = [PickerKind::Branch(side), PickerKind::Commit(side)];
        let first = segments[0].segment().unwrap();
        let bounds = [
            self.branch_bounds[first].clone(),
            self.branch_bounds[first + 1].clone(),
        ];
        row()
            .gap(dp(2.))
            .min_w_0()
            .on_children_prepainted(move |children, w, _| {
                for (stored, new) in bounds.iter().zip(children) {
                    if stored.replace(new) != new {
                        w.request_animation_frame();
                    }
                }
            })
            .children(segments.map(|kind| {
                let leading = matches!(kind, PickerKind::Branch(_));
                let index = kind.segment().unwrap();
                let loading = self.is_loading(LoadTrigger::Picker(kind));
                let radius = group_corner(17., self.segment_motion[index].value());
                let title = if leading {
                    selected_branch
                } else {
                    match pin {
                        Some(crate::git::WORKTREE) => "Uncommitted",
                        Some(sha) => sha.get(..7).unwrap_or(sha),
                        None => "Latest",
                    }
                };
                let name = if leading {
                    caption.to_owned()
                } else {
                    format!("{caption} commit")
                };
                let tip = if leading {
                    format!("{caption} branch · {selected_branch}")
                } else {
                    format!(
                        "{caption} commit · {}",
                        if pin == Some(crate::git::WORKTREE) {
                            crate::git::WORKTREE_LABEL
                        } else {
                            pin.unwrap_or("Latest")
                        }
                    )
                };
                row()
                    .id(("revision-segment", index))
                    .relative()
                    .debug_selector(move || name.clone())
                    .track_focus(&self.segment_focus[index])
                    .tab_stop(true)
                    .h(dp(34.))
                    .min_w_0()
                    .gap_1()
                    .when(leading, |s| s.max_w(dp(175.)).px_3())
                    .when(!leading, |s| s.flex_shrink_0().px_2())
                    .border(p.border_width)
                    .border_color(transparent_black())
                    .map(focus_border(p))
                    .rounded_l(if leading { dp(17.) } else { radius })
                    .rounded_r(if leading { radius } else { dp(17.) })
                    .bg(rgb(p.surface(Surface::Layer)))
                    .cursor_pointer()
                    .hover(hover_style::filled(FilledSurface::Panel, p))
                    .child(
                        self.fitted_label(title, Typography::BodyCompact, self.colors.text, w)
                            .when(leading && loading, |label| {
                                // Fit the text beside the overlay within its original measured width.
                                label.child(div().w(dp(16.)).flex_shrink_0())
                            }),
                    )
                    .when(loading, |s| {
                        s.child(
                            div()
                                .size(dp(12.))
                                .flex_shrink_0()
                                .when(leading, |icon| icon.absolute().right_3())
                                .debug_selector(|| format!("loading-segment-{index}"))
                                .child(spinner(p.dim, 12)),
                        )
                    })
                    .when(!leading && !loading, |s| {
                        s.child(
                            div()
                                .size(dp(12.))
                                .flex_shrink_0()
                                .child(Symbol::Next.icon(p.dim)),
                        )
                    })
                    .hover_tooltip(tip)
                    .on_click(cx.listener(move |v, _, w, cx| v.pick_revision(kind, w, cx)))
            }))
    }
    fn notes_badge(&self, count: usize, w: &Window) -> (Div, Pixels) {
        let zoom = self.state.zoom;
        let text = SharedString::from(count.to_string());
        let mut run = w.text_style().to_run(text.len());
        run.font.family = self.state.interface_font.family().into();
        let style = Typography::LabelSmall.resolve(zoom);
        run.font.weight = style.weight;
        let height = style.line_height;
        let padding = zoom.px(4.);
        let line = w
            .text_system()
            .shape_line(text.clone(), style.size, &[run], None);
        let width = (line.width.ceil() + padding * 2.).max(height);
        let fill = label(text, self.colors.on_accent)
            .debug_selector(|| "Open notes badge".into())
            .w(width)
            .h(height)
            .px(padding)
            .text_center()
            .whitespace_nowrap()
            .typography_px(style);
        let badge = header_badge(fill, self.colors);
        (badge, width + zoom.px(2. * BADGE_GAP))
    }

    fn notes_button(&self, w: &Window, cx: &Context<Self>) -> Stateful<Div> {
        const GROUP: &str = "notes-button";
        let p = self.colors;
        let count = if self.is_loading(LoadTrigger::Repository) {
            0
        } else {
            self.state
                .notes
                .iter()
                .filter(|n| n.belongs(&self.review, self.session.as_ref()) && !n.resolved)
                .count()
        };
        let selected = self.page == Page::Notes;
        let tip = self.state.shortcuts.caption(Shortcut::Notes, "Notes");
        let disc_width = self.state.zoom.px(ICON_BUTTON_SIZE);
        let icon = row()
            .id("notes-disc")
            .mt(dp(4.))
            .size(disc_width)
            .justify_center()
            .flex_shrink_0()
            .rounded_full()
            .debug_selector(|| "Notes icon surface".into())
            .when(selected, |s| s.bg(rgb(p.tint)))
            .group_hover(GROUP, hover_style::control(selected, p))
            .group_active(GROUP, control_press(selected, p))
            .border(p.border_width)
            .border_color(if p.show_focus && self.notes_button_focus.is_focused(w) {
                rgb(p.focus_ring()).into()
            } else {
                transparent_black()
            })
            .child(Symbol::Message.icon(p.control_text(selected)));
        row()
            .id("notes-tab")
            .debug_selector(|| "Notes".into())
            .group(GROUP)
            .items_start()
            .track_focus(&self.notes_button_focus)
            .w(disc_width)
            .h(dp(40.))
            .flex_shrink_0()
            .cursor_pointer()
            .hover_tooltip(tip)
            .child(icon)
            // GPUI paints a parent's border after its children. Paint the badge as
            // a later sibling of the ring, inside the same pointer and keyboard target.
            .when(count > 0, |s| {
                let (badge, width) = self.notes_badge(count, w);
                let overlap = self.state.zoom.px(14.);
                s.w(disc_width + width - overlap).child(badge.ml(-overlap))
            })
            .on_click(cx.listener(|v, _, w, cx| {
                cx.stop_propagation();
                v.toggle_panel(Page::Notes, w, cx);
            }))
    }
    pub(crate) fn refresh_icon(&self) -> Symbol {
        if self.is_loading(LoadTrigger::Refresh)
            || (self.review_load.is_some() && self.picker.is_none())
        {
            Symbol::Loading
        } else {
            Symbol::Refresh
        }
    }

    fn topbar(&mut self, totals: Div, w: &Window, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let hidden = !self.sidebar_slide.is_open();
        if !self.state.animations.side {
            self.sidebar_icon.snap(hidden);
        }
        let sidebar = self
            .sidebar_icon
            .frame(hidden, cx.background_executor().now());
        let compact = w.viewport_size().width < self.state.zoom.px(400.);
        let stacked = w.viewport_size().width < self.state.zoom.px(800.);
        let branch_pickers = || {
            row()
                .min_w_0()
                .gap_2()
                .child(self.branch_control(RefSide::Source, w, cx))
                .child(Symbol::Moved.icon(p.dim))
                .child(self.branch_control(RefSide::Target, w, cx))
        };
        let settings_tip = self.state.shortcuts.caption(Shortcut::Settings, "Settings");
        let mut header = row()
            .h(dp(52.))
            .when(!w.is_fullscreen(), |s| s.pl(px(66.)))
            .gap_2()
            .child(icon_button(
                "toggle-sidebar",
                self.state.shortcuts.caption(
                    Shortcut::Sidebar,
                    if hidden {
                        "Show file sidebar"
                    } else {
                        "Hide file sidebar"
                    },
                ),
                ButtonIcon::sidebar(hidden, sidebar),
                false,
                p,
                cx,
                |v, w, cx| v.toggle_sidebar(w, cx),
            ))
            .when(!stacked, |s| s.child(branch_pickers()))
            .child(icon_button(
                "reload",
                "Refresh",
                self.refresh_icon(),
                false,
                p,
                cx,
                |v, _, cx| v.refresh(cx),
            ))
            .child(
                div()
                    .id("window-drag")
                    .flex_1()
                    .h_full()
                    .min_w(dp(12.))
                    .debug_selector(|| "Titlebar drag spacer".into())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|v, event: &MouseDownEvent, w, cx| {
                            if event.click_count == 2 {
                                w.titlebar_double_click();
                            } else if event.click_count == 1 {
                                v.titlebar.drag_spacer();
                            }
                            cx.stop_propagation();
                        }),
                    ),
            );
        let mut second = None;
        if compact {
            second = Some(totals.pb_2());
        } else {
            header = header.child(totals);
        }
        column()
            .px(dp(12.))
            .bg(rgb(p.panel))
            .flex_shrink_0()
            .child(
                header
                    .when(!self.files.enabled, |h| h.child(self.notes_button(w, cx)))
                    .child(
                        icon_button(
                            "settings-tab",
                            settings_tip,
                            Symbol::Settings,
                            self.page == Page::Settings,
                            p,
                            cx,
                            |v, w, cx| v.toggle_panel(Page::Settings, w, cx),
                        )
                        .when(
                            self.integration
                                .as_ref()
                                .is_some_and(|i| i.ui.settings_badge(cx)),
                            |button| button.child(settings_badge(p)),
                        )
                        .debug_selector(|| "Settings".into()),
                    ),
            )
            .when(stacked, |s| s.child(branch_pickers().pb_1()))
            .children(second)
            .on_children_prepainted(|rows, w, _| {
                if let Some(header) = rows.first() {
                    crate::titlebar::align_buttons(w, header.center().y);
                }
            })
    }
    fn sidebar(
        &self,
        mode: WorkspaceMode,
        width: Pixels,
        skeleton: Option<Hsla>,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.colors;
        let files = mode == WorkspaceMode::File;
        let skeleton = skeleton.filter(|_| !self.incoming_tree_ready(mode));
        let active = mode == self.mode();
        let progress = self.filters_slide.value();
        // Keep the scrollbar's local origin on the same pixel grid as the divider.
        let scale = w.scale_factor();
        let left_inset = (self.state.zoom.px(12.) * scale).round() / scale;
        column()
            .w(width)
            .h_full()
            .min_h_0()
            .flex_shrink_0()
            .pl(left_inset)
            .pr(dp(scrollbar::SIDEBAR_GUTTER))
            .bg(rgb(p.panel))
            .child(
                row()
                    .id("files-heading")
                    .debug_selector(|| "Files changed heading".into())
                    .relative()
                    .h(dp(HEADER_HEIGHT))
                    .flex_shrink_0()
                    .gap_2()
                    .child(
                        label(if files { "Files" } else { "Files changed" }, p.text)
                            .typography(Typography::TitleSmall),
                    )
                    .child(div().flex_1())
                    .when(!files && skeleton.is_none(), |r| {
                        r.child(label(self.tree_for(mode).matching_count.to_string(), p.dim))
                    })
                    .when(!files, |h| {
                        h.child(
                            icon_button(
                                "filter-switch",
                                "Filters",
                                Symbol::Filters,
                                self.filters_open,
                                p,
                                cx,
                                |v, _, _| {
                                    v.filters_open = !v.filters_open;
                                    v.filters_slide
                                        .set_animated(v.filters_open, v.state.animations.side);
                                },
                            )
                            .tab_stop(active),
                        )
                    }),
            )
            .when(!files && progress > 0., |s| {
                s.child(self.filter_panel(progress, w, cx))
            })
            .child(match skeleton {
                Some(ink) => startup::tree(ink),
                None => column()
                    .group("file-tree")
                    .relative()
                    .min_w_0()
                    .min_h_0()
                    .flex_1()
                    .when(active, |s| {
                        s.when(!self.tree_for(mode).rows().is_empty(), |s| {
                            s.child(self.tree_tab_stop(cx))
                        })
                        .when_some(self.tree_for(mode).take_reveal_row(), |s, row| {
                            s.child(self.tree_reveal(row))
                        })
                    })
                    .child(self.file_tree(mode, w, cx))
                    .when(active, |pane| {
                        pane.child(
                            scrollbar::sidebar("tree-bar", self.tree_scroll().base_handle(), p)
                                .bottom(dp(PANE_GAP)),
                        )
                        .child(
                            scroll_separator(
                                if files {
                                    &self.sidebar_snapshot().tree_edge
                                } else {
                                    &self.tree_edge
                                },
                                self.tree_scroll().base_handle().clone(),
                                p.sidebar_border,
                                p.border_width,
                            )
                            .top_0(),
                        )
                    }),
            })
    }
    fn filter_panel(&self, progress: f32, w: &Window, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let cap = w.viewport_size().height * 0.44;
        let height = self.filter_content_height.unwrap_or(cap).min(cap);
        let content = div()
            .w_full()
            .on_children_prepainted(cx.processor(|v, bounds: Vec<Bounds<Pixels>>, _, cx| {
                if !v.files.enabled
                    && let Some(content) = bounds.first()
                    && v.filter_content_height != Some(content.size.height)
                {
                    v.filter_content_height = Some(content.size.height);
                    cx.notify();
                }
            }))
            .child(self.filters(w, cx));
        let scroll = div()
            .id("filter-scroll")
            .w_full()
            .debug_selector(|| "Filter options".into())
            .h(height)
            .when(!self.files.enabled, |s| {
                s.track_scroll(&self.filter_scroll).overflow_y_scroll()
            })
            .when(self.files.enabled, |s| {
                s.relative().top(self.filter_scroll.offset().y)
            })
            .child(content);

        // Clip the animated surface independently of the adjacent scrollbar.
        div()
            .relative()
            .h(height * progress)
            .mb(dp(8. * progress))
            .flex_shrink_0()
            .opacity(progress)
            .child(
                div()
                    .h_full()
                    .overflow_hidden()
                    .rounded(dp(16.))
                    .bg(rgb(p.surface(Surface::Layer)))
                    .child(scroll),
            )
            .when(!self.files.enabled, |pane| {
                pane.child(scrollbar::sidebar("filters-bar", &self.filter_scroll, p))
            })
    }

    fn filters(&self, w: &Window, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let pattern_field = |title: &'static str, field: &Entity<InputState>, hint| {
            column()
                .id(title)
                .relative()
                .when(!self.files.enabled, |s| {
                    s.child(
                        self.reveal_focus(&field.read(cx).focus_handle(cx), &self.filter_scroll),
                    )
                })
                .gap(dp(8.))
                .child(label(title, p.dim))
                .child(if self.files.enabled {
                    workspace_ui::outgoing_filter(field.read(cx).value(), hint, p)
                        .flex()
                        .items_center()
                        .px_4()
                        .h(dp(36.))
                        .rounded_full()
                        .bg(rgb(p.panel))
                        .into_any_element()
                } else {
                    filter_input(field, p, w, cx).into_any_element()
                })
        };
        let patterns = column()
            .gap(dp(12.))
            .child(pattern_field(
                "Files to include",
                &self.ui.include,
                Inputs::INCLUDE_HINT,
            ))
            .child(pattern_field(
                "Files to exclude",
                &self.ui.exclude,
                Inputs::EXCLUDE_HINT,
            ));
        let mut visibility = column()
            .gap(dp(8.))
            .child(label("Visibility", p.text).typography(Typography::LabelMedium));
        let reviewed = (None, ("Reviewed files", "Show files marked as reviewed"));
        let patterns_by_type = PRESETS
            .iter()
            .copied()
            .enumerate()
            .map(|(i, entry)| (Some(i), entry));
        let switches = std::iter::once(reviewed).chain(patterns_by_type);
        for ((preset, (name, patterns)), focus) in switches.zip(&self.filter_switch_focus) {
            let slide = preset.map_or(&self.reviewed_slide, |i| &self.preset_slides[i]);
            let switch = animated_switch(slide.value_at(cx.background_executor().now()), p)
                .debug_selector(move || format!("{name} switch"))
                .relative()
                .when(
                    p.show_focus && !self.files.enabled && focus.is_focused(w),
                    |s| {
                        s.child(
                            pill_outline(p.focus_ring(), p.border_width)
                                .inset(dp(-3.))
                                .debug_selector(|| "Filter switch focus".into()),
                        )
                    },
                );
            let toggle = row()
                .id(name)
                .debug_selector(move || name.into())
                .when(!self.files.enabled, |r| {
                    r.track_focus(focus)
                        .child(self.reveal_focus(focus, &self.filter_scroll))
                })
                .p(p.border_width)
                .gap_2()
                .h(dp(24.))
                .flex_shrink_0()
                .cursor_pointer()
                .on_click(cx.listener(move |v, _, _, cx| {
                    if let Some(i) = preset {
                        v.state.presets[i] = !v.state.presets[i];
                        v.preset_slides[i]
                            .set_at(!v.state.presets[i], cx.background_executor().now());
                    } else {
                        v.state.show_reviewed = !v.state.show_reviewed;
                        v.reviewed_slide
                            .set_at(v.state.show_reviewed, cx.background_executor().now());
                    }
                    v.refilter(cx);
                    v.save()
                }))
                .child(switch)
                .child(label(name, p.text))
                .hover_tooltip(patterns);
            visibility = visibility.child(toggle);
        }
        column()
            .w_full()
            .min_w_0()
            .px_3()
            .pt_3()
            .pb(dp(8.))
            .gap(dp(12.))
            .child(patterns)
            .when(!self.filter_error.is_empty(), |s| {
                s.child(
                    warning(self.filter_error.clone(), p)
                        .w_full()
                        .debug_selector(|| "Filter warning".into()),
                )
            })
            .child(visibility)
    }
    fn review_metadata(&self, mode: WorkspaceMode, w: &Window, cx: &Context<Self>) -> Div {
        if self.incoming.is_some() && mode == WorkspaceMode::Diff {
            return row();
        }
        let p = self.colors;
        row()
            .justify_end()
            .min_w_0()
            .overflow_hidden()
            .gap_2()
            .when_some(self.attribution(mode).map(|b| &b.details), |bar, blame| {
                let commit = (!self.review.local_revision(&blame.sha)).then(|| blame.clone());
                tooltip_ui::with_blame(bar, commit, p, cx)
            })
            .when_some(self.review.source_worktree.as_deref(), |bar, path| {
                let name = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy();
                let tip = format!("Worktree · {}", path.display());
                bar.child(
                    row()
                        .id("worktree-name")
                        .debug_selector(|| "Source worktree".into())
                        .flex_shrink_0()
                        .max_w_full()
                        .min_w_0()
                        .gap_2()
                        .child(Symbol::Worktree.icon(p.dim))
                        .child(self.fitted_label(
                            &name,
                            Typography::BodyCompact,
                            self.colors.text,
                            w,
                        ))
                        .hover_tooltip(tip),
                )
            })
    }
    fn toolbar(&mut self, frame: WorkspaceFrame, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let switching = self.is_loading(LoadTrigger::Repository);
        let document = self.document_target(WorkspaceMode::Diff);
        let displayed = crate::navigation::displayed_files(&self.shown, self.note_file);
        let folded = !switching
            && !displayed.is_empty()
            && displayed.iter().all(|i| self.collapsed.contains(i));
        if self.files.enabled || switching {
            self.fold_icon.snap(folded);
        }
        let fold = self.fold_icon.frame(folded, cx.background_executor().now());
        search_row()
            .px(dp(PANE_GAP))
            .w_full()
            .justify_end()
            .child(self.workspace_selector(frame, cx))
            .when(switching, |bar| bar.child(div().flex_1()))
            .when(
                (self.files.enabled || self.groups.visible()) && !switching,
                |bar| {
                    let tabs = if self.files.enabled {
                        &self.file_tabs
                    } else {
                        &self.group_tabs
                    };
                    bar.child(
                        AnyView::from(tabs.clone()).cached(
                            StyleRefinement::default()
                                .flex_1()
                                .min_w_0()
                                .h(dp(TAB_HEIGHT)),
                        ),
                    )
                },
            )
            .when(
                !self.files.enabled && !self.groups.visible() && !switching,
                |bar| bar.child(div().flex_1()),
            )
            .child(
                icon_button(
                    "find-trigger",
                    self.state.shortcuts.caption(Shortcut::Find, "Find"),
                    Symbol::Find,
                    self.find_open,
                    p,
                    cx,
                    |v, w, cx| v.invoke_find(w, cx),
                )
                .size(dp(TAB_HEIGHT))
                .debug_selector(|| "Open Find".into()),
            )
            .when(!self.files.enabled, |bar| {
                bar.child(
                    icon_button(
                        ("fold", self.document_layout),
                        if folded { "Expand all" } else { "Collapse all" },
                        ButtonIcon::fold(folded, fold),
                        false,
                        p,
                        cx,
                        move |v, _, _| {
                            if switching || !document.current(v) {
                                return;
                            }
                            if folded {
                                for i in
                                    crate::navigation::displayed_files(&v.shown, v.note_file).iter()
                                {
                                    v.collapsed.remove(i);
                                }
                            } else {
                                v.collapsed.extend(
                                    crate::navigation::displayed_files(&v.shown, v.note_file)
                                        .iter()
                                        .copied(),
                                );
                            }
                            v.rebuild()
                        },
                    )
                    // Rebuilding the rows invalidates a pending press, but the
                    // keyboard focus stays on the toolbar control.
                    .track_focus(&self.fold_focus)
                    .size(dp(TAB_HEIGHT)),
                )
            })
    }
    fn diff_document(
        &self,
        skeleton: Option<Hsla>,
        toasts: Option<&ToastLayout>,
        w: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let has_draft = self.visible_inline_draft().is_some();
        let show_rows = skeleton.is_none() && (!self.rows.is_empty() || has_draft);
        column()
            .id("document-pane")
            .relative()
            .debug_selector(|| "Diff pane".into())
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .when(skeleton.is_none(), |s| s.rounded(dp(CARD_RADIUS)))
            .when_some(skeleton, |s, ink| {
                let layout = startup::DiffLayout {
                    split: !self.files.enabled && self.state.split,
                    unzoomed_viewport_height: f32::from(w.viewport_size().height)
                        / self.state.zoom.factor(),
                };
                s.rounded_t(dp(CARD_RADIUS))
                    .child(startup::diff(self.colors, ink, layout))
                    .when(self.is_loading(LoadTrigger::Refresh) && has_draft, |s| {
                        s.relative().child(self.refresh_draft_overlay(cx))
                    })
            })
            .when(
                skeleton.is_none() && self.rows.is_empty() && !has_draft,
                |s| {
                    let chooser = || {
                        button(
                            "choose-checkout",
                            "Choose repository",
                            true,
                            self.colors,
                            cx,
                            |v, _, cx| v.pick_repo(cx),
                        )
                    };
                    if self.state.repo.as_os_str().is_empty() {
                        return s.child(
                            review_state_message(ReviewState::NoRepository, self.colors)
                                .child(chooser().mt(dp(4.))),
                        );
                    }
                    let state = if self.review.root.as_os_str().is_empty() && !self.error.is_empty()
                    {
                        ReviewState::LoadError
                    } else if self.groups.empty() {
                        ReviewState::EmptyGroup
                    } else if self.review.files.is_empty() {
                        ReviewState::NoChanges
                    } else {
                        ReviewState::Filtered
                    };
                    s.child(review_state_message(state, self.colors)).when(
                        self.review.root.as_os_str().is_empty() && self.pending.is_none(),
                        |s| {
                            s.child(
                                row()
                                    .justify_center()
                                    .gap_2()
                                    .when(self.restore_failed(), |r| {
                                        r.child(button(
                                            "retry-saved",
                                            "Retry",
                                            false,
                                            self.colors,
                                            cx,
                                            |v, _, cx| v.retry_workspace(cx),
                                        ))
                                        .child(button(
                                            "open-default",
                                            "Compare current branch",
                                            false,
                                            self.colors,
                                            cx,
                                            |v, _, cx| v.reload(String::new(), String::new(), cx),
                                        ))
                                    })
                                    .child(chooser()),
                            )
                        },
                    )
                },
            )
            .when(show_rows, |s| {
                let row_id = SharedString::from(format!("diff-row-{}", self.document_layout));
                s.child(
                    column()
                        .relative()
                        .overflow_hidden()
                        .min_h_0()
                        .flex_1()
                        .when(self.files.enabled, |pane| {
                            pane.child(workspace_ui::outgoing_rows(&self.scroll, |ix| {
                                self.diff_row(ix, w, cx)
                            }))
                        })
                        .when(
                            !self.files.enabled
                                && matches!(self.pending_reveal, Some(DiffReveal::Note(_))),
                            |pane| pane.child(self.note_positioner(cx)),
                        )
                        .when(!self.files.enabled, |pane| {
                            pane.children(self.source_positioner(cx)).child(
                                list(
                                    self.scroll.clone(),
                                    cx.processor(move |v, ix, w, cx| {
                                        v.request_diff_page(ix, w, cx);
                                        v.diff_row(ix, w, cx)
                                            .when(
                                                !matches!(
                                                    v.rows[ix],
                                                    Row::Draft(_) | Row::Note(..)
                                                ),
                                                |r| {
                                                    let file = v.rows[ix].file();
                                                    r.on_any_mouse_down(
                                                        DiffLocation::header(
                                                            v,
                                                            file,
                                                            v.review.files[file].status,
                                                        )
                                                        .secondary_click(cx),
                                                    )
                                                },
                                            )
                                            .id(match v.rows[ix] {
                                                Row::Header(file) => {
                                                    ElementId::from(("diff-header", file))
                                                }
                                                _ => ElementId::named_usize(row_id.clone(), ix),
                                            })
                                            .debug_selector(|| format!("row-{ix}"))
                                            .into_any_element()
                                    }),
                                )
                                .flex_1()
                                .min_h_0()
                                .w_full(),
                            )
                        })
                        .child(self.diff_overlays(cx)),
                )
            })
            .when(
                skeleton.is_none()
                    && self.incoming.is_none()
                    && !has_draft
                    && (self.attribution(WorkspaceMode::Diff).is_some()
                        || self.review.source_worktree.is_some()),
                |pane| pane.child(self.document_attribution(WorkspaceMode::Diff, toasts, w, cx)),
            )
    }
    // Keep drag events above the moving workspace's input shield and any
    // occluding controls the pointer crosses before the button is released.
    fn sidebar_drag(&self, cx: &Context<Self>) -> Div {
        div()
            .absolute()
            .inset_0()
            .occlude()
            .cursor(CursorStyle::ResizeLeftRight)
            .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, w, cx| {
                if let Some((origin, start)) = v.resize_start {
                    if e.dragging() && v.sidebar_resizable(w.viewport_size().width) {
                        let scale = v.state.zoom.factor();
                        let width = Viewer::clamp_sidebar(
                            (start + e.position.x - origin) / scale,
                            w.viewport_size().width / scale,
                        );
                        v.state.sidebar_width = width.into();
                    } else {
                        v.finish_sidebar_resize();
                    }
                    cx.notify();
                }
            }))
    }
    fn end_drag(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.resize_start.is_some() {
            self.finish_sidebar_resize();
            cx.notify();
        }
    }
    fn sidebar_divider(
        &self,
        layout: &workspace_ui::WorkspaceLayout,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let resize_width = layout.resize_width;
        sidebar_resize_handle(self.colors, self.resize_start.is_some())
            .id("sidebar-resize")
            .debug_selector(|| "Resize sidebar".into())
            .absolute()
            .top_0()
            .left(layout.sidebar_width - self.state.zoom.px(RESIZE_HANDLE))
            .occlude()
            .w(dp(RESIZE_HANDLE))
            .h_full()
            .flex_shrink_0()
            .flex()
            .justify_start()
            .cursor(CursorStyle::ResizeLeftRight)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v, e: &MouseDownEvent, _, cx| {
                    if !v.sidebar_slide.moving() && v.sidebar_slide.is_open() {
                        v.resize_start = Some((e.position.x, resize_width));
                        cx.notify();
                    }
                    cx.stop_propagation()
                }),
            )
    }
    fn review_page(
        &self,
        frame: WorkspaceFrame,
        skeleton: Option<Hsla>,
        toasts: Option<&ToastLayout>,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let z = self.state.zoom;
        // The gutter and the panel's left edge share one eased distance from the window edge.
        let panel_space = z.px(SUPPORT_WIDTH + PANE_GAP) * self.panel_slide.value();
        let panel = panel_space > px(0.);
        let dock = panel && self.dock_panel(w);
        let layout = workspace_ui::WorkspaceLayout::new(
            self,
            w.viewport_size().width,
            if dock { panel_space } else { px(0.) },
        );
        let find_visible = !self.is_loading(LoadTrigger::Repository)
            && (self.find_open || self.find_slide.moving());
        let fade = div()
            .debug_selector(|| "Workspace fade".into())
            .bg(rgb(self.colors.panel));
        frame
            .layers(w, fade, |mode| {
                self.workspace_surface(&layout, mode, skeleton, toasts, w, cx)
            })
            .when(
                !self.files.enabled && skeleton.is_none() && !self.rows.is_empty(),
                |s| {
                    s.child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom(dp(PANE_GAP))
                            .right(layout.gutter_right)
                            .w(dp(PANE_GAP))
                            .debug_selector(|| "Diff gutter".into())
                            .child(scrollbar::diff_gutter(&self.scroll, self.colors, w)),
                    )
                },
            )
            .when(
                layout.sidebar_width > px(0.) && self.sidebar_resizable(w.viewport_size().width),
                |s| s.child(self.sidebar_divider(&layout, cx)),
            )
            .when(find_visible, |s| {
                let right = if self.panel_covers_find(w) {
                    px(0.)
                } else {
                    panel_space
                };
                s.child(
                    self.find_overlay(w, cx)
                        .left(layout.document_left())
                        .right(right + z.px(PANE_GAP))
                        .top(dp(HEADER_HEIGHT))
                        .bottom(dp(PANE_GAP)),
                )
            })
            .when(panel, |s| {
                s.child(self.right_panel(dock, panel_space, w, cx))
            })
    }
    fn right_panel(
        &self,
        dock: bool,
        panel_space: Pixels,
        w: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let zoom = self.state.zoom;
        let panel = column()
            .id("supporting-pane")
            .debug_selector(|| {
                if dock {
                    "Docked panel".into()
                } else {
                    "Overlay panel".into()
                }
            })
            .absolute()
            .top_0()
            .bottom(dp(PANE_GAP))
            .occlude()
            .overflow_hidden()
            .rounded(dp(CARD_RADIUS))
            .bg(rgb(self.colors.surface(Surface::SidePanel)))
            .track_focus(&self.panel_focus)
            // Follow the left edge without resizing the scroll viewport.
            .child(
                self.panel_contents(w, cx)
                    .absolute()
                    .top_0()
                    .left_0()
                    .bottom_0()
                    .w(dp(SUPPORT_WIDTH)),
            );
        if !dock {
            return panel
                .right(panel_space - zoom.px(SUPPORT_WIDTH))
                .w(dp(SUPPORT_WIDTH))
                .shadow(Elevation::Menu.shadows(zoom));
        }

        // The panel vanishes before the gutter crosses the fixed outer margin.
        let gap = zoom.px(PANE_GAP);
        let backdrop = self.colors.panel;
        panel.right(gap).w((panel_space - gap).max(px(0.))).child(
            canvas(
                |_, _, _| (),
                move |bounds, _, w, _| crate::cards::mask_corners(bounds, backdrop, w),
            )
            .absolute()
            .inset_0(),
        )
    }
    fn panel_contents(&self, w: &Window, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let settings = self.panel_content == Page::Settings;
        let (bar_id, scroll, edge) = if settings {
            ("settings-bar", &self.settings_scroll, &self.settings_edge)
        } else {
            ("notes-bar", &self.notes_scroll, &self.notes_edge)
        };
        column()
            .child(
                row()
                    .px_4()
                    .pt_4()
                    .pb_2()
                    .justify_between()
                    .child(div().typography(Typography::TitleLarge).child(if settings {
                        "Settings"
                    } else {
                        "Review notes"
                    }))
                    .child(icon_button(
                        "close-panel",
                        "Close",
                        Symbol::Close,
                        false,
                        p,
                        cx,
                        |v, w, cx| v.close_panel(w, cx),
                    )),
            )
            .child(
                column()
                    .relative()
                    .min_h_0()
                    .flex_1()
                    .child(if settings {
                        self.settings(w, cx)
                    } else {
                        self.notes(cx)
                    })
                    .child(
                        scroll_separator(edge, scroll.clone(), p.sidebar_border, p.border_width)
                            .top_0(),
                    )
                    .child(TrackStyle::RoundedBottom(CARD_RADIUS).scrollbar(bar_id, scroll, p)),
            )
    }
    fn header_paths(&self, fi: usize, w: &Window) -> Div {
        let file = &self.review.files[fi];
        let role = Typography::BodyCompact;
        let line_height = role.style().line_height;
        let path = |path: &std::path::Path, selector: &'static str| {
            self.fitted_label(&path.to_string_lossy(), role, self.colors.dim, w)
                .max_w_full()
                .h(dp(line_height))
                .debug_selector(move || format!("{selector}-{fi}"))
        };
        let paths = row().flex_1().min_w_0().pr_2();
        if file.status == 'R' {
            paths
                .max_h(dp(2. * line_height))
                .overflow_hidden()
                .flex_wrap()
                .gap_x(dp(4.))
                .child(path(&file.before, "old-path"))
                .child(
                    row()
                        .min_w_0()
                        .max_w_full()
                        .gap(dp(4.))
                        .child(
                            Symbol::Moved
                                .icon(self.colors.dim)
                                .debug_selector(move || format!("rename-arrow-{fi}")),
                        )
                        .child(path(&file.path, "new-path")),
                )
        } else {
            let directory = file.path.parent().filter(|dir| !dir.as_os_str().is_empty());
            paths.when_some(directory, |row, dir| row.child(path(dir, "directory-path")))
        }
    }

    // GPUI retains focus and pending mouse presses by element ID. Headers
    // survive layout changes, but a press belongs to the original document.
    fn header_control(
        &self,
        location: Location,
        button: Stateful<Div>,
        cx: &Context<Self>,
        action: impl Fn(&mut Viewer, &mut Window, &mut Context<Viewer>) + 'static,
    ) -> Stateful<Div> {
        let document = self.document_target(match location {
            Location::Diff(_) => WorkspaceMode::Diff,
            Location::Tab(_) => WorkspaceMode::File,
        });
        let target = (document, location);
        button
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v, _, _, _| {
                    v.header_press = Some(target);
                }),
            )
            .on_click(cx.listener(move |v, event: &ClickEvent, w, cx| {
                cx.stop_propagation();
                if matches!(event, ClickEvent::Mouse(_)) && v.header_press.take() != Some(target) {
                    return;
                }
                let valid = match location {
                    Location::Diff(file) => document.file(v, file).is_some(),
                    Location::Tab(_) => document.current(v),
                };
                if valid {
                    action(v, w, cx);
                    cx.notify();
                }
            }))
    }

    fn copy_file_path(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(
            path.to_string_lossy().into_owned(),
        ));
        self.path_success("File path copied", path, cx);
    }

    fn diff_header_identity(&self, fi: usize, w: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let f = &self.review.files[fi];
        let p = self.colors;
        let title = self
            .fitted_label(f.name(), Typography::LabelLarge, p.text, w)
            .id(("file-name", fi))
            .debug_selector(|| format!("file-name-{fi}"));
        let chevron = if self.collapsed.contains(&fi) {
            Symbol::Disclosure
        } else {
            Symbol::Next
        };
        let identity = row()
            .h_full()
            .pl_3()
            .pr_2()
            .gap_2()
            .min_w_0()
            .max_w(relative(0.65))
            .child(chevron.icon(p.dim))
            .child(crate::file_icons::icon(f, p.dark, 16.))
            .child(title)
            .when_some(file_badge(f.status, p, 16), |r, badge| {
                r.child(
                    badge
                        .with_tooltip(("file-status", fi))
                        .debug_selector(|| format!("file-status-{fi}")),
                )
            });
        let toggle = row()
            .id(("file-identity", fi))
            .h_full()
            .flex_1()
            .min_w_0()
            .cursor_pointer()
            .hover_tooltip(f.path.display().to_string())
            .child(identity)
            .child(self.header_paths(fi, w));
        self.header_control(Location::Diff(fi), toggle, cx, move |v, _, _| {
            v.toggle_file(fi)
        })
    }

    pub(crate) fn file_header(&self, fi: usize, w: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let f = &self.review.files[fi];
        let p = self.colors;
        let base = div().flex().w_full().min_w_0();
        let closed = self.collapsed.contains(&fi);
        base.h(dp(HEADER_HEIGHT))
            .overflow_hidden()
            .id(("card-title", fi))
            .capture_any_mouse_down(DiffLocation::header(self, fi, f.status).secondary_click(cx))
            .debug_selector(|| format!("card-title-{fi}"))
            .bg(rgb(p.surface(Surface::Header)))
            .rounded_t(dp(CARD_RADIUS))
            .when(closed, |s| s.rounded_b(dp(CARD_RADIUS)))
            .child(
                row()
                    .id(("header", self.mounted_revision))
                    .w_full()
                    .min_w_0()
                    .h_full()
                    .pr_1()
                    .child(self.diff_header_identity(fi, w, cx))
                    .child(self.diff_header_actions(fi, cx)),
            )
    }

    fn diff_header_actions(&self, fi: usize, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let location = Location::Diff(fi);
        let closed = self.collapsed.contains(&fi);
        row()
            .gap_2()
            .flex_shrink_0()
            .child(self.list_button(self.review_checkbox(fi, cx)))
            .when_some(self.previews.pair(fi).filter(|_| !closed), |r, pair| {
                if pair.svg() && !self.review.files[fi].binary {
                    r.child(self.svg_toggle(fi, cx))
                } else {
                    self.playback_button(r, location, pair, cx)
                }
            })
            .child(
                self.header_control(
                    location,
                    icon_control(("add-file-note", fi), "Add note", Symbol::AddNote, false, p)
                        .debug_selector(move || format!("add-file-note-{fi}")),
                    cx,
                    move |v, w, cx| v.begin_file_note(fi, w, cx),
                )
                .map(|button| self.list_button(button)),
            )
            .when(!self.review.files[fi].is_deleted(), |r| {
                r.child(
                    self.editor_button(("open", fi), location, cx, move |v, cx| {
                        v.open_file(fi, cx)
                    })
                    .debug_selector(move || format!("open-file-{fi}"))
                    .map(|button| self.list_button(button)),
                )
            })
    }

    fn editor_button(
        &self,
        id: impl Into<ElementId>,
        location: Location,
        cx: &Context<Self>,
        open: impl Fn(&mut Viewer, &mut Context<Viewer>) + 'static,
    ) -> Stateful<Div> {
        let button = icon_control(
            id,
            format!("Open in {}", self.state.editor),
            Symbol::Open,
            false,
            self.colors,
        );
        self.header_control(location, button, cx, move |v, _, cx| open(v, cx))
    }

    fn review_checkbox(&self, file: usize, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.colors;
        let checked = self.reviewed.contains(&file);
        let tip = if checked {
            "Mark as unreviewed"
        } else {
            "Mark as reviewed"
        };
        let id = ("review-file", file);
        let button = control(id, false, p)
            .size(dp(32.))
            .debug_selector(move || format!("review-file-{file}"))
            .hover_tooltip(tip)
            .child(
                row()
                    .debug_selector(move || format!("review-box-{file}"))
                    .size(dp(16.))
                    .justify_center()
                    .rounded(dp(4.))
                    .border(dp(1.5))
                    .border_color(rgb(if checked {
                        p.accent_outline(p.surface(Surface::Header))
                            .unwrap_or(p.accent_fill)
                    } else {
                        p.dim
                    }))
                    .when(checked, |s| {
                        s.bg(rgb(p.accent_fill)).child(animated_tick(
                            p.on_accent,
                            12,
                            self.check_started.get(&file).copied(),
                        ))
                    }),
            );
        self.header_control(Location::Diff(file), button, cx, move |v, _, cx| {
            if v.reviewed.contains(&file) == checked {
                v.toggle_reviewed(file, cx);
            }
        })
    }

    pub(crate) fn diff_row(&self, ix: usize, w: &Window, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let r = self.rows[ix];
        let fi = r.file();
        let f = &self.review.files[fi];
        let base = div().flex().w_full().min_w_0();
        match r {
            Row::Header(_) => div()
                .w_full()
                .when(self.collapsed.contains(&fi), |r| {
                    r.pb(dp(gap_after(ix + 1, self.rows.len())))
                })
                .child(self.file_header(fi, w, cx)),
            Row::Image(_) => self.image_comparison(fi, cx),
            Row::Gap(_, id) => {
                use crate::git::RevealFrom;
                let gap = &self
                    .projection(fi)
                    .map_or(f.gaps.as_slice(), |diff| &diff.gaps)[id];
                let document = self.document_target(WorkspaceMode::Diff);
                let remaining = gap.hidden.len();
                let count = gap.expansion_count();
                let reveal_all = count == remaining;
                let action = |from: RevealFrom| {
                    let (direction, symbol) = match from {
                        RevealFrom::Above => ("below", Symbol::FoldDown),
                        RevealFrom::Below => ("above", Symbol::FoldUp),
                    };
                    let tip = format!("Reveal {count} lines {direction}");
                    icon_button(
                        (direction, ix),
                        tip,
                        symbol,
                        false,
                        p,
                        cx,
                        move |v, _, cx| {
                            if document.file(v, fi).is_some() && v.rows.get(ix) == Some(&r) {
                                v.expand_gap(fi, id, from, cx);
                            }
                        },
                    )
                    .map(|button| self.list_button(button))
                };
                row()
                    .w_full()
                    .gap_1()
                    .px(dp(DIFF_BAND_SIDE_PADDING))
                    .py(dp(DIFF_BAND_PADDING))
                    .bg(rgb(p.gap_surface()))
                    .when(reveal_all, |r| r.child(action(gap.direction)))
                    .when(!reveal_all && (gap.has_previous || !gap.has_next), |r| {
                        r.child(action(RevealFrom::Above))
                    })
                    .when(!reveal_all && gap.has_next, |r| {
                        r.child(action(RevealFrom::Below))
                    })
                    .child(label(format!("{remaining} hidden lines"), p.dim))
            }
            Row::Info(_) => base.bg(rgb(p.bg)).px_3().py_2().child(label(
                if f.binary {
                    "Binary file"
                } else if f.status == 'R' {
                    "File renamed"
                } else if f.whole() && !f.lines.is_empty() {
                    "Only whitespace changes"
                } else if f.whole() {
                    "Empty file"
                } else {
                    "File metadata changed"
                },
                p.dim,
            )),
            Row::Note(_, i) => self.annotation_block(ix, i, cx),
            Row::Draft(_) => self
                .annotation_row(
                    self.draft
                        .as_ref()
                        .is_some_and(|(_, n)| self.split_note(fi, n)),
                )
                .h(self.draft_height
                    + self
                        .state
                        .zoom
                        .px(FLOATING_INSET + self.note_bottom_inset(ix))),
            Row::End(_) => {
                let (height, background) = match self.rows[..ix].last() {
                    Some(Row::Gap(file, _)) if *file == fi => {
                        (DIFF_BAND_SIDE_PADDING - DIFF_BAND_PADDING, p.gap_surface())
                    }
                    _ => (CARD_BOTTOM, p.bg),
                };
                div()
                    .w_full()
                    .pb(dp(gap_after(ix + 1, self.rows.len())))
                    .child(div().w_full().h(dp(height)).bg(rgb(background)))
            }
            Row::Code(_, a, b) => {
                if let Some(i) = a.or(b)
                    && f.lines[i].kind == Kind::Hunk
                {
                    return base
                        .bg(rgb(p.surface(Surface::HUNK_LABEL)))
                        .px_3()
                        .py_1()
                        .child(
                            label(f.lines[i].text.clone(), p.dim)
                                .typography(Typography::Code)
                                .font_family(self.state.code_font.clone()),
                        );
                }
                if self.state.split && !f.whole() {
                    base.child(
                        self.cell(WorkspaceMode::Diff, fi, (a, b), Side::Base, true, cx)
                            .id(("base-cell", ix))
                            .debug_selector(|| format!("left-{ix}")),
                    )
                    .child(
                        self.cell(WorkspaceMode::Diff, fi, (a, b), Side::Source, true, cx)
                            .id(("source-cell", ix))
                            .debug_selector(|| format!("right-{ix}")),
                    )
                } else {
                    let cells = if self.projection(fi).is_some() {
                        (a, b)
                    } else {
                        let i = a.unwrap();
                        (f.lines[i].old.map(|_| i), f.lines[i].new.map(|_| i))
                    };
                    let side = if cells.1.is_some() {
                        Side::Source
                    } else {
                        Side::Base
                    };
                    base.child(self.cell(WorkspaceMode::Diff, fi, cells, side, false, cx))
                }
            }
        }
    }
    fn cell(
        &self,
        mode: WorkspaceMode,
        fi: usize,
        cells: crate::whitespace::Cells,
        side: Side,
        split: bool,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.colors;
        let files = mode == WorkspaceMode::File;
        let active = mode == self.mode();
        let document = self.document_target(mode);
        let f = match mode {
            WorkspaceMode::File => self.files.text().expect("loaded tab"),
            WorkspaceMode::Diff => &self.review.files[fi],
        };
        let base = div()
            .flex()
            .w(relative(if split { 0.5 } else { 1. }))
            .flex_shrink_0()
            .min_w_0()
            .overflow_hidden()
            .min_h(dp(22.))
            .py(dp(2.))
            .pr(dp(if files { 8. } else { 6. }))
            .when(split && side == Side::Source, |s| {
                s.border_l(p.border_width)
                    .border_color(rgb(p.comparison_divider()))
            });
        let li = match side {
            Side::Base => cells.0,
            Side::Source => cells.1,
        };
        let Some(li) = li else {
            return base
                .on_any_mouse_down(
                    DiffLocation {
                        document,
                        file: fi,
                        side,
                        cells,
                    }
                    .secondary_click(cx),
                )
                .bg(rgb(p.bg));
        };
        let pos = Pos {
            file: fi,
            side,
            line: li,
            byte: 0,
        };
        let line = &f.lines[li];
        let kind = (!files)
            .then(|| self.projection(fi))
            .flatten()
            .map_or(line.kind, |diff| {
                if diff.material(side, li) {
                    match side {
                        Side::Base => Kind::Delete,
                        Side::Source => Kind::Add,
                    }
                } else {
                    Kind::Context
                }
            });
        let number = |n: Option<usize>| n.map(|n| n.to_string()).unwrap_or_default();
        let gutter = |n: Option<usize>, gutter_side: Side| {
            label(number(n), p.code_dim)
                .when_some(n, |g, line| {
                    g.debug_selector(move || format!("gutter-{fi}-{}-{line}", gutter_side.label()))
                        .on_any_mouse_down(
                            DiffLocation {
                                document,
                                file: fi,
                                side: gutter_side,
                                cells,
                            }
                            .secondary_click(cx),
                        )
                })
                .w(dp(34.))
                .flex_shrink_0()
                .text_right()
                .pr_1()
                .typography(Typography::LineNumber)
                .id((gutter_side.label(), li))
                .on_click(cx.listener(move |v, event: &ClickEvent, _, cx| {
                    if event.standard_click()
                        && !event.modifiers().platform
                        && !event.modifiers().control
                        && event.click_count() == 1
                        && let Some(line) = n
                        && let Some(file) = document.file(v, fi)
                        && let Some(index) = match gutter_side {
                            Side::Source => cells.1,
                            Side::Base => cells.0,
                        }
                        && file.lines.get(index).and_then(|l| gutter_side.number(l)) == Some(line)
                    {
                        v.clear_occurrences(cx);
                        v.blame_line(fi, gutter_side, line, cx);
                    }
                }))
        };
        // Unified context lines represent both sides; split cells represent just one.
        let represented_side = if split || line.old.is_none() || line.new.is_none() {
            Some(side)
        } else {
            None
        };
        let mut marks = if files {
            Vec::new()
        } else {
            self.note_index.ranges(fi, li, represented_side)
        };
        if !files
            && let Some(crate::annotations::Anchor::Lines(file, first, last)) = self.inline_draft
            && file == fi
            && let Some((None, n)) = &self.draft
            && represented_side.is_none_or(|side| side == n.side)
            && let Some(range) = crate::annotations::note_bytes(n, first..=last, li, line)
        {
            marks.push(range);
        }
        let note = !marks.is_empty();
        let (saved, hits, selected_hit) = self.row_highlights(mode);
        let selection = (saved.whole == Some(fi))
            .then_some(0..line.text.len())
            .or_else(|| {
                saved.range.and_then(|(a, b)| {
                    if a.file != fi || represented_side.is_some_and(|cell| cell != a.side) {
                        return None;
                    }
                    let (a, b) = if (a.line, a.byte) <= (b.line, b.byte) {
                        (a, b)
                    } else {
                        (b, a)
                    };
                    (a.line <= li && li <= b.line).then_some({
                        (if li == a.line { a.byte } else { 0 })..(if li == b.line {
                            b.byte.min(line.text.len())
                        } else {
                            line.text.len()
                        })
                    })
                })
            });
        let matches: Vec<_> = hits
            .on_line(fi, li)
            .filter_map(|(i, h)| Some((h.bytes(li, line, represented_side)?, i == selected_hit)))
            .collect();
        let link = active
            .then(|| self.definition_underline(fi, li, side))
            .flatten();
        let tokens = if files {
            self.syntax.file_tokens(&self.files, li)
        } else {
            self.syntax.tokens(fi, side, line)
        };
        let empty_selected =
            line.text.is_empty() && selection.is_some() && saved.range.is_some_and(|(a, b)| a != b);
        let text = StyledText::new(line.text.clone()).with_highlights(styles(
            line,
            tokens,
            p,
            selection,
            &matches,
            &marks,
            CodeDecorations {
                occurrences: if active {
                    self.occurrences_on_line(pos, represented_side)
                } else {
                    &[]
                },
                link: link.as_ref(),
                deprecated: self.deprecated_on_line(mode, fi, side, line),
            },
        ));
        let layout = text.layout().clone();
        let drag = layout.clone();
        let click_layout = layout.clone();
        let bg = if f.whole() {
            p.bg
        } else {
            match kind {
                Kind::Add => p.addition().background,
                Kind::Delete => p.deletion().background,
                _ => p.bg,
            }
        };
        let base = base
            .on_any_mouse_down(
                DiffLocation {
                    document,
                    file: fi,
                    side,
                    cells,
                }
                .secondary_click_at(Some(layout.clone()), cx),
            )
            .bg(rgb(bg))
            .cursor(CursorStyle::IBeam)
            .when(link.is_some(), |s| s.cursor_pointer())
            .text_color(rgb(p.code_text))
            .font_family(self.state.code_font.clone())
            .typography(Typography::Code)
            .when(!files && !split && !f.whole(), |r| {
                r.child(gutter(cells.0.and_then(|i| f.lines[i].old), Side::Base))
                    .child(gutter(cells.1.and_then(|i| f.lines[i].new), Side::Source))
            })
            .when(files || split || f.whole(), |r| {
                r.child(gutter(side.number(line), side))
            })
            .when(!files && self.state.show_line_signs, |r| {
                let (mark, color) = match kind {
                    Kind::Add => ("+", p.addition().ink),
                    Kind::Delete => ("−", p.deletion().ink),
                    _ => ("", p.dim),
                };
                r.child(
                    label(mark, color)
                        .id(("line-sign", li))
                        .debug_selector(move || format!("sign-{fi}-{li}-{}", side.label()))
                        .w(dp(12.))
                        .flex_shrink_0()
                        .typography(Typography::Code),
                )
            })
            .child(
                div()
                    .w(dp(14.))
                    .flex_shrink_0()
                    .when(note, |s| s.child(Symbol::Annotation.icon(p.accent))),
            );
        let content = div()
            .flex_1()
            .min_w_0()
            .whitespace_normal()
            .when(empty_selected, |s| {
                s.relative().child(
                    div()
                        .absolute()
                        .w(dp(7.))
                        .h(dp(Typography::Code.style().line_height))
                        .bg(rgb(p.text_selection())),
                )
            });
        if !active {
            return base.child(content.child(text));
        }
        base.child(
            content
                .on_children_prepainted({
                    let cells = self.code_surface.cells.clone();
                    let endpoint = self.selection_point.clone();
                    let line_len = line.text.len();
                    let selected = self.selection.map(|(_, b)| b).filter(|b| {
                        b.file == fi && b.line == li && represented_side.is_none_or(|s| s == b.side)
                    });
                    let geometry = self
                        .center_match
                        .as_ref()
                        .filter(|g| {
                            g.jump.as_ref().is_none_or(|(s, _)| {
                                represented_side.is_none_or(|side| side == *s)
                                    && self.is_jump_cell(g.row, Pos { side: *s, ..pos })
                            })
                        })
                        .cloned();
                    let active = self
                        .hits
                        .get(self.hit)
                        .filter(|h| {
                            h.file == fi
                                && (h.first == li || h.last == li)
                                && (h.side == side
                                    || represented_side.is_none()
                                    || h.shared && side == Side::Source)
                        })
                        .cloned();
                    let layout = layout.clone();
                    move |_, _, _| {
                        cells.borrow_mut().push(selection_scroll::CodeCell {
                            file: fi,
                            line: li,
                            represented_side,
                            split,
                            layout: layout.clone(),
                        });
                        if let Some(b) = selected {
                            endpoint.set(layout.position_for_index(b.byte.min(line_len)));
                        }
                        if let Some(g) = &geometry
                            && let Some((_, range)) = &g.jump
                        {
                            g.start.set(layout.position_for_index(range.start));
                            g.bottom.set(
                                layout
                                    .position_for_index(range.end)
                                    .map(|p| p.y + layout.line_height()),
                            );
                        } else if let (Some(g), Some(h)) = (&geometry, &active)
                            && g.jump.is_none()
                        {
                            if h.first == li {
                                g.start.set(layout.position_for_index(h.start));
                            }
                            if h.last == li {
                                g.bottom.set(
                                    layout
                                        .position_for_index(h.end)
                                        .map(|p| p.y + layout.line_height()),
                                );
                            }
                        }
                    }
                })
                .id(SharedString::from(format!(
                    "code-{fi}-{li}-{}",
                    side.label()
                )))
                .debug_selector(|| format!("code-{fi}-{li}-{}", side.label()))
                .on_click(cx.listener(move |v, event: &ClickEvent, _, cx| {
                    if !event.modifiers().platform
                        && event.standard_click()
                        && event.click_count() == 1
                        && v.selection.is_some_and(|(a, b)| a == b)
                        && let Some(n) = document.line(v, pos).and_then(|line| side.number(line))
                    {
                        let word = v.code_word_at(document, pos, &click_layout, event.position());
                        v.highlight_word(word, cx);
                        v.blame_line(fi, side, n, cx);
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |v, e: &MouseDownEvent, w, cx| {
                        let Some(line) = document.line(v, pos) else {
                            return;
                        };
                        if e.modifiers.platform {
                            cx.stop_propagation();
                            w.prevent_default();
                            v.clear_occurrences(cx);
                            v.hover_code(
                                CodePointer {
                                    document,
                                    pos,
                                    point: e.position,
                                    command: true,
                                    click: true,
                                },
                                &layout,
                                w,
                                cx,
                            );
                            return;
                        }
                        if e.modifiers.control {
                            return;
                        }
                        let unit = SelectionUnit::from_clicks(e.click_count);
                        let hit = unit.hit(&layout, e.position, line);
                        if e.click_count > 1 {
                            v.clear_occurrences(cx);
                        }
                        v.cancel_definition();
                        v.dismiss_hover(cx);
                        let start = Pos {
                            byte: hit.start,
                            ..pos
                        };
                        let gesture = SelectionDrag {
                            unit,
                            start,
                            end_byte: hit.end,
                        };
                        v.selected_diff = None;
                        if unit == SelectionUnit::Revision {
                            v.selection_drag = None;
                            v.selection = v
                                .code_file(fi)
                                .and_then(|f| crate::selection::revision_range(&f.lines, start));
                        } else {
                            v.selection_drag = Some(gesture);
                            v.selection = Some(gesture.selection_to(start, hit.end));
                        }
                        w.focus(&v.focus);
                        cx.notify()
                    }),
                )
                .on_mouse_move(cx.listener(move |v, e: &MouseMoveEvent, w, cx| {
                    if e.pressed_button.is_none() {
                        v.hover_code(
                            CodePointer {
                                document,
                                pos,
                                point: e.position,
                                command: e.modifiers.platform,
                                click: false,
                            },
                            &drag,
                            w,
                            cx,
                        );
                    }
                }))
                .child(text),
        )
    }
    // The root paints after Settings, so the trigger and scroll clip are from this frame.
    fn color_options(&self, setting: ColorSetting, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let picker = &self.color_pickers[setting as usize];
        let current = self.preview_colors()[setting];
        let preview = |choice| self.color_preview(setting, choice);
        let custom = match current {
            ColorChoice::Theme => self.state.remembered_colors[setting],
            _ => current,
        };
        let choices = [ColorChoice::Theme, ColorChoice::Custom(preview(custom))];
        settings_options().children(choices.into_iter().enumerate().map(|(i, choice)| {
            let name = choice.label();
            let selected = current.label() == name;
            let swatch = div()
                .size(dp(16.))
                .rounded_full()
                .border(p.border_width)
                .border_color(rgb(p.sidebar_border))
                .bg(rgb(preview(choice)));
            let option = choice_row(
                (setting.title(), i),
                name,
                picker
                    .motion
                    .frame(name, selected, cx.background_executor().now()),
                swatch,
                (i, choices.len()),
                p,
            )
            .debug_selector(|| format!("{} {name}", setting.title()))
            .on_click(cx.listener(move |v, _, w, cx| {
                if matches!(choice, ColorChoice::Custom(_)) {
                    v.toggle_swatches(setting, w, cx);
                } else {
                    v.select_color(setting, choice, w, cx);
                }
            }));
            if matches!(choice, ColorChoice::Custom(_)) {
                let anchor = picker.bounds.clone();
                div()
                    .w_full()
                    .flex_shrink_0()
                    .child(
                        option
                            .track_focus(&picker.focus)
                            .child(self.reveal_focus(&picker.focus, &self.settings_scroll)),
                    )
                    .on_children_prepainted(move |bounds, w, _| {
                        let clip = w.content_mask().bounds;
                        anchor.set(
                            bounds
                                .first()
                                .map(|b| b.intersect(&clip))
                                .filter(|b| b.size.width > px(0.) && b.size.height > px(0.)),
                        );
                    })
                    .into_any_element()
            } else {
                self.scroll_button(option, &self.settings_scroll)
                    .into_any_element()
            }
        }))
    }
    fn settings(&self, w: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.colors;
        let group = |title, content: Div| {
            column()
                .w_full()
                .flex_shrink_0()
                .gap_2()
                .child(label(title, p.dim).typography(Typography::LabelMedium))
                .child(content)
        };
        let preview_family = self
            .hovered_font
            .or_else(|| {
                self.font_focus
                    .handles
                    .iter()
                    .position(|handle| handle.is_focused(w))
                    .map(|i| self.code_fonts[i])
            })
            .unwrap_or(self.state.code_font.as_str());
        let sample = column()
            .id("font-preview")
            .debug_selector(|| "Font preview".into())
            .w_full()
            .flex_shrink_0()
            .px_3()
            .py_2()
            .justify_center()
            .overflow_hidden()
            .rounded(dp(16.))
            .bg(rgb(p.bg))
            .font_family(preview_family.to_owned())
            .text_color(rgb(p.code_text))
            .typography(Typography::Code)
            .children(crate::syntax::FONT_SAMPLE.iter().map(|line| {
                div()
                    .min_h(dp(Typography::Code.style().line_height))
                    .whitespace_normal()
                    .child(StyledText::new(line.text.clone()).with_highlights(styles(
                        line,
                        &line.tokens,
                        p,
                        None,
                        &[],
                        &[],
                        CodeDecorations::default(),
                    )))
            }));
        let now = cx.background_executor().now();
        let bind_font = self.font_focus.bind(w, self);
        let font_rows = self.code_fonts.iter().enumerate().map(|(i, &family)| {
            choice_row(
                family,
                family,
                self.choices
                    .frame(family, self.state.code_font == family, now),
                div(),
                (i, self.code_fonts.len()),
                p,
            )
            .map(|row| bind_font(row, i, self.state.code_font == family))
            .on_hover(cx.listener(move |v, over, _, cx| {
                if *over {
                    v.hovered_font = Some(family);
                } else if v.hovered_font == Some(family) {
                    v.hovered_font = None;
                }
                cx.notify();
            }))
            .on_click(cx.listener(move |v, _, _, cx| v.select_font(family, cx)))
        });
        let bind_theme = self.theme_focus.bind(w, self);
        let system_dark = ThemeMode::from(w.appearance()).is_dark();
        let theme_rows = THEMES.iter().enumerate().map(|(i, &name)| {
            let c = Palette::new(name, system_dark);
            let swatch = row()
                .gap_1()
                .px_2()
                .h(dp(24.))
                .rounded_full()
                .bg(rgb(c.bg))
                .font_family(self.state.code_font.clone())
                .child(label("fn", c.token(3)).typography(Typography::Code))
                .child(label("()", c.token(5)).typography(Typography::Code));
            choice_row(
                ("theme", i),
                name,
                self.choices.frame(name, self.state.theme == name, now),
                swatch,
                (i, THEMES.len()),
                p,
            )
            .map(|row| bind_theme(row, i, self.state.theme == name))
            .on_click(cx.listener(move |v, _, w, cx| {
                v.choices
                    .select_at(&v.state.theme, name, cx.background_executor().now());
                v.state.theme = name.into();
                v.set_theme(w, cx);
                v.save();
            }))
        });
        let bind_editor = self.editor_focus.bind(w, self);
        let editor_rows = EDITORS.into_iter().enumerate().map(|(i, (name, asset))| {
            let logo = svg()
                .path(asset)
                .size(dp(14.))
                .text_color(rgb(if name == "VS Code" { 0x168bc7 } else { p.text }));
            choice_row(
                name,
                name,
                self.choices.frame(name, self.state.editor == name, now),
                logo,
                (i, EDITORS.len()),
                p,
            )
            .map(|row| bind_editor(row, i, self.state.editor == name))
            .on_click(cx.listener(move |v, _, _, cx| {
                v.choices
                    .select_at(&v.state.editor, name, cx.background_executor().now());
                v.state.editor = name.into();
                v.save();
                cx.notify();
            }))
        });
        let faces = InterfaceFont::ALL;
        let bind_face = self.face_focus.bind(w, self);
        let face_rows = faces.into_iter().enumerate().map(|(i, face)| {
            choice_row(
                face.label(),
                face.label(),
                self.choices
                    .frame(face.label(), self.state.interface_font == face, now),
                label(
                    "Aa",
                    if self.state.interface_font == face {
                        p.tint_pressed_ink
                    } else {
                        p.dim
                    },
                )
                .font_family(face.family()),
                (i, faces.len()),
                p,
            )
            .map(|row| bind_face(row, i, self.state.interface_font == face))
            .on_click(cx.listener(move |v, _, _, cx| v.select_interface_font(face, cx)))
        });
        let display_switch =
            |id: &'static str, content: Div, slide: &crate::motion::SwitchMotion, position| {
                let (top, bottom) = option_corners(position, 0.);
                row()
                    .id(id)
                    .w_full()
                    .min_h(dp(44.))
                    .px_3()
                    .gap_2()
                    .rounded_t(top)
                    .rounded_b(bottom)
                    .bg(rgb(p.panel))
                    .focusable()
                    .tab_stop(true)
                    .cursor_pointer()
                    .border(p.border_width)
                    .border_color(transparent_black())
                    .map(focus_border(p))
                    .child(content.typography(Typography::BodySmall).min_w_0().flex_1())
                    .child(animated_switch(slide.value_at(now), p))
            };
        let layouts = self.diff_layout_selector(w, cx);
        let whitespace = display_switch(
            "show-whitespace",
            label("Show whitespace changes", p.text),
            &self.whitespace_slide,
            (1, 5),
        )
        .debug_selector(|| "Show whitespace changes".into())
        .on_click(cx.listener(|v, _, _, cx| v.toggle_whitespace(cx)));
        let diff_signs = display_switch(
            "show-line-signs",
            label("Show +/− beside line numbers", p.text),
            &self.signs_slide,
            (2, 5),
        )
        .debug_selector(|| "Show line signs".into())
        .on_click(cx.listener(|v, _, _, cx| {
            v.state.show_line_signs = !v.state.show_line_signs;
            v.signs_slide
                .set_at(v.state.show_line_signs, cx.background_executor().now());
            v.rebuild();
            v.save();
            cx.notify();
        }));
        let folder_counts = display_switch(
            "show-folder-line-counts",
            label("Show folder line counts", p.text),
            &self.folder_counts_slide,
            (3, 5),
        )
        .debug_selector(|| "Show folder line counts".into())
        .on_click(cx.listener(|v, _, _, cx| {
            v.state.show_folder_line_counts = !v.state.show_folder_line_counts;
            v.folder_counts_slide.set_at(
                v.state.show_folder_line_counts,
                cx.background_executor().now(),
            );
            v.save();
            cx.notify();
        }));
        let definitions = display_switch(
            "always-open-definitions-in-file-view",
            column()
                .py_2()
                .child(
                    label("Always open definitions in file view", p.text)
                        .typography(Typography::BodySmall),
                )
                .child(
                    label(
                        "When off, definitions in the same file open in the diff.",
                        p.dim,
                    )
                    .typography(Typography::BodySmall)
                    .whitespace_normal(),
                ),
            &self.definitions_slide,
            (4, 5),
        )
        .debug_selector(|| "Always open definitions in file view".into())
        .on_click(cx.listener(|v, _, _, cx| {
            let enabled = !v.state.always_open_definitions_in_file_view;
            v.state.always_open_definitions_in_file_view = enabled;
            v.definitions_slide
                .set_at(enabled, cx.background_executor().now());
            v.save();
            cx.notify();
        }));
        let recent_tabs = display_switch(
            "cycle-recent-tabs",
            label("Cycle tabs in recently viewed order", p.text),
            &self.recent_tabs_slide,
            (0, 1),
        )
        .debug_selector(|| "Cycle tabs in recently viewed order".into())
        .on_click(cx.listener(|v, _, _, cx| {
            v.finish_tab_cycle(cx);
            v.state.cycle_recent_tabs = !v.state.cycle_recent_tabs;
            v.recent_tabs_slide
                .set_at(v.state.cycle_recent_tabs, cx.background_executor().now());
            v.save();
            cx.notify();
        }));
        let kinds = store::Animation::ALL;
        let animations = kinds.into_iter().enumerate().map(|(i, kind)| {
            let title = kind.label();
            display_switch(
                title,
                label(title, p.text),
                &self.animation_switches[i],
                (i, kinds.len()),
            )
            .debug_selector(move || title.into())
            .on_click(cx.listener(move |v, _, _, cx| v.toggle_animation(kind, cx)))
        });
        let (repo_label, action) = if self.state.repo.as_os_str().is_empty() {
            let placeholder = "No repository selected";
            (
                label(placeholder, p.dim)
                    .id("repository-path")
                    .debug_selector(move || placeholder.into()),
                "Choose",
            )
        } else {
            let path = self.state.repo.display().to_string();
            (
                label(path.clone(), p.text)
                    .id("repository-path")
                    .hover_tooltip(path),
                "Change",
            )
        };
        let repo = row()
            .id("repository-row")
            .debug_selector(|| "Repository row".into())
            .min_w_0()
            .gap_2()
            .pl_3()
            .pr_1()
            .py_1()
            .rounded(dp(20.))
            .bg(rgb(p.panel))
            .child(repo_label.min_w_0().flex_1().truncate())
            .child(self.scroll_button(
                button("pick", action, false, p, cx, |v, _, cx| v.pick_repo(cx)),
                &self.settings_scroll,
            ));
        let content = column()
            .debug_selector(|| "Settings content".into())
            .flex_shrink_0()
            .px_4()
            .pb_4()
            .gap_4()
            .children(
                self.integration
                    .as_ref()
                    .and_then(|i| i.ui.settings_header(p, cx)),
            )
            .children(self.launcher_row(p, cx))
            .when_some(self.integration.as_ref(), |s, i| {
                let (title, content) = i.ui.settings(p, cx);
                s.child(group(title, content))
            })
            .child(group("Repository", column().child(repo)))
            .child(group(
                "Open files in",
                settings_options().children(editor_rows),
            ))
            .child(group(
                "Diff display",
                settings_options()
                    .child(layouts)
                    .child(self.scroll_button(whitespace, &self.settings_scroll))
                    .child(self.scroll_button(diff_signs, &self.settings_scroll))
                    .child(self.scroll_button(folder_counts, &self.settings_scroll))
                    .child(self.scroll_button(definitions, &self.settings_scroll)),
            ))
            .child(group(
                "Tabs",
                settings_options().child(self.scroll_button(recent_tabs, &self.settings_scroll)),
            ))
            .child(group(
                "Language servers",
                self.language_server_settings(w, cx),
            ))
            .child(group(
                "Animations",
                settings_options().children(
                    animations.map(|button| self.scroll_button(button, &self.settings_scroll)),
                ),
            ))
            .child(group(
                "Interface font",
                settings_options().children(face_rows),
            ))
            .child(group(
                "Code font",
                column()
                    .gap_2()
                    .child(sample)
                    .child(settings_options().children(font_rows)),
            ))
            .child(group("Code theme", settings_options().children(theme_rows)))
            .children(
                [ColorSetting::Accent, ColorSetting::Background]
                    .map(|setting| group(setting.title(), self.color_options(setting, cx))),
            );
        column()
            .id("settings-page")
            .track_scroll(&self.settings_scroll)
            .debug_selector(|| "Settings options".into())
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(content)
    }
    pub(crate) fn composer(
        &self,
        n: &Note,
        available: Pixels,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.colors.for_dialog();
        let zoom = self.state.zoom;
        // Keep one editable line and the actions reachable at high zoom.
        let normal_chrome =
            24. + 2. * NOTE_ACTION_GAP + Typography::BodySmall.style().line_height + BUTTON_HEIGHT;
        let minimum_input = selection_scroll::minimum_note_height(zoom);
        let compact = available < zoom.px(normal_chrome) + minimum_input;
        let chrome = if compact {
            8. + NOTE_ACTION_GAP + BUTTON_HEIGHT
        } else {
            normal_chrome
        };
        let input_cap = (available - zoom.px(chrome)).max(zoom.px(24.));
        column()
            .id("diff-note-editor")
            .occlude()
            .on_scroll_wheel(cx.listener(Viewer::scroll_diff_overlay))
            .rounded(dp(12.))
            .debug_selector(|| "Diff note editor".into())
            .shadow(Elevation::Floating.shadows(zoom))
            .p(dp(if compact { 4. } else { 12. }))
            .gap(dp(NOTE_ACTION_GAP))
            .bg(rgb(p.panel))
            .when(!compact, |card| {
                let location = n.location(&self.review, self.inline_draft);
                let name = location
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy();
                let title = if n.whole_file {
                    format!("Note on {name}")
                } else {
                    format!("Note on {name}:{}–{}", location.first, location.last)
                };
                card.child(
                    label(title, p.accent)
                        .id("note-location")
                        .typography(Typography::BodySmall)
                        .truncate()
                        .debug_selector(|| "Note location".into()),
                )
            })
            .child(self.note_editor(Some(input_cap), cx))
    }
    fn note_editor(&self, input_cap: Option<Pixels>, cx: &Context<Self>) -> Stateful<Div> {
        let p = if input_cap.is_some() {
            self.colors.for_dialog()
        } else {
            self.colors
        };
        let (editor, available) = match input_cap {
            Some(height) => (column(), height),
            None => self.panel_editor_layout(cx),
        };
        let outgoing = input_cap.filter(|_| self.files.enabled);
        let target = notes_ui::NoteTarget::new(self, input_cap.is_some());
        let editable = self.can_edit_notes();
        let save = if editable {
            button("save-note", "Save note", true, p, cx, move |v, w, cx| {
                if target.editing(v) {
                    v.save_note(w, cx)
                }
            })
        } else {
            button_body(button_frame("save-note", p), "Save note".into(), p.text, cx)
                .map(disabled_style::filled(p))
        };
        editor
            .id("note-editor-fields")
            .key_context("NoteEditor")
            .debug_selector(|| "Note editor fields".into())
            .gap(dp(NOTE_ACTION_GAP))
            .on_action(cx.listener(move |v, _: &SaveNote, w, cx| {
                if !editable || !v.can_edit_notes() || !target.editing(v) {
                    return;
                }
                let composing = v.ui.note.update(cx, |input, cx| {
                    if input.marked_text_range(w, cx).is_some() {
                        input.unmark_text(w, cx);
                        true
                    } else {
                        false
                    }
                });
                if !composing {
                    v.save_note(w, cx);
                }
            }))
            .capture_key_down(cx.listener(move |v, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" && v.picker.is_none() && target.editing(v) {
                    v.cancel_note(w, cx);
                    w.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .child(selection_scroll::ScrollableInput {
                field: self.ui.note.clone(),
                colors: p,
                frame: selection_scroll::InputFrame::Note {
                    available,
                    inline: input_cap.is_some(),
                    outgoing: outgoing.is_some(),
                    disabled: !editable,
                    scroll: self.ui.note_scroll.clone(),
                },
            })
            .child(
                row()
                    .flex_shrink_0()
                    .gap_2()
                    .id(("note-form-actions", self.note_revision))
                    .debug_selector(|| "Note editor actions".into())
                    .child(if input_cap.is_none() && editable {
                        self.scroll_button(save, &self.notes_scroll)
                            .into_any_element()
                    } else {
                        save.into_any_element()
                    })
                    .child(
                        button("cancel", "Cancel", false, p, cx, move |v, w, cx| {
                            if target.editing(v) {
                                v.cancel_note(w, cx)
                            }
                        })
                        .tab_stop(outgoing.is_none())
                        .map(|button| {
                            if input_cap.is_none() {
                                self.scroll_button(button, &self.notes_scroll)
                                    .into_any_element()
                            } else {
                                button.into_any_element()
                            }
                        }),
                    ),
            )
    }
}
#[derive(Default)]
struct CodeDecorations<'a> {
    occurrences: &'a [crate::viewer::Occurrence],
    link: Option<&'a Range<usize>>,
    deprecated: [&'a [crate::syntax::deprecated::Mark]; 2],
}

fn styles(
    line: &crate::git::Line,
    tokens: &[(Range<usize>, usize)],
    p: Palette,
    selection: Option<Range<usize>>,
    hits: &[(Range<usize>, bool)],
    notes: &[Range<usize>],
    decorations: CodeDecorations<'_>,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let CodeDecorations {
        link,
        deprecated,
        occurrences,
    } = decorations;
    let mut cuts = vec![0, line.text.len()];
    for r in tokens
        .iter()
        .map(|(r, _)| r)
        .chain(selection.iter())
        .chain(hits.iter().map(|(range, _)| range))
        .chain(notes.iter())
        .chain(link)
        .chain(occurrences.iter().map(|m| &m.bytes))
        .chain(deprecated.into_iter().flatten().map(|m| &m.bytes))
    {
        cuts.extend([r.start, r.end])
    }
    cuts.sort_unstable();
    cuts.dedup();
    let active = hits
        .iter()
        .find(|(_, active)| *active)
        .map(|(range, _)| range);
    let mut symbols = occurrences.iter().peekable();
    let mut matches = hits.iter().peekable();
    let mut tokens = tokens.iter().peekable();
    cuts.windows(2)
        .filter_map(|a| {
            let (left, right) = (a[0], a[1]);
            if right > line.text.len() {
                return None;
            }
            while tokens.peek().is_some_and(|(r, _)| r.end <= left) {
                tokens.next();
            }
            let syntax = tokens
                .peek()
                .filter(|(r, _)| r.contains(&left))
                .map(|(_, token)| p.token_style(*token))
                .unwrap_or_default();
            while matches.peek().is_some_and(|(range, _)| range.end <= left) {
                matches.next();
            }
            while symbols.peek().is_some_and(|m| m.bytes.end <= left) {
                symbols.next();
            }
            let bg = if active.is_some_and(|r| r.contains(&left)) {
                Some(p.find)
            } else if matches
                .peek()
                .is_some_and(|(range, _)| range.contains(&left))
            {
                Some(p.inactive_match())
            } else if selection.as_ref().is_some_and(|r| r.contains(&left)) {
                Some(p.text_selection())
            } else if notes.iter().any(|r| r.contains(&left)) {
                Some(p.note_bg())
            } else if symbols.peek().is_some_and(|m| m.bytes.contains(&left)) {
                Some(p.symbol_highlight())
            } else {
                None
            };
            let underline = link
                .filter(|range| range.contains(&left))
                .map(|_| UnderlineStyle {
                    thickness: px(1.),
                    color: Some(rgb(p.accent).into()),
                    wavy: false,
                });
            let strikethrough = deprecated
                .iter()
                .any(|marks| {
                    let ix = marks.partition_point(|m| m.bytes.end <= left);
                    marks.get(ix).is_some_and(|m| m.bytes.contains(&left))
                })
                .then_some(StrikethroughStyle {
                    thickness: px(1.),
                    color: None,
                });
            (syntax.color.is_some()
                || bg.is_some()
                || underline.is_some()
                || strikethrough.is_some())
            .then_some((
                left..right,
                HighlightStyle {
                    underline: underline.or(syntax.underline),
                    strikethrough: strikethrough.or(syntax.strikethrough),
                    background_color: bg.map(|c| rgb(c).into()),
                    ..syntax
                },
            ))
        })
        .collect()
}
impl Viewer {
    fn feedback_card(&self, p: Palette) -> Div {
        column()
            .occlude()
            .rounded(dp(12.))
            .pl_4()
            .pr_3()
            .py_3()
            .gap_2()
            .bg(rgb(p.surface(Surface::Dialog)))
            .shadow(Elevation::Menu.shadows(self.state.zoom))
    }

    fn editor_dialog(
        &self,
        path: &std::path::Path,
        w: &mut Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let request = self.editor_request;
        let entrance = self
            .entrance(("editor-dialog-entry", request), w, cx)
            .with_scrim(theme::dialog_backdrop());
        let zoom = self.state.zoom;
        let width = zoom.px(420.).min(w.viewport_size().width - zoom.px(16.));
        let p = self.colors.for_dialog();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let message = format!(
            "Your local copy of {name} differs from the version in this review. The contents of the file will be different."
        );
        let cancel = move |v: &mut Self, w: &mut Window, cx: &mut Context<Self>| {
            if v.editor_request == request {
                v.editor_warning = None;
                w.focus(&v.focus);
                cx.notify();
            }
        };
        let confirm = move |v: &mut Self, w: &mut Window, cx: &mut Context<Self>| {
            if v.editor_request == request {
                v.confirm_local_copy(request, cx);
                w.focus(&v.focus);
                cx.notify();
            }
        };
        let panel = popup_surface(("editor-dialog", request), p, zoom)
            .debug_selector(|| "Editor dialog".into())
            .w(width * entrance.scale)
            .rounded(dp(28.))
            .p(dp(24.))
            .child(
                label("Open local copy?", p.text)
                    .mb(dp(16.))
                    .typography(Typography::TitleMedium),
            )
            .child(label(message, p.dim).mb(dp(24.)))
            .child(
                row()
                    .justify_end()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        button("editor-cancel", "Cancel", false, p, cx, cancel)
                            .track_focus(&self.editor_cancel_focus),
                    )
                    .child(
                        button("editor-confirm", "Open anyway", true, p, cx, confirm)
                            .track_focus(&self.editor_confirm_focus),
                    ),
            );
        if !self.editor_cancel_focus.is_focused(w) && !self.editor_confirm_focus.is_focused(w) {
            w.focus(&self.editor_confirm_focus);
        }
        popup_backdrop("editor-backdrop")
            .font_family(self.state.interface_font.family())
            .typography(Typography::BodyCompact)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v, _, w, cx| {
                    cx.stop_propagation();
                    cancel(v, w, cx);
                }),
            )
            .capture_key_down(cx.listener(move |v, event: &KeyDownEvent, w, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => cancel(v, w, cx),
                    "enter" | "space" => {
                        v.popup_keys.consume(&event.keystroke);
                        if v.editor_cancel_focus.is_focused(w) {
                            cancel(v, w, cx);
                        } else {
                            confirm(v, w, cx);
                        }
                    }
                    _ => return,
                }
                w.prevent_default();
                cx.stop_propagation();
            }))
            .child(entrance.panel(panel, Placement::Center))
    }
}

impl Render for Viewer {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.colors.border_width = border_width(w);
        if !self.sidebar_resizable(w.viewport_size().width) {
            self.finish_sidebar_resize();
        }
        self.sync_tree_focus(w);
        self.dismiss_stale_menu(w);
        if self.group_dialog.is_some() && !self.groups_ready() {
            self.dismiss_group_dialog(w, cx);
        }
        let p = self.colors;
        let switching = self.is_loading(LoadTrigger::Repository);
        let skeleton = self
            .startup_elapsed()
            .map(|elapsed| startup::ink(p, elapsed));
        let now = cx.background_executor().now();
        self.note_transfers.retain(|_, slide| slide.moving_at(now));
        self.note_exits.retain(|exit| exit.slide.moving_at(now));
        let frame = self.workspace.frame(now);
        // Keep the actionable toast clear of side-panel controls and popups.
        let server_toast = self.server_notices.visible(
            self.page != Page::Review
                || self.toasts.definition().is_some()
                || self.picker.is_some()
                || self.shortcut_panel.is_some()
                || switching,
            self.state.animations.floating,
            cx,
        );
        let toasts = self.review_toasts(cx);
        self.previews.begin_frame(now);
        self.check_started.retain(|_, started| {
            now.saturating_duration_since(*started) < crate::motion::CHECK_DURATION
        });
        if frame.progress.is_some()
            || server_toast.is_some_and(|toast| toast.exiting || toast.progress < 1.)
            || toasts
                .iter()
                .any(|toast| toast.exiting || toast.progress < 1. || toast.flash.is_some())
            || skeleton.is_some()
            || !self.note_transfers.is_empty()
            || !self.note_exits.is_empty()
            || self.find_slide.moving()
            || (self.find_open && self.choices.moving_at(now))
            || self.filters_slide.moving()
            || (!self.files.enabled
                && self.filters_open
                && (self.reviewed_slide.moving_at(now)
                    || self.preset_slides.iter().any(|s| s.moving_at(now))))
            || self.resolved_slide.moving()
            || self.segment_motion.iter().any(|s| s.moving())
            || self.panel_slide.moving()
            || self.sidebar_slide.moving()
            || (self.page == Page::Settings
                && (self.layout_slide.moving_at(now)
                    || self.whitespace_slide.moving_at(now)
                    || self.signs_slide.moving_at(now)
                    || self.folder_counts_slide.moving_at(now)
                    || self.definitions_slide.moving_at(now)
                    || self.recent_tabs_slide.moving_at(now)
                    || self.animation_switches.iter().any(|s| s.moving_at(now))))
            || (self.page == Page::Settings
                && (self.choices.moving_at(now)
                    || self.color_pickers.iter().any(|picker| {
                        picker.motion.moving_at(now) || picker.hue_motion.moving_at(now)
                    })))
        {
            w.request_animation_frame();
        }
        if self.files.enabled {
            self.observe_file_script(cx);
        }
        self.code_surface.clear();
        let toast_layout = (server_toast.is_some() || !toasts.is_empty())
            .then(|| ToastLayout::new(w.viewport_size(), self.state.zoom));
        let page = self.review_page(frame, skeleton, toast_layout.as_ref(), w, cx);
        let counts = self.header_counts();
        if counts.is_none() || self.picker.is_some() || self.shortcut_panel.is_some() {
            self.counts_open = false;
        }
        let counts_button = self.counts_button(counts, cx);
        let review = self
            .edit_actions(column(), w, cx)
            .relative()
            .font_family(self.state.interface_font.family())
            .typography(Typography::BodyCompact)
            .size_full()
            .when(self.group_dialog.is_some(), |s| {
                s.capture_key_down(cx.listener(|v, e: &KeyDownEvent, w, cx| {
                    match e.keystroke.key.as_str() {
                        "escape" => v.dismiss_group_dialog(w, cx),
                        "enter"
                            if v.group_confirm_focus.is_focused(w)
                                || v.ui.quick.read(cx).focus_handle(cx).is_focused(w) =>
                        {
                            v.popup_keys.consume(&e.keystroke);
                            v.confirm_group(w, cx)
                        }
                        _ => return,
                    }
                    w.prevent_default();
                    cx.stop_propagation();
                }))
            })
            .on_modifiers_changed(cx.listener(|v, e: &ModifiersChangedEvent, w, cx| {
                if !e.modifiers.control {
                    v.finish_tab_cycle(cx);
                }
                v.definition_modifier(e.modifiers.platform, w, cx)
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::end_drag))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::end_drag))
            .track_focus(&self.focus)
            .key_context(
                if (self.files.enabled || (self.groups.visible() && self.groups_ready()))
                    && self.group_dialog.is_none()
                    && self.shortcut_panel.is_none()
                    && self.picker.is_none()
                    && self.diff_menu.is_none()
                    && self.open_swatches.is_none()
                {
                    if self.files.enabled {
                        "Review FileView"
                    } else {
                        "Review GroupTabs"
                    }
                } else {
                    "Review"
                },
            )
            .when(
                self.files.enabled && !switching && !self.review_busy(),
                |s| s.on_action(cx.listener(Viewer::file_tab_command)),
            )
            .when(
                !self.files.enabled
                    && self.groups.visible()
                    && self.groups_ready()
                    && self.group_dialog.is_none(),
                |s| s.on_action(cx.listener(Viewer::group_tab_command)),
            )
            .text_color(rgb(p.text))
            .bg(rgb(p.panel))
            .when(!self.review_busy() && self.group_dialog.is_none(), |s| {
                s.on_action(cx.listener(|v, _: &ToggleSidebar, w, cx| v.toggle_sidebar(w, cx)))
                    .on_action(cx.listener(|v, _: &ToggleWorkspaceView, w, cx| {
                        v.switch_view(!v.files.enabled, w, cx)
                    }))
                    .on_action(cx.listener(|v, _: &QuickOpen, w, cx| v.open_picker(w, cx)))
                    .when(
                        self.state
                            .shortcuts
                            .commands()
                            .any(|cmd| cmd == Shortcut::External),
                        |s| {
                            s.on_action(
                                cx.listener(|v, _: &OpenExternal, w, cx| v.open_external(w, cx)),
                            )
                        },
                    )
                    .on_action(cx.listener(|v, _: &FindChanges, w, cx| {
                        v.invoke_find(w, cx);
                    }))
            })
            .on_action(cx.listener(|v, _: &DismissPanel, w, cx| {
                if v.counts_open {
                    v.counts_open = false;
                    cx.notify();
                    return;
                }
                if v.group_dialog.is_some() {
                    v.dismiss_group_dialog(w, cx);
                    return;
                }
                if v.definition_pending() {
                    v.cancel_definition();
                    cx.notify();
                    return;
                }
                if v.dismiss_hover(cx) {
                    return;
                }
                if v.diff_menu.is_some() {
                    v.escape_diff_menu(w, cx);
                    return;
                }
                if v.picker.is_some() {
                    v.dismiss_picker(w, cx);
                    return;
                }
                if v.open_swatches.is_some() {
                    v.cancel_swatches(w, cx);
                    return;
                }
                if v.dismiss_find(w, cx) {
                    return;
                }
                if (!v.files.enabled && v.visible_inline_draft().is_some())
                    || (v.draft.is_some()
                        && v.inline_draft.is_none()
                        && v.ui.note.read(cx).focus_handle(cx).is_focused(w))
                {
                    v.cancel_note(w, cx);
                    return;
                }
                if v.clear_code_selection(cx) {
                    return;
                }
                if v.page != Page::Review {
                    v.close_panel(w, cx)
                } else {
                    cx.propagate()
                }
            }))
            .when(!switching, |s| {
                s.on_action(cx.listener(|v, _: &NextMatch, _, cx| v.step(1, cx)))
                    .on_action(cx.listener(|v, _: &PreviousMatch, _, cx| v.step(-1, cx)))
            })
            .when(!self.review_busy() && self.group_dialog.is_none(), |s| {
                s.on_action(
                    cx.listener(|v, _: &ToggleNotes, w, cx| v.toggle_panel(Page::Notes, w, cx)),
                )
            })
            .when(
                !switching
                    && self.focused_field(w, cx).is_none()
                    && self.selectable_file().is_some(),
                |s| {
                    s.on_action(
                        cx.listener(|v, _: &gpui_component::input::SelectAll, _, cx| {
                            if let Some(file) = v.selectable_file() {
                                if !v.files.enabled && v.collapsed.remove(&file) {
                                    v.rebuild();
                                }
                                v.selection = None;
                                v.selection_drag = None;
                                v.selected_diff = Some(file);
                                cx.notify();
                            }
                        }),
                    )
                },
            )
            .when(
                !switching
                    && self.focused_field(w, cx).is_none()
                    && (self.selected_diff.is_some()
                        || self.selection.is_some_and(|(a, b)| a != b)),
                |s| {
                    s.on_action(cx.listener(|v, _: &gpui_component::input::Copy, _, cx| {
                        if let Some(text) = v.selected_code() {
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                        }
                    }))
                },
            )
            .child(self.topbar(counts_button, w, cx))
            .child(self.toolbar(frame, cx))
            .child(page)
            .when(self.resize_start.is_some(), |s| {
                s.child(self.sidebar_drag(cx))
            })
            .when_some(self.definition_choices(), |root, targets| {
                root.child(self.definition_picker(targets, w, cx))
            })
            .when(
                !self.hover.content.is_empty()
                    && self.picker.is_none()
                    && self.diff_menu.is_none()
                    && self.shortcut_panel.is_none(),
                |root| root.child(self.hover_card(w, cx)),
            )
            .when_some(toast_layout, |root, layout| {
                root.child(self.toast_stack(server_toast, toasts, layout, cx))
            })
            .when_some(self.open_swatches, |root, edit| {
                root.child(self.swatch_popup(edit.setting, w, cx))
            })
            .when_some(counts.filter(|_| self.counts_open), |root, counts| {
                root.child(self.counts_popup(counts, w, cx))
            })
            .when(self.picker.is_some(), |root| {
                root.child(self.quick_picker(w, cx))
            })
            .when_some(self.group_dialog.as_ref(), |root, dialog| {
                root.child(self.group_overlay(dialog, w, cx))
            })
            .when_some(self.diff_menu.as_ref(), |root, menu| {
                root.child(self.context_overlay(menu, w, cx))
            });
        div()
            .relative()
            .size_full()
            .on_action(cx.listener(|v, _: &ZoomIn, w, cx| v.change_zoom(1, w, cx)))
            .on_action(cx.listener(|v, _: &ZoomOut, w, cx| v.change_zoom(-1, w, cx)))
            .on_action(cx.listener(|v, _: &ActualSize, w, cx| v.change_zoom(0, w, cx)))
            .when(
                !self.review_busy() && self.group_dialog.is_none() && self.editor_warning.is_none(),
                |s| {
                    s.on_action(cx.listener(|v, _: &ShowShortcuts, w, cx| v.open_shortcuts(w, cx)))
                        .on_action(cx.listener(|v, _: &Preferences, w, cx| {
                            v.close_shortcuts(w, cx);
                            v.dismiss_picker(w, cx);
                            v.toggle_panel(Page::Settings, w, cx)
                        }))
                },
            )
            .capture_key_up(cx.listener(|v, event: &KeyUpEvent, w, _| {
                if v.popup_keys.take(&event.keystroke) {
                    w.prevent_default();
                }
            }))
            .child(tooltip_ui::layer(
                self.state.animations.floating,
                tooltip_ui::Scope::current(self),
            ))
            .child(self.code_pointer_listener(cx))
            .child(review)
            .when_some(self.shortcut_panel.as_ref(), |root, panel| {
                root.child(self.shortcut_overlay(panel, w, cx))
            })
            .when_some(self.editor_warning.as_ref(), |root, (path, _)| {
                root.child(self.editor_dialog(path, w, cx))
            })
    }
}

#[cfg(test)]
mod control_tests {
    use super::{
        Palette, control_press, dp, group_corner, hover_style, option_corners,
        sidebar_indicator_quad,
    };
    use gpui::{Bounds, Hsla, Styled, point, px, rgb, size};

    #[gpui::test]
    fn popup_fields_stay_borderless_while_filters_show_focus(cx: &mut gpui::TestAppContext) {
        use gpui::{AppContext, Focusable};

        cx.update(gpui_component::init);
        cx.add_empty_window().update(|w, cx| {
            let field = cx.new(|cx| super::InputState::new(w, cx));
            w.focus(&field.read(cx).focus_handle(cx));
            let mut popup = super::borderless_input(&field, cx);
            let text = popup.text_style().as_ref().unwrap();
            assert_eq!(text.font_size, Some(dp(12.).into()));
            assert_eq!(text.line_height, Some(dp(18.).into()));
            assert_eq!(popup.style().border_color, None);
            assert_eq!(popup.style().border_widths.top, Some(px(0.).into()));

            let p = Palette::new("GitHub Dark", true);
            let mut filter = super::filter_input(&field, p, w, cx);
            assert_eq!(
                filter.style().border_color,
                Some(rgb(p.focus_ring()).into())
            );
        });
    }

    #[test]
    fn badge_gap_paints_only_the_panel_color() {
        for name in ["GitHub Light", "GitHub Dark"] {
            let p = Palette::new(name, false);
            let mut gap = super::header_badge(gpui::div(), p);
            assert_eq!(gap.style().background, Some(rgb(p.panel).into()));
            assert_eq!(gap.style().border_color, None);
        }
    }

    #[test]
    fn tree_resize_indicator_grows_from_the_left_in_the_sidebar_border_color() {
        for name in ["GitHub Light", "GitHub Dark"] {
            let p = Palette::new(name, false);
            let bounds = Bounds::new(point(px(100.), px(10.)), size(px(2.), px(600.)));
            assert!(sidebar_indicator_quad(bounds, 0., p).is_none());
            for progress in [0.25, 0.5, 1.] {
                let quad = sidebar_indicator_quad(bounds, progress, p).unwrap();
                assert_eq!(quad.bounds.origin, bounds.origin);
                assert_eq!(quad.bounds.size.height, bounds.size.height);
                assert_eq!(quad.bounds.size.width, bounds.size.width * progress);
                assert_eq!(quad.background, rgb(p.sidebar_border).into());
            }
            assert_eq!(p.comparison_divider(), p.header);
            assert_ne!(p.comparison_divider(), p.sidebar_resize_indicator());
        }
    }

    #[test]
    fn selected_buttons_have_distinct_hover_and_pressed_styles() {
        for name in ["GitHub Light", "GitHub Dark"] {
            let p = Palette::new(name, false);
            let plain = hover_style::control(false, p)(Default::default());
            let hover = hover_style::control(true, p)(Default::default());
            let press = control_press(true, p)(Default::default());
            assert_eq!(
                plain.background,
                Some(Hsla::from(rgb(p.text)).opacity(0.08).into())
            );
            let unselected_press = control_press(false, p)(Default::default());
            assert_eq!(
                unselected_press.background,
                Some(Hsla::from(rgb(p.accent)).opacity(0.24).into())
            );
            assert_ne!(plain.background, hover.background);
            assert_eq!(hover.background, Some(rgb(p.tint_hover).into()));
            assert_eq!(press.background, Some(rgb(p.tint_pressed).into()));
            assert_eq!(
                hover.text.unwrap().color,
                Some(rgb(p.tint_hover_ink).into())
            );
            assert_eq!(
                press.text.unwrap().color,
                Some(rgb(p.tint_pressed_ink).into())
            );
        }
    }

    #[test]
    fn grouped_corners_keep_outer_and_selected_radii() {
        assert_eq!(option_corners((0, 3), 0.), (dp(20.), dp(8.)));
        assert_eq!(option_corners((1, 3), 0.), (dp(8.), dp(8.)));
        assert_eq!(option_corners((2, 3), 0.), (dp(8.), dp(20.)));
        for end in [14., 17., 22.] {
            assert_eq!(group_corner(end, 0.), dp(8.));
            assert_eq!(group_corner(end, 1.), dp(end));
        }
    }
}

#[cfg(test)]
mod decoration_tests {
    use super::{CodeDecorations, Palette, styles};

    #[test]
    fn monokai_light_matches_vscode_tsx_declarations_and_jsx() {
        let source = r#"type Props = { name: string; onClick: () => void };
export const Button = ({ name, count = 0, active: enabled }: Props) => (
  <Card.Button title={`Hi ${name}`} disabled={!enabled}>
    <span className="label">{props.name} &middot; {count}</span>
  </Card.Button>
);
class App extends React.Component<Props> {}"#;
        let lines = crate::syntax::highlight_snippet(source, "tsx");
        let palette = Palette::new("Monokai Light", false);
        let styled: Vec<_> = lines
            .iter()
            .map(|line| {
                styles(
                    line,
                    &line.tokens,
                    palette,
                    None,
                    &[],
                    &[],
                    CodeDecorations::default(),
                )
            })
            .collect();
        let at = |row: usize, word: &str| {
            let index = lines[row].text.find(word).unwrap();
            styled[row]
                .iter()
                .find(|(r, _)| r.contains(&index))
                .map(|(_, style)| *style)
                .unwrap_or_default()
        };
        for (row, word, color, italic) in [
            (0, "type", 0x28c6e4, true),
            (0, "Props", 0x000000, false),
            (0, "string", 0x28c6e4, true),
            (0, "onClick", 0x6aaf19, false),
            (0, "void", 0x28c6e4, true),
            (1, "export", 0xf92672, false),
            (1, "const", 0x28c6e4, true),
            (1, "Button", 0x6aaf19, false),
            (1, "name", 0xfd971f, true),
            (1, "count", 0xfd971f, true),
            (1, "enabled", 0xfd971f, true),
            (1, "=>", 0x28c6e4, true),
            (2, "Card", 0x28c6e4, true),
            (2, "Button", 0x28c6e4, true),
            (2, "title", 0x6aaf19, false),
            (2, "Hi", 0xf25a00, false),
            (2, "name", 0x000000, false),
            (3, "span", 0xf92672, false),
            (3, "className", 0x6aaf19, false),
            (3, "name", 0x000000, false),
            (3, "&middot;", 0xae81ff, false),
            (4, "Button", 0x28c6e4, true),
            (6, "Component", 0x6aaf19, true),
        ] {
            let style = at(row, word);
            assert_eq!(
                style.color,
                Some(gpui::rgb(color).into()),
                "{word} on row {row}"
            );
            assert_eq!(
                style.font_style,
                italic.then_some(gpui::FontStyle::Italic),
                "{word} on row {row}"
            );
        }
        assert!(at(6, "Component").underline.is_some());
    }

    #[test]
    fn deprecation_preserves_overlapping_text_styles() {
        let source = "/** @deprecated */\nconst legacy = 123;";
        let marks = crate::syntax::deprecated::declarations(
            source,
            &tree_sitter_javascript::LANGUAGE.into(),
        );
        let line = &crate::syntax::highlight_snippet(source, "js")[1];
        let colors = Palette::new("GitHub Dark", true);
        let range = 6..12;
        // Both match types win over selection, which in turn wins over notes.
        let selection = Some(7..11);
        let matches = [(8..9, false), (9..11, true)];
        let notes = [7..12, 2..3];
        let tokens = vec![(range.clone(), 3)];
        let result = styles(
            line,
            &tokens,
            colors,
            selection,
            &matches,
            &notes,
            CodeDecorations {
                link: Some(&range),
                deprecated: [marks.line(1), &[]],
                occurrences: &[crate::viewer::Occurrence {
                    line: 1,
                    bytes: range.clone(),
                }],
            },
        );
        let at = |i: usize| &result.iter().find(|(r, _)| r.contains(&i)).unwrap().1;
        assert!(at(2).strikethrough.is_none());
        for i in range.clone() {
            assert!(at(i).strikethrough.is_some() && at(i).underline.is_some());
            assert_eq!(at(i).color, Some(gpui::rgb(colors.token(3)).into()));
        }
        for (i, color) in [
            (6, colors.symbol_highlight()),
            (7, colors.tint),
            (8, crate::theme::mix(colors.bg, colors.find, 50)),
            (9, colors.find),
            (11, colors.note_bg()),
        ] {
            assert_eq!(at(i).background_color, Some(gpui::rgb(color).into()));
        }
    }
}
