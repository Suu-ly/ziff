use super::{CARD_RADIUS, DIFF_BAND_HEIGHT, Palette, Surface, column, row};
use crate::{store::Side, zoom::dp};
use gpui::{prelude::*, *};
use std::{f32::consts::TAU, ops::RangeInclusive, time::Duration};

const CODE_ROW_HEIGHT: f32 = 25.;
const SHORT: f32 = 0.26;
const MEDIUM_SHORT: f32 = 0.40;
const MEDIUM_LONG: f32 = 0.53;
const LONG: f32 = 0.66;
const INDENT: f32 = 24.;
const NESTED_INDENT: f32 = 2. * INDENT;

struct CodeSection {
    lines: &'static [(f32, f32)],
    right_only_rows: RangeInclusive<usize>,
    shortened_right_row: usize,
}

const CODE_SECTIONS: [CodeSection; 3] = [
    CodeSection {
        lines: &[
            (MEDIUM_LONG, 0.),
            (LONG, INDENT),
            (MEDIUM_LONG, INDENT),
            (SHORT, 0.),
        ],
        right_only_rows: 2..=2,
        shortened_right_row: 2,
    },
    CodeSection {
        lines: &[
            (LONG, 0.),
            (MEDIUM_LONG, 0.),
            (MEDIUM_SHORT, INDENT),
            (MEDIUM_LONG, INDENT),
            (SHORT, 0.),
            (LONG, INDENT),
            (MEDIUM_SHORT, NESTED_INDENT),
            (MEDIUM_LONG, NESTED_INDENT),
            (MEDIUM_SHORT, INDENT),
            (MEDIUM_LONG, INDENT),
            (MEDIUM_LONG, 0.),
            (SHORT, 0.),
        ],
        right_only_rows: 5..=7,
        shortened_right_row: 6,
    },
    CodeSection {
        lines: &[
            (MEDIUM_LONG, 0.),
            (LONG, 0.),
            (MEDIUM_LONG, INDENT),
            (MEDIUM_SHORT, INDENT),
            (SHORT, NESTED_INDENT),
            (MEDIUM_LONG, NESTED_INDENT),
            (MEDIUM_SHORT, INDENT),
            (LONG, INDENT),
            (MEDIUM_LONG, 0.),
            (MEDIUM_SHORT, 0.),
            (MEDIUM_LONG, 0.),
            (SHORT, 0.),
        ],
        right_only_rows: 3..=4,
        shortened_right_row: 2,
    },
];

pub(super) struct DiffLayout {
    pub(super) split: bool,
    pub(super) unzoomed_viewport_height: f32,
}

pub(super) const PULSE_PERIOD: Duration = Duration::from_secs(2);

/// Both panes sample the same pulse once per frame.
pub(super) fn ink(p: Palette, elapsed: Duration) -> Hsla {
    let phase = TAU * elapsed.as_secs_f32() / PULSE_PERIOD.as_secs_f32();
    Hsla::from(rgb(p.dim)).opacity(0.19 + 0.045 * phase.cos())
}

fn bar(ink: Hsla) -> Div {
    div().h(dp(11.)).rounded(dp(4.)).bg(ink)
}

pub(super) fn tree(ink: Hsla) -> Div {
    let ink = ink.opacity(0.75);
    column()
        .debug_selector(|| "Startup tree".into())
        .overflow_hidden()
        .min_h_0()
        .flex_1()
        .px_2()
        .pt(dp(4.))
        .children([0.84, 0.84, 0.72, 0.60, 0.72, 0.72].map(|width| {
            row()
                .h(dp(29.))
                .flex_shrink_0()
                .child(bar(ink).w(relative(width)))
        }))
}

fn code_column(section: &CodeSection, rows: usize, side: Option<Side>, ink: Hsla) -> Div {
    column()
        .flex_1()
        .min_w_0()
        .children(section.lines.iter().enumerate().cycle().take(rows).map(
            |(index, &(width, indent))| {
                let left_blank =
                    side == Some(Side::Base) && section.right_only_rows.contains(&index);
                let width = if side == Some(Side::Source) && index == section.shortened_right_row {
                    width - 0.05
                } else {
                    width
                };
                row()
                    .h(dp(CODE_ROW_HEIGHT))
                    .px(dp(23.))
                    .when(!left_blank, |r| {
                        r.child(bar(ink).w(relative(width)).ml(dp(indent)).min_w_0())
                    })
            },
        ))
}

pub(super) fn diff(p: Palette, ink: Hsla, layout: DiffLayout) -> Div {
    let (last, preceding) = CODE_SECTIONS.split_last().unwrap();
    let preceding_rows = preceding
        .iter()
        .map(|section| section.lines.len())
        .sum::<usize>();
    let preceding_height = (1 + CODE_SECTIONS.len()) as f32 * DIFF_BAND_HEIGHT
        + preceding_rows as f32 * CODE_ROW_HEIGHT;
    // The window is taller than the diff pane, so these rows extend beyond its clipping edge.
    let last_rows = last.lines.len().max(
        ((layout.unzoomed_viewport_height - preceding_height) / CODE_ROW_HEIGHT).ceil() as usize,
    );

    column()
        .debug_selector(|| "Startup diff".into())
        .flex_1()
        .min_h_0()
        .overflow_hidden()
        .child(
            div()
                .debug_selector(|| "Startup header".into())
                .h(dp(DIFF_BAND_HEIGHT))
                .flex_shrink_0()
                .rounded_t(dp(CARD_RADIUS))
                .bg(rgb(p.surface(Surface::Header))),
        )
        .children(CODE_SECTIONS.iter().enumerate().map(|(index, section)| {
            let rows = if index == preceding.len() {
                last_rows
            } else {
                section.lines.len()
            };
            let left = layout.split.then_some(Side::Base);
            column()
                .flex_shrink_0()
                .child(
                    div()
                        .debug_selector(|| format!("Startup hidden lines {index}"))
                        .h(dp(DIFF_BAND_HEIGHT))
                        .bg(rgb(p.surface(Surface::HiddenLines))),
                )
                .child(
                    div()
                        .flex()
                        .debug_selector(|| format!("Startup code {index}"))
                        .bg(rgb(p.bg))
                        .child(code_column(section, rows, left, ink))
                        .when(layout.split, |r| {
                            r.child(
                                div()
                                    .w(p.border_width)
                                    .flex_shrink_0()
                                    .bg(rgb(p.comparison_divider())),
                            )
                            .child(
                                code_column(section, rows, Some(Side::Source), ink)
                                    .debug_selector(|| format!("Startup right column {index}")),
                            )
                        }),
                )
        }))
}
