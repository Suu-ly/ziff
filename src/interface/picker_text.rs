//! Measure only visible picker labels, at the final font size and width.
//! The cache belongs to the open popup and never includes animation progress.
use super::*;
use crate::zoom::Zoom;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(PartialEq, Eq, Hash)]
pub(super) struct LabelKey {
    text: SharedString,
    family: &'static str,
    style: typography::Metrics<Pixels>,
    color: u32,
    limit: Option<Pixels>,
}

type Cache = Rc<RefCell<HashMap<LabelKey, Rc<ShapedLine>>>>;

#[derive(Clone)]
pub(super) struct PickerText {
    cache: Cache,
    family: &'static str,
    zoom: Zoom,
    scale: f32,
}

pub(super) struct Label {
    line: Rc<ShapedLine>,
    height: Pixels,
    scale: f32,
}

impl PickerText {
    pub fn new(view: &Viewer, scale: f32, w: &mut Window) -> Self {
        let cache = w.with_global_id("picker-lines".into(), |id, w| {
            w.with_element_state(id, |old: Option<Cache>, _| {
                let cache = old.unwrap_or_default();
                (cache.clone(), cache)
            })
        });
        Self {
            cache,
            family: view.state.interface_font.family(),
            zoom: view.state.zoom,
            scale,
        }
    }

    pub fn label(&self, value: impl Into<SharedString>, color: u32) -> LabelKey {
        self.styled_label(value, color, Typography::BodyCompact)
    }

    pub fn styled_label(
        &self,
        value: impl Into<SharedString>,
        color: u32,
        role: Typography,
    ) -> LabelKey {
        let text = value.into();
        LabelKey {
            text: if text.contains(['\n', '\r']) {
                text.replace(['\n', '\r'], " ").into()
            } else {
                text
            },
            family: self.family,
            style: role.resolve(self.zoom),
            color,
            limit: None,
        }
    }

    pub fn prepare(&self, key: LabelKey, w: &Window) -> Label {
        let mut cache = self.cache.borrow_mut();
        // Eight visible commits plus overscan and the measurement row fit here.
        if cache.len() >= 128 && !cache.contains_key(&key) {
            cache.clear();
        }
        let height = key.style.line_height;
        let line = cache
            .entry(key)
            .or_insert_with_key(|key| {
                let mut run = w.text_style().to_run(key.text.len());
                run.font = font(key.family);
                run.font.weight = key.style.weight;
                run.color = rgb(key.color).into();
                let full = w.text_system().shape_line(
                    key.text.clone(),
                    key.style.size,
                    std::slice::from_ref(&run),
                    None,
                );
                Rc::new(match key.limit {
                    None => full,
                    Some(width) => Viewer::fit_filename(&full, run, width, w),
                })
            })
            .clone();
        Label {
            line,
            scale: self.scale,
            height,
        }
    }

    // Action rows have room for a title and up to two lines of detail.
    pub fn action_detail(
        &self,
        lines: [&'static str; 2],
        color: u32,
        width: Pixels,
        w: &Window,
    ) -> (Div, Option<SharedString>) {
        let full: SharedString = lines.join(" ").into();
        let single = self.prepare(self.label(full.clone(), color), w);
        if single.width() <= width {
            return (single.element(), None);
        }
        let mut body = column();
        let mut truncated = false;
        for line in lines {
            let label = self.prepare(self.label(line, color).fit(width), w);
            truncated |= label.truncated(line);
            body = body.child(label.element());
        }
        (body, truncated.then_some(full))
    }

    pub fn line_counts(
        &self,
        counts: Option<Option<(usize, usize)>>,
        p: Palette,
        highlighted: bool,
        w: &Window,
    ) -> (Div, Pixels) {
        let fixed = |value: String, color| self.prepare(self.label(value, color), w);
        match counts {
            Some(Some((added, removed))) => {
                let added = fixed(format!("+{added}"), p.addition().ink);
                let removed = fixed(format!("−{removed}"), p.deletion().ink);
                let extent = added.width() + self.zoom.px(8.) + removed.width();
                (
                    row()
                        .gap_2()
                        .child(added.element())
                        .child(removed.element()),
                    extent,
                )
            }
            Some(None) => {
                let warning = p.warning_on(p.row_hover(highlighted));
                let message = fixed("Counts unavailable".into(), warning);
                let extent = self.zoom.px(20.) + message.width();
                (
                    row()
                        .gap_2()
                        .child(Symbol::AlertTriangle.icon(warning))
                        .child(message.element()),
                    extent,
                )
            }
            None => {
                let pending = fixed("…".into(), p.dim);
                let extent = pending.width();
                (pending.element(), extent)
            }
        }
    }

    pub fn placeholder(&self, hint: &'static str, color: u32, width: Pixels, w: &Window) -> Div {
        let key = self
            .styled_label(hint, color, Typography::BodySmall)
            .fit(width - self.zoom.px(2. * INPUT_INSET));
        let placeholder = self.prepare(key, w);
        row().absolute().inset_0().px(dp(INPUT_INSET)).child(
            placeholder
                .element()
                .debug_selector(|| "Picker placeholder".into()),
        )
    }

    pub fn message(
        &self,
        message: &str,
        severity: Option<Severity>,
        width: Pixels,
        p: Palette,
        w: &Window,
    ) -> (Div, Pixels) {
        let style = Typography::BodySmall.resolve(self.zoom);
        let mut run = w.text_style().to_run(message.len());
        run.font = font(self.family);
        run.font.weight = style.weight;
        run.color = rgb(severity.map_or(p.dim, |level| level.color(p))).into();
        let inset = self.zoom.px(2. * INPUT_INSET
            + if severity.is_some() {
                NOTICE_TEXT_INSET
            } else {
                0.
            });
        let lines = w
            .text_system()
            .shape_text(
                message.to_owned().into(),
                style.size,
                &[run],
                Some((width - inset).max(px(1.))),
                None,
            )
            .unwrap_or_default();
        let text = popup_ui::WrappedText::new(lines.into_vec(), style.line_height);
        let total = text.size.height;
        let body = text.element(self.scale);
        let body = match severity {
            Some(level) => notice_body(level, body, Typography::BodySmall, p, None),
            None => body.debug_selector(|| "Picker message".into()),
        };
        const BOTTOM_PADDING: f32 = 8.;
        (
            column()
                .w_full()
                .px(dp(INPUT_INSET))
                .pb(dp(BOTTOM_PADDING))
                .child(body),
            total + self.zoom.px(BOTTOM_PADDING),
        )
    }
}

impl LabelKey {
    pub fn fit(mut self, width: Pixels) -> Self {
        self.limit = Some(width.max(px(0.)));
        self
    }
}

impl Label {
    pub fn truncated(&self, original: &str) -> bool {
        self.line.text.as_ref() != original
    }

    pub fn width(&self) -> Pixels {
        self.line.width.ceil()
    }

    pub fn element(self) -> Div {
        let width = self.width() * self.scale;
        let Self {
            line,
            height,
            scale,
        } = self;
        div().w(width).h(height * scale).flex_shrink_0().child(
            canvas(
                |_, _, _| (),
                move |bounds, _, w, cx| {
                    let height = height * scale;
                    let origin = point(bounds.left(), bounds.center().y - height * 0.5);
                    let frame = (scale != 1.).then(|| {
                        let mut projected = line.as_ref().clone();
                        *projected = popup_ui::scaled_layout(&line, scale);
                        projected
                    });
                    let _ = frame.as_ref().unwrap_or(&line).paint(origin, height, w, cx);
                },
            )
            .size_full(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{InterfaceFont, PickerText, Rc, TestAppContext, Typography, Zoom, popup_ui, px};
    use std::time::Duration;

    #[gpui::test]
    fn picker_labels_reuse_final_glyphs_and_ellipsis_during_entry(cx: &mut TestAppContext) {
        cx.update(|cx| crate::fonts::register(cx).unwrap());
        let cx = cx.add_empty_window();
        cx.update(|w, _| {
            let mut text = PickerText {
                cache: Default::default(),
                family: InterfaceFont::GoogleSans.family(),
                zoom: Zoom::default(),
                scale: 1.,
            };
            for title in [
                "packages/長い名前/components/a-really-long-filename.tsx",
                "origin/feature/prepare-animated-picker-content",
                "9ac4541 · Fixes an exceptionally long commit subject",
            ] {
                let key = || {
                    text.styled_label(title, 0xffffff, Typography::LabelMedium)
                        .fit(px(137.))
                };
                let original = text.prepare(key(), w);
                assert_eq!(original.line.font_size, text.zoom.px(12.));
                assert_eq!(original.height, text.zoom.px(16.));
                assert!(original.line.text.ends_with('…'));
                let regular = text.prepare(text.label(title, 0xffffff).fit(px(137.)), w);
                assert!(!Rc::ptr_eq(&original.line, &regular.line));
                let placeholder = text.prepare(
                    text.styled_label(title, 0xffffff, Typography::BodySmall)
                        .fit(px(137.)),
                    w,
                );
                assert_eq!(placeholder.height, text.zoom.px(18.));
                for ms in [0, 75, 149, 150, 200] {
                    let scale =
                        0.97 + 0.03 * crate::motion::entrance_progress(Duration::from_millis(ms));
                    let current = PickerText {
                        scale,
                        ..text.clone()
                    }
                    .prepare(key(), w);
                    assert!(Rc::ptr_eq(&current.line, &original.line));
                    let frame = popup_ui::scaled_layout(&current.line, scale);
                    for (run, source) in frame.runs.iter().zip(&original.line.runs) {
                        assert_eq!(run.glyphs.len(), source.glyphs.len());
                        for (glyph, old) in run.glyphs.iter().zip(&source.glyphs) {
                            assert_eq!(glyph.position, old.position * scale);
                            assert_eq!((glyph.id, glyph.index), (old.id, old.index));
                        }
                    }
                }
                let wide = text.prepare(
                    text.styled_label(title, 0xffffff, Typography::LabelMedium)
                        .fit(px(950.)),
                    w,
                );
                assert_eq!(wide.line.text.as_str(), title);
                text.zoom = text.zoom.stepped(1);
                let resized = text.prepare(
                    text.styled_label(title, 0xffffff, Typography::LabelMedium)
                        .fit(px(137.)),
                    w,
                );
                assert_ne!(resized.line.font_size, original.line.font_size);
            }
        })
    }
}
