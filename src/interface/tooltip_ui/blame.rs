use super::*;
use crate::blame::Attribution;
use std::{cell::Cell, sync::Arc};

const CARD_WIDTH: f32 = 368.;
const CARD_PADDING: f32 = 16.;
const SHA_PADDING_X: f32 = 4.;
const FOOTER_GAP: f32 = 8.;
const AUTHOR_ICON_SIZE: u8 = 12;
const DETAIL_GAP: f32 = 4.;

// Shape at the final size before Entrance scales the window's rem. Keeping
// the wrap width and font size fixed lets GPUI reuse its cached line layouts.
struct CardText<'a> {
    window: &'a Window,
    theme: &'a Theme,
    palette: Palette,
    content_width: Pixels,
    scale: f32,
}

enum Field {
    Subject,
    Message,
    Detail(Pixels),
    Sha,
}

impl CardText<'_> {
    fn measure(&self, value: &str, field: Field) -> WrappedText {
        let rem = self.window.rem_size();
        let p = self.palette;
        let family = &self.theme.font_family;
        let (family, role, color, limit) = match field {
            Field::Subject => (
                family,
                Typography::BodyMedium,
                p.text,
                Some(self.content_width),
            ),
            Field::Message => (
                family,
                Typography::BodySmall,
                p.dim,
                Some(self.content_width),
            ),
            Field::Detail(width) => (family, Typography::BodySmall, p.dim, Some(width)),
            Field::Sha => (&self.theme.mono_font_family, Typography::Code, p.dim, None),
        };
        let metrics = role.at_rem(rem);
        let style = TextStyle {
            font_family: family.clone(),
            font_weight: metrics.weight,
            color: rgb(color).into(),
            ..TextStyle::default()
        };
        let lines = self
            .window
            .text_system()
            .shape_text(
                value.to_owned().into(),
                metrics.size,
                &[style.to_run(value.len())],
                limit,
                None,
            )
            .unwrap_or_default();
        WrappedText::new(lines.into_vec(), metrics.line_height)
    }

    fn label(&self, text: WrappedText) -> Div {
        let width = text.size.width * self.scale;
        text.element(self.scale).w(width).flex_shrink_0()
    }

    fn details(&self, commit: &Attribution, sha_width: Pixels) -> Div {
        // Only the leading SHA padding takes up space inside the content area.
        let rem = self.window.rem_size();
        let icon_size = f32::from(AUTHOR_ICON_SIZE);
        let reserved =
            sha_width + dp(FOOTER_GAP + SHA_PADDING_X + icon_size + DETAIL_GAP).to_pixels(rem);
        let available = (self.content_width - reserved).max(px(1.));
        let author = self.measure(&commit.author, Field::Detail(available));
        let date = self.measure(
            &format!("({})", commit.author_time()),
            Field::Detail(available),
        );
        let inline =
            author.size.width + dp(DETAIL_GAP).to_pixels(rem) + date.size.width <= available;
        let details = if inline {
            row().gap(dp(DETAIL_GAP))
        } else {
            column()
        };
        let icon = Symbol::User
            .icon_at(self.palette.dim, AUTHOR_ICON_SIZE)
            .mt(dp(
                (Typography::BodySmall.style().line_height - icon_size) / 2.
            ))
            .debug_selector(|| "Blame author icon".into());
        row()
            .debug_selector(|| "Blame details".into())
            .items_start()
            .gap(dp(DETAIL_GAP))
            .min_w_0()
            .flex_1()
            .child(icon)
            .child(
                details
                    .min_w_0()
                    .flex_1()
                    .child(self.label(author).debug_selector(|| "Blame author".into()))
                    .child(self.label(date).debug_selector(|| "Blame date".into())),
            )
    }
}

fn message_skeleton(p: Palette) -> impl IntoElement {
    let bars = column()
        .debug_selector(|| "Blame message skeleton".into())
        .py(dp(5.))
        .gap(dp(10.))
        .children([0.95, 0.63].map(|width| {
            div()
                .w(relative(width))
                .h_2()
                .rounded(dp(4.))
                .bg(rgb(p.dim))
        }));
    skeleton::animated(bars, skeleton::DEFAULT_OPACITY)
}

#[derive(Clone, PartialEq)]
pub(super) struct Blame {
    viewer: WeakEntity<Viewer>,
    // Working-tree snapshots have synthetic metadata that should never be shown.
    commit: Option<Arc<Attribution>>,
}

pub(in crate::interface) fn with_blame(
    bar: Div,
    commit: Option<Arc<Attribution>>,
    p: Palette,
    cx: &Context<Viewer>,
) -> Div {
    let caption = match &commit {
        Some(commit) => format!("{} ({})", commit.author, commit.relative_date()),
        None => crate::git::WORKTREE_LABEL.to_owned(),
    };
    let control = div()
        .id("line-blame")
        .debug_selector(|| "Line blame".into())
        .min_w_0()
        .child(label(caption, p.dim).text_right().truncate());
    // Anchor to the padded pill, including any worktree beside the label.
    bind(
        bar.child(control),
        Content::Blame(Blame {
            viewer: cx.weak_entity(),
            commit,
        }),
    )
}

pub(super) struct Popup {
    blame: Blame,
    opening: Opening,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    scroll: ScrollHandle,
    pub(super) footer_edge: crate::motion::ScrollEdge,
    _load: Option<Task<()>>,
}

impl Blame {
    pub(super) fn needs_body(&self) -> bool {
        self.commit
            .as_ref()
            .is_some_and(|commit| commit.needs_body())
    }

    pub(super) fn open(&self, opening: Opening, w: &mut Window, cx: &mut App) -> Popup {
        Popup {
            blame: self.clone(),
            opening,
            bounds: Rc::default(),
            scroll: ScrollHandle::new(),
            footer_edge: Default::default(),
            _load: self.load_body(w, cx),
        }
    }

    fn load_body(&self, w: &Window, cx: &App) -> Option<Task<()>> {
        let commit = self
            .commit
            .as_ref()
            .filter(|commit| commit.needs_body())?
            .clone();
        let root = self.viewer.upgrade()?.read(cx).review.root.clone();
        let read = cx.background_spawn(async move { commit.load_body(&root) });
        Some(w.spawn(cx, async move |cx| {
            read.await;
            let _ = cx.update(|w, _| w.refresh());
        }))
    }

    fn sha_button(&self, sha: &str, label: Div, p: Palette) -> Stateful<Div> {
        let viewer = self.viewer.clone();
        let full = SharedString::from(sha.to_owned());
        div()
            .id("copy-commit-sha")
            .debug_selector(|| "Blame SHA".into())
            .flex_shrink_0()
            .cursor_pointer()
            .rounded(dp(4.))
            .px(dp(SHA_PADDING_X))
            .py(dp(2.))
            .mt(dp(-2.))
            .mr(dp(-SHA_PADDING_X))
            .mb(dp(-2.))
            .hover(hover_style::control(false, p))
            .child(label)
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                let _ = viewer.update(cx, |v, cx| {
                    if Scope::current(v) == Scope::Workspace {
                        v.copy_commit_sha(full.clone(), cx);
                    }
                });
            })
    }

    fn metadata(&self, commit: &Attribution, text: &CardText) -> Div {
        let sha = text.measure(commit.sha.get(..7).unwrap_or(&commit.sha), Field::Sha);
        row()
            .items_end()
            .w_full()
            .px(dp(CARD_PADDING))
            .pt_3()
            .pb(dp(CARD_PADDING))
            .gap(dp(FOOTER_GAP))
            .child(text.details(commit, sha.size.width))
            .child(self.sha_button(&commit.sha, text.label(sha), text.palette))
    }

    fn text(&self, layout: &CardText) -> Div {
        let title = self
            .commit
            .as_ref()
            .map_or(crate::git::WORKTREE_LABEL, |commit| commit.subject.as_str());
        let message = |body: &str| {
            layout
                .measure(body, Field::Message)
                .element(layout.scale)
                .debug_selector(|| "Blame message".into())
        };
        column()
            .w_full()
            .px(dp(CARD_PADDING))
            .pt(dp(CARD_PADDING))
            .when(self.commit.is_none(), |text| text.pb(dp(CARD_PADDING)))
            .gap_1()
            .flex_shrink_0()
            .child(
                layout
                    .measure(title, Field::Subject)
                    .element(layout.scale)
                    .debug_selector(|| "Blame subject".into()),
            )
            .map(|text| match &self.commit {
                Some(commit) if commit.needs_body() => text.child(message_skeleton(layout.palette)),
                Some(commit) => text.children(commit.body().map(message)),
                None => text.child(message("This line was changed in the working tree.")),
            })
    }
}

impl Popup {
    fn footer(&self, commit: &Attribution, layout: &CardText) -> Div {
        let scroll = self.scroll.clone();
        let p = layout.palette;
        let separator = fading_separator(
            &self.footer_edge,
            move || scroll.max_offset().height + scroll.offset().y > px(0.),
            p.border,
            p.border_width,
        );
        div()
            .debug_selector(|| "Blame footer".into())
            .relative()
            .flex_shrink_0()
            .child(self.blame.metadata(commit, layout))
            .child(separator.top_0())
    }

    fn card(&self, layout: &CardText) -> Stateful<Div> {
        column()
            .id("blame-card")
            .debug_selector(|| "Hover tooltip".into())
            .relative()
            .bg(rgb(layout.palette.surface(Surface::Menu)))
            .occlude()
            .child(
                column()
                    .id("blame-message")
                    .debug_selector(|| "Blame viewport".into())
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(self.blame.text(layout)),
            )
            .when_some(self.blame.commit.as_ref(), |card, commit| {
                card.child(self.footer(commit, layout))
            })
    }

    pub(super) fn contains(&self, point: Point<Pixels>, margin: Pixels) -> bool {
        self.bounds.get().dilate(margin).contains(&point)
    }

    pub(super) fn draw(
        &self,
        anchor: Bounds<Pixels>,
        floating: bool,
        w: &mut Window,
        cx: &mut App,
    ) {
        let Some(viewer) = self.blame.viewer.upgrade() else {
            return;
        };
        let viewer = viewer.read(cx);
        // At high zoom the document can extend beyond its visible viewport.
        let anchor = anchor.intersect(&w.content_mask().bounds);
        if anchor.is_empty() {
            return;
        }
        let p = viewer.colors.for_menu();
        let zoom = viewer.state.zoom;
        let entrance = Entrance::for_opening(
            "blame-entry",
            floating && matches!(self.opening, Opening::Delayed),
            w,
            cx,
        );
        let margin = w.rem_size() * 0.5;
        let width = zoom
            .px(CARD_WIDTH)
            .min(anchor.right() - margin)
            .max(anchor.size.width);
        let max_height = (w.viewport_size().height * 0.65)
            .min(anchor.top() - popup_ui::control_gap(w.rem_size()) - margin)
            .max(px(1.));
        let bounds = self.bounds.clone();
        let layout = CardText {
            window: w,
            theme: Theme::global(cx),
            palette: p,
            content_width: (width - zoom.px(2. * CARD_PADDING)).max(px(1.)),
            scale: entrance.scale,
        };
        let card = self
            .card(&layout)
            .w((width * entrance.scale).max(anchor.size.width))
            .max_h(max_height * entrance.scale)
            .child(
                canvas(move |rect, _, _| bounds.set(rect), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            );
        let panel = card.rounded(dp(12.)).shadow(Elevation::Menu.shadows(zoom));
        // Draw outside the attribution pill's clipping region, above the document.
        let mut overlay = div()
            .size_full()
            .child(entrance.panel(panel, Placement::AboveEnd(anchor)))
            .into_any_element();
        overlay.layout_as_root(w.viewport_size().into(), w, cx);
        w.defer_draw(overlay, Point::default(), 0);
    }
}
