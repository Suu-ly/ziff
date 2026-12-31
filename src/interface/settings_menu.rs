use super::*;
use context_ui::{MENU_ITEM_RADIUS, MENU_OUTER_RADIUS, MENU_ROW_HEIGHT, menu_row};
use std::{cell::Cell, rc::Rc};

const KERNING_SAMPLE: &str = "Today, Walter took flight AV101 from New York to Taipei.";
const LIST_PADDING: f32 = 4.;
const MAX_ROWS: usize = 7;
const PREVIEW_GAP: f32 = 2.;
const PREVIEW_PADDING: f32 = 12.;

struct FontPreview {
    content: Div,
    background: u32,
    lines: usize,
    line_height: f32,
}

impl FontPreview {
    fn fit(&self, available: f32) -> (f32, f32) {
        let desired = self.lines as f32 * self.line_height + 2. * PREVIEW_PADDING;
        let height = desired.min(available.max(self.line_height));
        let padding = PREVIEW_PADDING.min((height - self.line_height) / 2.);
        (height, padding)
    }
}

struct ListLayout {
    height: f32,
    full_rows: usize,
}

impl ListLayout {
    const ONE_ROW: f32 = LIST_PADDING * 2. + MENU_ROW_HEIGHT;
    const HALF_ROW: f32 = MENU_ROW_HEIGHT / 2.;

    fn minimum(count: usize) -> f32 {
        if count == 1 {
            Self::ONE_ROW
        } else {
            LIST_PADDING + MENU_ROW_HEIGHT + Self::HALF_ROW
        }
    }

    fn fit(count: usize, available: f32) -> Self {
        let height = LIST_PADDING * 2. + count as f32 * MENU_ROW_HEIGHT;
        if count <= MAX_ROWS && height <= available {
            return Self {
                height,
                full_rows: count,
            };
        }
        // Padding scrolls with the rows. Only one end is visible at a time.
        let full_rows = ((available - LIST_PADDING - Self::HALF_ROW) / MENU_ROW_HEIGHT) as usize;
        let full_rows = full_rows.min(MAX_ROWS - 1);
        if full_rows == 0 {
            return Self {
                height: Self::ONE_ROW,
                full_rows: 1,
            };
        }
        Self {
            height: LIST_PADDING + full_rows as f32 * MENU_ROW_HEIGHT + Self::HALF_ROW,
            full_rows,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Setting {
    Editor,
    InterfaceFont,
    CodeFont,
    Theme,
}

impl Setting {
    const ALL: [Self; 4] = [
        Self::Editor,
        Self::InterfaceFont,
        Self::CodeFont,
        Self::Theme,
    ];

    fn list_top_radius(self) -> Rems {
        match self {
            Self::CodeFont | Self::InterfaceFont => dp(GROUP_INNER_RADIUS),
            Self::Editor | Self::Theme => dp(MENU_OUTER_RADIUS),
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Editor => "Open files in",
            Self::InterfaceFont => "Interface font",
            Self::CodeFont => "Code font",
            Self::Theme => "Code theme",
        }
    }

    fn choices(self, v: &Viewer) -> Vec<Choice> {
        match self {
            Self::Editor => v
                .editors
                .iter()
                .map(|app| Choice::Editor {
                    name: app.name,
                    icon: app.icon,
                })
                .collect(),
            Self::InterfaceFont => InterfaceFont::ALL
                .into_iter()
                .map(Choice::InterfaceFont)
                .collect(),
            Self::CodeFont => v.code_fonts.iter().copied().map(Choice::CodeFont).collect(),
            Self::Theme => THEMES.iter().copied().map(Choice::Theme).collect(),
        }
    }

    fn current(self, v: &Viewer) -> Option<Choice> {
        Some(match self {
            Self::Editor => {
                let app = v.active_editor()?;
                Choice::Editor {
                    name: app.name,
                    icon: app.icon,
                }
            }
            Self::InterfaceFont => Choice::InterfaceFont(v.state.interface_font),
            Self::CodeFont => Choice::CodeFont(
                v.code_fonts
                    .iter()
                    .find(|&&name| name == v.state.code_font)?,
            ),
            Self::Theme => Choice::Theme(
                THEMES
                    .iter()
                    .find(|&&name| name == v.state.theme)
                    .unwrap_or(&THEMES[0]),
            ),
        })
    }
}

fn choice_highlight(field: Setting, tint: u32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, w, _| {
            let rem = w.rem_size();
            let top = field.list_top_radius().to_pixels(rem);
            let bottom = dp(MENU_OUTER_RADIUS).to_pixels(rem);
            let corners = Corners {
                top_left: top,
                top_right: top,
                bottom_left: bottom,
                bottom_right: bottom,
            };
            let quad = fill(bounds, rgb(tint)).corner_radii(dp(MENU_ITEM_RADIUS).to_pixels(rem));
            popup_ui::paint_panel_highlight(quad, corners, w);
        },
    )
    .absolute()
    .inset_0()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Editor {
        name: &'static str,
        icon: &'static str,
    },
    InterfaceFont(InterfaceFont),
    CodeFont(&'static str),
    Theme(&'static str),
}

impl Choice {
    fn name(self) -> &'static str {
        match self {
            Self::Editor { name, .. } | Self::CodeFont(name) | Self::Theme(name) => name,
            Self::InterfaceFont(face) => face.label(),
        }
    }

    fn leading(self, p: Palette, code_font: &str, w: &Window) -> Option<AnyElement> {
        match self {
            Self::Editor { name, icon } => Some(
                svg()
                    .path(icon)
                    .size(dp(16.))
                    .flex_shrink_0()
                    .text_color(rgb(if name == "VS Code" { 0x168bc7 } else { p.text }))
                    .into_any_element(),
            ),
            Self::Theme(name) => {
                let c = Palette::new(name, ThemeMode::from(w.appearance()).is_dark());
                Some(
                    row()
                        .flex_shrink_0()
                        .px_2()
                        .h(dp(22.))
                        .rounded_full()
                        .bg(rgb(c.bg))
                        .font_family(code_font.to_owned())
                        .child(label("fn", c.token(3)).typography(Typography::Code))
                        .child(label("()", c.token(5)).typography(Typography::Code))
                        .into_any_element(),
                )
            }
            _ => None,
        }
    }

    fn select(self, v: &mut Viewer, w: &mut Window, cx: &mut Context<Viewer>) {
        match self {
            Self::Editor { name, .. } => {
                v.state.editor = name.into();
                v.save();
            }
            Self::InterfaceFont(face) => v.select_interface_font(face, cx),
            Self::CodeFont(name) => v.select_font(name, cx),
            Self::Theme(name) => {
                v.state.theme = name.into();
                v.set_theme(w, cx);
                v.save();
            }
        }
    }

    fn preview(self, p: Palette) -> Option<FontPreview> {
        match self {
            Self::InterfaceFont(face) => Some(FontPreview {
                content: div()
                    .debug_selector(move || format!("Preview {}", face.label()))
                    .font_family(face.family())
                    .typography(Typography::FontPreview)
                    .flex_shrink_0()
                    .text_color(rgb(p.text))
                    .whitespace_normal()
                    .child(KERNING_SAMPLE),
                background: p.surface(Surface::Menu),
                lines: 2,
                line_height: Typography::FontPreview.style().line_height,
            }),
            Self::CodeFont(family) => {
                let lines = &*crate::syntax::FONT_SAMPLE;
                let metrics = Typography::Code.style();
                let code = column()
                    .debug_selector(move || format!("Preview {family}"))
                    .flex_shrink_0()
                    .font_family(family)
                    .typography(Typography::Code)
                    .text_color(rgb(p.code_text))
                    .whitespace_nowrap()
                    .children(lines.iter().enumerate().map(|(index, line)| {
                        let highlights = styles(
                            line,
                            &line.tokens,
                            p,
                            None,
                            &[],
                            &[],
                            CodeDecorations::default(),
                        );
                        div()
                            .flex_shrink_0()
                            .h(dp(metrics.line_height))
                            .debug_selector(move || format!("Code preview line {index}"))
                            .child(StyledText::new(line.text.clone()).with_highlights(highlights))
                    }));
                Some(FontPreview {
                    content: code,
                    background: p.bg,
                    lines: lines.len(),
                    line_height: metrics.line_height,
                })
            }
            _ => None,
        }
    }
}

pub(crate) struct SettingTrigger {
    pub focus: FocusHandle,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl SettingTrigger {
    pub fn new(cx: &App) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            bounds: Default::default(),
        }
    }
}

pub(crate) struct SettingsMenu {
    field: Setting,
    focus: FocusHandle,
    choices: Vec<Choice>,
    selected: usize,
    highlighted: usize,
    scroll: Rc<ChoiceScroll>,
}

#[derive(Default)]
struct ChoiceScroll {
    handle: ScrollHandle,
    row_height: Cell<Pixels>,
}

impl ChoiceScroll {
    fn place(&self, row_height: Pixels, first_row: usize) {
        let previous = self.row_height.replace(row_height);
        if previous == px(0.) {
            // GPUI's scroll_to_item needs a previous frame's viewport.
            self.handle
                .set_offset(point(px(0.), -row_height * first_row as f32));
        } else if previous != row_height {
            let offset = self.handle.offset();
            if offset.y < px(0.) && offset.y == -self.handle.max_offset().height {
                // The layout engine rounds the viewport and its contents separately.
                self.handle.scroll_to_bottom();
            } else {
                self.handle.set_offset(offset * (row_height / previous));
            }
        }
    }
}

impl SettingsMenu {
    // A mouse press on the trigger moves focus before the click toggles the menu.
    pub(super) fn has_focus(&self, v: &Viewer, w: &Window) -> bool {
        self.focus.is_focused(w) || v.setting_triggers[self.field as usize].focus.is_focused(w)
    }

    fn navigate(&mut self, key: &str) -> bool {
        let count = self.choices.len();
        self.highlighted = match key {
            "down" => (self.highlighted + 1) % count,
            "up" => (self.highlighted + count - 1) % count,
            "home" => 0,
            "end" => count - 1,
            _ => return false,
        };
        let scroll = &self.scroll.handle;
        if self.highlighted == 0 {
            scroll.set_offset(Point::default());
        } else if self.highlighted == count - 1 {
            scroll.scroll_to_bottom();
        } else {
            scroll.scroll_to_item(self.highlighted);
        }
        true
    }
}

impl Viewer {
    // Focus loss and panel changes also close the menu, without restoring trigger focus.
    pub(crate) fn clear_settings_menu(&mut self, cx: &App) -> Option<Setting> {
        let field = self.settings_menu.take()?.field;
        if self.state.animations.floating {
            self.choices
                .transition_at(field.title(), false, cx.background_executor().now());
        }
        Some(field)
    }

    fn open_settings_menu(&mut self, field: Setting, w: &mut Window, cx: &mut Context<Self>) {
        let choices = field.choices(self);
        let Some(current) = field.current(self) else {
            return;
        };
        let selected = choices
            .iter()
            .position(|choice| *choice == current)
            .unwrap_or(0);
        let focus = cx.focus_handle();
        self.commit_swatches();
        self.clear_settings_menu(cx);
        if self.state.animations.floating {
            self.choices
                .transition_at(field.title(), true, cx.background_executor().now());
        }
        w.focus(&focus);
        self.settings_menu = Some(SettingsMenu {
            field,
            focus,
            choices,
            selected,
            highlighted: selected,
            scroll: Rc::default(),
        });
        cx.notify();
    }

    pub(crate) fn dismiss_settings_menu(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(field) = self.clear_settings_menu(cx) else {
            return false;
        };
        let trigger = &self.setting_triggers[field as usize];
        if field == Setting::Editor && self.editors.is_empty() {
            w.focus(&self.panel_focus);
        } else {
            w.focus(&trigger.focus);
        }
        cx.notify();
        true
    }

    pub(crate) fn dismiss_editor_choices(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self
            .settings_menu
            .as_ref()
            .is_some_and(|menu| menu.field == Setting::Editor)
        {
            self.dismiss_settings_menu(w, cx);
        }
    }

    pub(super) fn appearance_settings(&self, w: &Window, cx: &Context<Self>) -> Div {
        let p = self.colors;
        let now = cx.background_executor().now();
        settings_options().children(Setting::ALL.into_iter().map(|field| {
            let index = field as usize;
            let trigger = &self.setting_triggers[index];
            let anchor = trigger.bounds.clone();
            let current = field.current(self);
            let expanded = self
                .settings_menu
                .as_ref()
                .is_some_and(|menu| menu.field == field);
            let caption = match current {
                None => "No supported editors found".to_owned(),
                Some(Choice::Editor { name, .. }) if self.state.editor != name => {
                    format!("{name} · Temporary")
                }
                Some(choice) => choice.name().to_owned(),
            };
            let progress = if self.state.animations.floating {
                self.choices.frame(field.title(), expanded, now).progress
            } else {
                f32::from(expanded)
            };
            let (top, bottom) = option_corners((index, Setting::ALL.len()), progress);
            let button = row()
                .id(("setting", index))
                .debug_selector(move || field.title().into())
                .w_full()
                .min_h(dp(40.))
                .py_1()
                .px_3()
                .gap_2()
                .rounded_t(top)
                .rounded_b(bottom)
                .bg(rgb(p.panel))
                .border(p.border_width)
                .border_color(transparent_black())
                .child(label(field.title(), p.control_text(expanded)).flex_shrink_0())
                .child(
                    row()
                        .flex_1()
                        .min_w_0()
                        .justify_end()
                        .gap_2()
                        .children(
                            current.and_then(|choice| choice.leading(p, &self.state.code_font, w)),
                        )
                        .child(
                            label(caption.clone(), p.control_text(expanded))
                                .debug_selector(move || format!("Setting value {caption}"))
                                .typography(Typography::LabelMedium)
                                .min_w_0()
                                .text_right(),
                        ),
                )
                .child(Symbol::Next.icon_at(p.dim, 16))
                .when(current.is_none(), |row| row.opacity(0.6))
                .when(current.is_some(), |row| {
                    row.track_focus(&trigger.focus)
                        .child(self.reveal_focus(&trigger.focus, &self.settings_scroll))
                        .cursor_pointer()
                        .hover(hover_style::row(false, p))
                        .map(focus_border(p))
                        .on_click(cx.listener(move |v, _, w, cx| {
                            cx.stop_propagation();
                            if expanded {
                                v.dismiss_settings_menu(w, cx);
                            } else {
                                v.open_settings_menu(field, w, cx);
                            }
                        }))
                        .on_key_down(cx.listener(move |v, e: &KeyDownEvent, w, cx| {
                            if matches!(e.keystroke.key.as_str(), "down" | "up")
                                && e.keystroke.modifiers == Modifiers::default()
                            {
                                v.open_settings_menu(field, w, cx);
                                w.prevent_default();
                                cx.stop_propagation();
                            }
                        }))
                });
            div()
                .w_full()
                .flex_shrink_0()
                .child(button)
                .on_children_prepainted(move |children, w, _| {
                    anchor.set(
                        children
                            .first()
                            .copied()
                            .filter(|b| b.intersects(&w.content_mask().bounds)),
                    );
                })
        }))
    }

    fn settings_choice(
        &self,
        menu: &SettingsMenu,
        index: usize,
        w: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let choice = menu.choices[index];
        let highlighted = index == menu.highlighted;
        let p = self.colors.for_menu().for_row(highlighted);
        let hover = menu.focus.clone();
        let click = menu.focus.clone();
        menu_row(("setting-choice", index))
            .debug_selector(move || choice.name().into())
            .w_full()
            .cursor_pointer()
            .when(highlighted, |r| {
                r.child(choice_highlight(menu.field, p.tint))
            })
            .children(choice.leading(p, &self.state.code_font, w))
            .child(
                label(choice.name(), p.text)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(matches!(choice, Choice::CodeFont(_)), |l| {
                        l.font_family(choice.name())
                    }),
            )
            .when(index == menu.selected, |r| {
                r.child(Symbol::Check.icon(p.dim))
            })
            .on_hover(cx.listener(move |v, over, _, cx| {
                if *over
                    && let Some(menu) = &mut v.settings_menu
                    && menu.focus == hover
                    && menu.highlighted != index
                {
                    menu.highlighted = index;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |v, _, w, cx| {
                cx.stop_propagation();
                if v.settings_menu.as_ref().is_some_and(|m| m.focus == click) {
                    v.dismiss_settings_menu(w, cx);
                    choice.select(v, w, cx);
                }
            }))
    }

    pub(super) fn settings_popup(
        &self,
        menu: &SettingsMenu,
        w: &mut Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let p = self.colors.for_menu();
        let zoom = self.state.zoom;
        let entrance = self.entrance(("settings-entry", menu.field as usize), w, cx);
        let anchor = self.setting_triggers[menu.field as usize].bounds.clone();
        let keys = menu.focus.clone();
        let outside = menu.focus.clone();
        let button = anchor.clone();
        let panel = column()
            .id(&menu.focus)
            .track_focus(&menu.focus)
            .debug_selector(|| "Settings dropdown".into())
            .occlude()
            .gap(dp(PREVIEW_GAP))
            .on_mouse_down_out(cx.listener(move |v, event: &MouseDownEvent, w, cx| {
                if !button.get().is_some_and(|b| b.contains(&event.position))
                    && v.settings_menu.as_ref().is_some_and(|m| m.focus == outside)
                {
                    v.dismiss_settings_menu(w, cx);
                }
            }))
            .capture_key_down(cx.listener(move |v, event: &KeyDownEvent, w, cx| {
                let Some(menu) = v.settings_menu.as_mut().filter(|m| m.focus == keys) else {
                    return;
                };
                match event.keystroke.key.as_str() {
                    "escape" => {
                        v.dismiss_settings_menu(w, cx);
                    }
                    "enter" | "space" => {
                        let choice = menu.choices[menu.highlighted];
                        v.dismiss_settings_menu(w, cx);
                        choice.select(v, w, cx);
                    }
                    key if menu.navigate(key) => {}
                    _ => return,
                }
                v.popup_keys.consume(&event.keystroke);
                w.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }));
        let outer = dp(MENU_OUTER_RADIUS);
        let inner = dp(GROUP_INNER_RADIUS);
        let surface = move |background| {
            column()
                .bg(rgb(background))
                .shadow(Elevation::Floating.shadows(zoom))
        };
        let preview = menu.choices[menu.highlighted].preview(p);
        let count = menu.choices.len();
        let selected = menu.selected;
        let scroll = menu.scroll.clone();
        let list = surface(p.surface(Surface::Menu))
            .id("setting-choices")
            .debug_selector(|| "Settings choices".into())
            .rounded_t(menu.field.list_top_radius())
            .rounded_b(outer)
            .p(dp(LIST_PADDING))
            .overflow_y_scroll()
            .track_scroll(&scroll.handle)
            .children((0..count).map(|index| self.settings_choice(menu, index, w, cx)));
        let view = cx.entity();
        let focus = menu.focus.clone();
        entrance.place(move |w, cx| {
            let Some(trigger) = anchor.get() else {
                w.defer(cx, move |w, cx| {
                    view.update(cx, |v, cx| {
                        if v.settings_menu.as_ref().is_some_and(|m| m.focus == focus) {
                            v.dismiss_settings_menu(w, cx);
                        }
                    })
                });
                return None;
            };
            let above = trigger.top();
            let below = w.viewport_size().height - trigger.bottom();
            // Fit once in unscaled points so rounding during entry can't flip the menu.
            let available = (above.max(below) - zoom.px(8.) - popup_ui::control_gap(w.rem_size()))
                / zoom.px(1.);
            let mut panel = panel.w(trigger.size.width * entrance.scale);
            let mut header = 0.;
            if let Some(preview) = preview {
                let (height, padding) =
                    preview.fit(available - ListLayout::minimum(count) - PREVIEW_GAP);
                header = height + PREVIEW_GAP;
                let sample = surface(preview.background)
                    .id("font-preview")
                    .debug_selector(|| "Font preview".into())
                    .rounded_t(outer)
                    .rounded_b(inner)
                    .h(dp(height))
                    .px_4()
                    .py(dp(padding))
                    .overflow_scroll()
                    .child(preview.content);
                panel = panel.child(entrance.surface(sample));
            }
            let layout = ListLayout::fit(count, available - header);
            let first_row = (selected + 1).saturating_sub(layout.full_rows);
            scroll.place(zoom.px(MENU_ROW_HEIGHT) * entrance.scale, first_row);
            let extent = size(trigger.size.width, zoom.px(header + layout.height));
            let placement = Placement::Control(trigger).prepare(extent, w);
            panel = panel.child(entrance.surface(list.h(dp(layout.height))));
            Some((panel, placement))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Choice, ColorChoice, InterfaceFont, ListLayout, Palette, Surface};
    use crate::theme::InterfaceColors;

    #[test]
    fn settings_list_keeps_both_insets_only_when_every_row_fits() {
        for (count, available, expected, rows) in [
            (1, 48., 48., 1),
            (2, 63., 48., 1),
            (2, 64., 64., 1),
            (4, 168., 168., 4),
            (5, 184., 184., 4),
            (5, 207., 184., 4),
            (5, 208., 208., 5),
            (7, 288., 288., 7),
            (8, 480., 264., 6),
        ] {
            let list = ListLayout::fit(count, available);
            assert_eq!((list.height, list.full_rows), (expected, rows));
        }
    }

    #[test]
    fn settings_code_preview_uses_the_tinted_editor_surface() {
        for name in ["GitHub Light", "GitHub Dark"] {
            for background in [ColorChoice::default(), ColorChoice::Custom(0x249077)] {
                let colors = InterfaceColors {
                    background,
                    ..Default::default()
                };
                let editor = Palette::with_colors(name, false, colors);
                let menu = editor.for_menu();
                let code = Choice::CodeFont("Menlo").preview(menu).unwrap();
                let interface = Choice::InterfaceFont(InterfaceFont::System)
                    .preview(menu)
                    .unwrap();
                assert_eq!(code.background, editor.bg);
                assert_eq!(interface.background, editor.surface(Surface::Menu));
            }
        }
    }
}
