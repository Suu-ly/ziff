use super::*;
use crate::{
    file_icons,
    motion::ScrollEdge,
    snapshot::{Tab, TabId, Workspace},
};

#[derive(Clone, Copy)]
pub(crate) struct TabEvent {
    pub activation: u64,
    pub action: TabAction,
}

#[derive(Clone, Copy)]
pub(crate) enum TabAction {
    Activate(TabId),
    Promote(TabId),
    Menu { id: TabId, position: Point<Pixels> },
    Close { id: TabId, keyboard: bool },
}

pub(crate) enum TabScroll {
    Preserve,
    RevealActive,
}

enum TabIcon {
    File {
        light: ImageSource,
        dark: ImageSource,
    },
    Group {
        closable: bool,
    },
}

struct TabHeader {
    id: TabId,
    focus: FocusHandle,
    name: SharedString,
    hint: SharedString,
    group: SharedString,
    icon: TabIcon,
}

impl TabHeader {
    fn new(tab: &Tab) -> Self {
        let name = tab.path.file_name().unwrap_or_default().to_string_lossy();
        Self {
            id: tab.id,
            focus: tab.focus.clone(),
            icon: TabIcon::File {
                light: file_icons::image_source(file_icons::filename_icon(&name, false)),
                dark: file_icons::image_source(file_icons::filename_icon(&name, true)),
            },
            name: name.into_owned().into(),
            hint: tab.path.display().to_string().into(),
            group: format!("tab-{}", tab.id.0).into(),
        }
    }
}

pub(crate) struct FileTabStrip {
    activation: u64,
    tabs: Vec<TabHeader>,
    active: Option<usize>,
    preview: Option<TabId>,
    colors: Palette,
    pub(crate) focus: FocusHandle,
    last_focus: Option<FocusHandle>,
    pub(crate) scroll: ScrollHandle,
    pub(crate) edges: [ScrollEdge; 2],
    #[cfg(test)]
    pub(crate) render_count: usize,
}

impl EventEmitter<TabEvent> for FileTabStrip {}

impl FileTabStrip {
    pub(crate) fn new(colors: Palette, cx: &mut Context<Self>) -> Self {
        Self {
            activation: 0,
            tabs: Vec::new(),
            active: None,
            preview: None,
            colors: colors.for_tabs(),
            focus: cx.focus_handle(),
            last_focus: None,
            scroll: ScrollHandle::new(),
            edges: Default::default(),
            #[cfg(test)]
            render_count: 0,
        }
    }

    pub(crate) fn set_activation(&mut self, activation: u64, cx: &mut Context<Self>) {
        self.activation = activation;
        cx.notify();
    }

    pub(crate) fn set_colors(&mut self, colors: Palette, cx: &mut Context<Self>) {
        self.colors = colors.for_tabs();
        cx.notify();
    }

    // Only structural changes need to reconcile headers. A switch just updates the active index.
    pub(crate) fn set_tabs(
        &mut self,
        files: &Workspace,
        scroll: TabScroll,
        cx: &mut Context<Self>,
    ) {
        let mut previous: std::collections::HashMap<_, _> = self
            .tabs
            .drain(..)
            .map(|header| (header.id, header))
            .collect();
        self.tabs.extend(files.tabs.iter().map(|tab| {
            previous
                .remove(&tab.id)
                .filter(|header| header.hint.as_ref() == tab.path.to_string_lossy().as_ref())
                .unwrap_or_else(|| TabHeader::new(tab))
        }));
        self.preview = files.preview_tab;
        self.set_active(files.active, scroll, cx);
    }

    pub(crate) fn set_groups(
        &mut self,
        groups: &crate::viewer::GroupView,
        scroll: TabScroll,
        cx: &mut Context<Self>,
    ) {
        self.activation = groups.version;
        self.tabs.clear();
        if groups.visible() {
            self.tabs.extend(groups.tabs().map(|(id, name)| TabHeader {
                id: TabId(id),
                name: name.to_owned().into(),
                hint: name.to_owned().into(),
                focus: cx.focus_handle(),
                group: format!("group-tab-{id}").into(),
                icon: TabIcon::Group {
                    closable: id != crate::groups::UNASSIGNED,
                },
            }));
        }
        self.set_active(groups.visible().then(|| groups.index()), scroll, cx);
    }

    pub(crate) fn active_focus(&self) -> Option<&FocusHandle> {
        self.active.map(|i| &self.tabs[i].focus)
    }

    pub(crate) fn activate(&mut self, active: Option<usize>, cx: &mut Context<Self>) {
        self.set_active(active, TabScroll::RevealActive, cx);
    }

    fn set_active(&mut self, active: Option<usize>, scroll: TabScroll, cx: &mut Context<Self>) {
        self.active = active;
        if let (TabScroll::RevealActive, Some(index)) = (scroll, active) {
            self.scroll.scroll_to_item(index);
        }
        cx.notify();
    }
}

impl Render for FileTabStrip {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        {
            self.render_count += 1;
        }
        self.colors.border_width = border_width(w);
        let handle = &self.scroll;
        // Mouse-down moves focus before the click selects a tab. Revealing the
        // old selection here would move the pressed target out from under the pointer.
        let focused = w.focused(cx).filter(|h| self.focus.contains(h, w));
        if self.last_focus != focused {
            if self.colors.show_focus
                && focused.is_some()
                && let Some(index) = self.active
            {
                handle.scroll_to_item(index);
            }
            self.last_focus = focused;
        }
        let edges = self.edges.clone();
        let scroll = handle.clone();
        let color = self.colors.sidebar_border;
        let last = self.tabs.len().checked_sub(1);
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(
                row()
                    .id(("file-tabs", self.activation))
                    .track_focus(&self.focus)
                    .key_context("TabStrip")
                    .track_scroll(handle)
                    .w_full()
                    .overflow_x_scroll()
                    .gap_1()
                    .debug_selector(|| "File tabs".into())
                    .children(
                        self.tabs
                            .iter()
                            .enumerate()
                            .map(|(i, tab)| self.file_tab(tab, self.active == Some(i), w, cx)),
                    ),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, _| {
                        let viewport = scroll.bounds();
                        let offset = scroll.offset().x;
                        let tolerance = px(1. / w.scale_factor());
                        let clipped = [
                            scroll
                                .bounds_for_item(0)
                                .is_some_and(|b| b.left() + offset < viewport.left() - tolerance),
                            last.and_then(|i| scroll.bounds_for_item(i))
                                .is_some_and(|b| b.right() + offset > viewport.right() + tolerance),
                        ];
                        for (index, clipped) in clipped.into_iter().enumerate() {
                            let opacity = edges[index].opacity(clipped, std::time::Instant::now());
                            if (clipped && opacity < 1.) || (!clipped && opacity > 0.) {
                                w.request_animation_frame();
                            }
                            let width = border_width(w);
                            let x = if index == 0 {
                                bounds.left()
                            } else {
                                bounds.right() - width
                            };
                            w.paint_quad(fill(
                                Bounds::new(
                                    point(x, bounds.top()),
                                    size(width, bounds.size.height),
                                ),
                                theme::separator_color(color).opacity(opacity),
                            ));
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
    }
}

impl FileTabStrip {
    fn tab_label(&self, tab: &TabHeader, active: bool) -> Div {
        let color = if active {
            self.colors.text
        } else {
            self.colors.dim
        };
        label(tab.name.clone(), color)
            .when(self.preview == Some(tab.id), |l| l.italic())
            .debug_selector(|| format!("tab-label-{}", tab.hint))
            .ml(dp(6.))
            .typography(Typography::BodyCompact)
            .whitespace_nowrap()
    }

    #[cfg(test)]
    pub(crate) fn label_is_italic(&self, index: usize) -> bool {
        self.tab_label(&self.tabs[index], self.active == Some(index))
            .text_style()
            .as_ref()
            .and_then(|style| style.font_style)
            == Some(FontStyle::Italic)
    }

    fn file_tab(
        &self,
        tab: &TabHeader,
        active: bool,
        w: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let activation = self.activation;
        let id = tab.id;
        let hint = tab.hint.clone();
        let p = self.colors;
        let focused = tab.focus.contains_focused(w, cx);
        let outline = if p.show_focus && tab.focus.is_focused(w) {
            p.focus_ring()
        } else {
            p.sidebar_border
        };
        let icon = match &tab.icon {
            TabIcon::File { light, dark } => img(if p.dark { dark.clone() } else { light.clone() })
                .size(dp(12.))
                .flex_shrink_0()
                .debug_selector(|| format!("tab-icon-{}", tab.hint))
                .into_any_element(),
            TabIcon::Group { .. } => group_dot(id.0, p).into_any_element(),
        };
        let closable = !matches!(tab.icon, TabIcon::Group { closable: false });
        let close = control(("close-tab", id.0), false, p)
            .tab_stop(active)
            .ml(dp(2.))
            .size(dp(18.))
            .when(!active && !focused, |s| s.invisible())
            .group_hover(tab.group.clone(), |s| s.visible())
            .debug_selector(|| format!("close-{}", tab.hint))
            .child(
                Symbol::Close
                    .icon_at(p.text, 10)
                    .debug_selector(|| format!("tab-close-glyph-{}", tab.hint)),
            )
            .hover_tooltip("Close tab")
            .on_click(cx.listener(move |_, event: &ClickEvent, _, cx| {
                cx.stop_propagation();
                if event.modifiers().control || event.is_right_click() {
                    return;
                }
                cx.emit(TabEvent {
                    activation,
                    action: TabAction::Close {
                        id,
                        keyboard: matches!(event, ClickEvent::Keyboard(_)),
                    },
                });
            }));
        row()
            .id(("source-tab", id.0))
            .group(tab.group.clone())
            .track_focus(&tab.focus.clone().tab_stop(active))
            .debug_selector(|| format!("tab-{}", tab.hint))
            .h(dp(TAB_HEIGHT))
            .pl_2()
            .pr(dp(if closable { 6. } else { 12. }))
            .rounded_full()
            .flex_shrink_0()
            // A neutral hover can be the same shade as the active fill.
            // Keep selection visible without changing the tab's measured width.
            .when(active, |s| {
                s.relative()
                    .bg(rgb(p.surface(Surface::ACTIVE_TAB)))
                    .child(pill_outline(outline, p.border_width))
            })
            .hover(hover_style::tab(active, p))
            .cursor_pointer()
            .child(icon)
            .child(self.tab_label(tab, active))
            .when(closable, |r| r.child(close))
            .hover_tooltip(hint)
            .on_any_mouse_down(context_ui::secondary_click(
                cx,
                move |_, position, _, cx| {
                    cx.emit(TabEvent {
                        activation,
                        action: TabAction::Menu { id, position },
                    });
                },
            ))
            .on_click(cx.listener(move |_, event: &ClickEvent, _, cx| {
                // The confirmation dialog can restore focus between Enter down
                // and up. The active header has nothing left to activate.
                if event.modifiers().control
                    || event.is_right_click()
                    || (active && matches!(event, ClickEvent::Keyboard(_)))
                {
                    return;
                }
                let action = if event.click_count() > 1 {
                    TabAction::Promote(id)
                } else {
                    TabAction::Activate(id)
                };
                cx.emit(TabEvent { activation, action });
            }))
    }
}

fn group_color(id: usize, p: Palette) -> u32 {
    let palette = if p.dark {
        [0x74adff, 0xd2a2ff, 0x51c9a4, 0xffb564, 0xf588ae, 0x70cfde]
    } else {
        [0x3474d4, 0x9857ce, 0x149475, 0xd07818, 0xd64d80, 0x1488a4]
    };
    if id == crate::groups::UNASSIGNED {
        p.dim
    } else {
        palette[(id - 1) % palette.len()]
    }
}

pub(super) fn group_dot(id: usize, p: Palette) -> Div {
    let color = group_color(id, p);
    row()
        .size(dp(12.))
        .flex_shrink_0()
        .justify_center()
        .child(div().size(dp(8.)).rounded_full().bg(rgb(color)))
}

#[cfg(test)]
mod tests {
    use super::{Palette, group_color};
    #[test]
    fn group_colors_cycle_independently_of_the_unassigned_dot() {
        for dark in [false, true] {
            let p = Palette::new("GitHub", dark);
            let colors: std::collections::HashSet<_> =
                (1..=6).map(|id| group_color(id, p)).collect();
            assert_eq!(colors.len(), 6);
            assert_eq!(group_color(7, p), group_color(1, p));
            assert_eq!(group_color(0, p), p.dim);
        }
    }
}
