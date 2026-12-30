use std::time::{Duration, Instant};

pub const ENTRANCE_DURATION: Duration = Duration::from_millis(150);

pub fn entrance_progress(elapsed: Duration) -> f32 {
    const EASING: Curve = Curve::Cubic {
        x: [0., 0.],
        y: [0., 1.],
    };
    EASING.value((elapsed.as_secs_f64() / ENTRANCE_DURATION.as_secs_f64()).min(1.)) as f32
}

pub const FILTER_DURATION: Duration = Duration::from_millis(300);
pub const CHECK_DURATION: Duration = Duration::from_millis(300);

pub fn check_progress(elapsed: Duration) -> f32 {
    const EASING: Curve = Curve::Cubic {
        x: [0.33, 0.68],
        y: [1., 1.],
    };
    EASING.value((elapsed.as_secs_f64() / CHECK_DURATION.as_secs_f64()).min(1.)) as f32
}

#[test]
fn checkmark_uses_eased_path_length() {
    assert_eq!(check_progress(Duration::ZERO), 0.);
    assert!((check_progress(CHECK_DURATION / 2) - 0.8722).abs() < 0.0001);
    assert_eq!(check_progress(CHECK_DURATION), 1.);
}
pub const NOTE_TRANSFER_DURATION: Duration = Duration::from_millis(300);
pub const PANEL_DURATION: Duration = Duration::from_millis(450);

#[derive(Clone, Copy)]
enum Curve {
    Cubic { x: [f64; 2], y: [f64; 2] },
    Panel,
}

#[expect(
    clippy::approx_constant,
    reason = "These are sampled animation keyframes, including the value 0.3183"
)]
const PANEL_STOPS: [(f64, f64); 22] = [
    (0., 0.),
    (0.03, 0.0072),
    (0.06, 0.0302),
    (0.09, 0.0733),
    (0.11, 0.1174),
    (0.13, 0.1801),
    (0.145, 0.2459),
    (0.157, 0.3183),
    (0.166666, 0.4),
    (0.175, 0.479),
    (0.185, 0.5553),
    (0.195, 0.6125),
    (0.21, 0.6745),
    (0.23, 0.7317),
    (0.255, 0.7814),
    (0.29, 0.8296),
    (0.34, 0.8757),
    (0.41, 0.9173),
    (0.50, 0.9506),
    (0.62, 0.9765),
    (0.78, 0.9936),
    (1., 1.),
];

fn interpolate(value: f64, axes: impl Fn((f64, f64)) -> (f64, f64)) -> f64 {
    let value = value.clamp(0., 1.);
    let right = PANEL_STOPS
        .partition_point(|&stop| axes(stop).0 < value)
        .max(1);
    let (x0, y0) = axes(PANEL_STOPS[right - 1]);
    let (x1, y1) = axes(PANEL_STOPS[right]);
    y0 + (y1 - y0) * (value - x0) / (x1 - x0)
}

fn coordinate(t: f64, [a, b]: [f64; 2]) -> f64 {
    let u = 1. - t;
    3. * u * t * (u * a + t * b) + t * t * t
}
fn invert(value: f64, axis: [f64; 2]) -> f64 {
    if value <= 0. || value >= 1. {
        return value.clamp(0., 1.);
    }
    let (mut low, mut high) = (0., 1.);
    for _ in 0..24 {
        let mid = (low + high) / 2.;
        if coordinate(mid, axis) < value {
            low = mid
        } else {
            high = mid
        }
    }
    (low + high) / 2.
}
impl Curve {
    fn value(self, phase: f64) -> f64 {
        match self {
            Self::Cubic { x, y } => coordinate(invert(phase, x), y),
            Self::Panel => interpolate(phase, |point| point),
        }
    }
    fn phase(self, value: f64) -> f64 {
        match self {
            Self::Cubic { x, y } => coordinate(invert(value, y), x),
            Self::Panel => interpolate(value, |(x, y)| (y, x)),
        }
    }
}

#[derive(Clone, Copy)]
struct Timing {
    duration: Duration,
    curve: Curve,
}
const FILTER_TIMING: Timing = Timing {
    duration: FILTER_DURATION,
    curve: Curve::Panel,
};
const PANEL_TIMING: Timing = Timing {
    duration: PANEL_DURATION,
    curve: Curve::Panel,
};

pub struct Slide {
    enter: Timing,
    exit: Timing,
    started: Instant,
    start_phase: f64,
    open: bool,
}
impl Slide {
    pub fn filters() -> Self {
        Self::new(FILTER_TIMING, FILTER_TIMING, false)
    }
    pub fn note_transfer(open: bool) -> Self {
        Self::timed_panel(open, NOTE_TRANSFER_DURATION)
    }
    pub fn short_panel(open: bool) -> Self {
        Self::timed_panel(open, Duration::from_millis(150))
    }
    pub fn toast() -> Self {
        Self::timed_panel(false, Duration::from_millis(300))
    }
    fn timed_panel(open: bool, duration: Duration) -> Self {
        let timing = Timing {
            duration,
            curve: Curve::Panel,
        };
        Self::new(timing, timing, open)
    }
    pub fn panel(open: bool) -> Self {
        Self::new(PANEL_TIMING, PANEL_TIMING, open)
    }
    pub fn radius() -> Self {
        let timing = Timing {
            duration: CHOICE_DURATION,
            curve: RADIUS_CURVE,
        };
        Self::new(timing, timing, false)
    }
    pub fn is_open(&self) -> bool {
        self.open
    }
    fn new(enter: Timing, exit: Timing, open: bool) -> Self {
        Self {
            enter,
            exit,
            started: Instant::now(),
            start_phase: 1.,
            open,
        }
    }
    fn timing(&self) -> Timing {
        if self.open { self.enter } else { self.exit }
    }
    fn phase(&self, now: Instant) -> f64 {
        (self.start_phase
            + now.saturating_duration_since(self.started).as_secs_f64()
                / self.timing().duration.as_secs_f64())
        .min(1.)
    }
    pub(crate) fn value_at(&self, now: Instant) -> f64 {
        let v = self.timing().curve.value(self.phase(now));
        if self.open { v } else { 1. - v }
    }
    pub fn value(&self) -> f32 {
        self.value_at(Instant::now()) as f32
    }
    pub fn moving(&self) -> bool {
        self.moving_at(Instant::now())
    }
    pub(crate) fn moving_at(&self, now: Instant) -> bool {
        self.phase(now) < 1.
    }
    pub fn finish(&mut self) {
        self.start_phase = 1.;
    }
    pub fn set_animated(&mut self, open: bool, animate: bool) {
        if animate {
            self.set(open);
        } else {
            self.open = open;
            self.finish();
        }
    }
    pub fn set(&mut self, open: bool) {
        self.set_at(open, Instant::now());
    }
    pub(crate) fn set_at(&mut self, open: bool, now: Instant) {
        if self.open == open {
            return;
        }
        let value = self.value_at(now);
        self.open = open;
        // Reverse from the current displacement without a jump.
        self.start_phase = self
            .timing()
            .curve
            .phase(if open { value } else { 1. - value });
        self.started = now;
    }
}

const CHOICE_DURATION: Duration = Duration::from_millis(150);
const RADIUS_CURVE: Curve = Curve::Cubic {
    x: [0.05, 0.],
    y: [0., 1.],
};

pub(crate) type IconMotion = ToggleMotion<150>;
pub(crate) type SwitchMotion = ToggleMotion<300>;

const TOGGLE_CURVE: Curve = Curve::Cubic {
    x: [0.34, 0.64],
    y: [1.56, 1.],
};

#[derive(Default)]
pub(crate) struct ToggleMotion<const MILLIS: u64> {
    target: bool,
    transition: Option<(Instant, f32)>,
}

impl<const MILLIS: u64> ToggleMotion<MILLIS> {
    const DURATION: Duration = Duration::from_millis(MILLIS);

    pub(crate) fn new(target: bool) -> Self {
        Self {
            target,
            transition: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn is_open(&self) -> bool {
        self.target
    }

    pub(crate) fn moving_at(&self, now: Instant) -> bool {
        self.transition
            .is_some_and(|(started, _)| now.saturating_duration_since(started) < Self::DURATION)
    }

    pub(crate) fn value_at(&self, now: Instant) -> f32 {
        let to = f32::from(self.target);
        let Some((started, from)) = self.transition else {
            return to;
        };
        let elapsed = now.saturating_duration_since(started);
        if elapsed >= Self::DURATION {
            return to;
        }
        let phase = elapsed.as_secs_f64() / Self::DURATION.as_secs_f64();
        from + (to - from) * TOGGLE_CURVE.value(phase) as f32
    }

    // The curve overshoots, so reverse from the displayed value.
    pub(crate) fn set_at(&mut self, target: bool, now: Instant) {
        if self.target != target {
            self.transition = Some((now, self.value_at(now)));
            self.target = target;
        }
    }

    pub(crate) fn frame(&mut self, target: bool, now: Instant) -> Option<f32> {
        self.set_at(target, now);
        self.moving_at(now).then(|| self.value_at(now))
    }

    pub(crate) fn snap(&mut self, target: bool) {
        self.target = target;
        self.transition = None;
    }
}

struct RadiusTransition {
    started: Instant,
    from: f32,
    to: f32,
}
impl RadiusTransition {
    fn value(&self, now: Instant) -> f32 {
        let phase = now.saturating_duration_since(self.started).as_secs_f64()
            / CHOICE_DURATION.as_secs_f64();
        self.from + (self.to - self.from) * RADIUS_CURVE.value(phase.min(1.)) as f32
    }
}
#[derive(Default)]
pub struct ChoiceMotion(std::collections::HashMap<String, RadiusTransition>);
impl ChoiceMotion {
    pub fn select_at(&mut self, previous: &str, next: &str, now: Instant) {
        if previous == next {
            return;
        }
        self.0
            .retain(|_, t| now.saturating_duration_since(t.started) < CHECK_DURATION);
        self.transition_at(previous, false, now);
        self.transition_at(next, true, now);
    }
    pub fn transition_at(&mut self, name: &str, selected: bool, now: Instant) {
        let to = if selected { 1. } else { 0. };
        let from = self.0.get(name).map_or(1. - to, |t| t.value(now));
        self.0.insert(
            name.to_owned(),
            RadiusTransition {
                started: now,
                from,
                to,
            },
        );
    }
    pub fn frame(&self, name: &str, selected: bool, now: Instant) -> ChoiceFrame {
        let transition = self.0.get(name);
        ChoiceFrame {
            selected,
            progress: transition.map_or(f32::from(selected), |t| t.value(now)),
            tick_started: transition
                .filter(|t| {
                    selected
                        && t.to == 1.
                        && now.saturating_duration_since(t.started) < CHECK_DURATION
                })
                .map(|t| t.started),
        }
    }
    pub fn moving_at(&self, now: Instant) -> bool {
        self.0
            .values()
            .any(|t| now.saturating_duration_since(t.started) < CHOICE_DURATION)
    }
}

pub struct ChoiceFrame {
    pub selected: bool,
    pub progress: f32,
    pub tick_started: Option<Instant>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn toggle_icons_overshoot_in_both_directions_and_settle_after_150ms() {
        let mut icon = IconMotion::default();
        let t = Instant::now();
        let ms = |n| t + Duration::from_millis(n);
        assert_eq!(icon.frame(false, t), None);
        assert_eq!(icon.frame(true, t), Some(0.));
        assert!((icon.frame(true, ms(75)).unwrap() - 1.0874).abs() < 0.0001);
        assert!(icon.frame(true, ms(149)).is_some());
        assert_eq!(icon.frame(true, ms(150)), None);
        assert_eq!(icon.frame(false, ms(150)), Some(1.));
        assert!((icon.frame(false, ms(225)).unwrap() + 0.0874).abs() < 0.0001);
        assert_eq!(icon.frame(false, ms(300)), None);
    }

    #[test]
    fn reversing_an_icon_preserves_its_position_even_during_overshoot() {
        let mut icon = IconMotion::default();
        let t = Instant::now();
        icon.frame(true, t);
        let reverse = t + IconMotion::DURATION / 2;
        let position = icon.frame(true, reverse);
        assert_eq!(icon.frame(false, reverse), position);
        assert_eq!(icon.frame(false, reverse + IconMotion::DURATION), None);
        assert_eq!(icon.frame(true, reverse + IconMotion::DURATION), Some(0.));
        icon.snap(true);
        assert_eq!(icon.frame(true, reverse + IconMotion::DURATION), None);
    }

    #[test]
    fn only_a_changed_selection_draws_a_tick_for_the_full_checkbox_duration() {
        let mut motion = ChoiceMotion::default();
        let t = Instant::now();
        assert_eq!(motion.frame("a", true, t).tick_started, None);
        motion.select_at("a", "b", t);
        let half = t + CHECK_DURATION / 2;
        motion.select_at("b", "b", half);
        assert_eq!(motion.frame("a", false, half).tick_started, None);
        let selected = motion.frame("b", true, half);
        assert_eq!(selected.progress, 1.);
        assert_eq!(selected.tick_started, Some(t));
        assert_eq!(
            motion.frame("b", true, t + CHECK_DURATION).tick_started,
            None
        );
    }

    #[test]
    fn interrupted_settings_choices_keep_their_displayed_radius() {
        let t = Instant::now();
        let half = t + CHOICE_DURATION / 2;
        let mut motion = ChoiceMotion::default();
        motion.select_at("a", "b", t);
        let b = motion.0["b"].value(half);
        assert!((b - RADIUS_CURVE.value(0.5) as f32).abs() < 0.0001 && b > 0.85);
        motion.select_at("b", "c", half);
        assert_eq!(motion.0["b"].value(half), b);
        let back = half + CHOICE_DURATION / 4;
        let a = motion.0["a"].value(back);
        let c = motion.0["c"].value(back);
        motion.select_at("c", "a", back);
        assert_eq!(motion.0["a"].value(back), a);
        assert_eq!(motion.0["c"].value(back), c);
        assert_eq!(motion.0["a"].value(back + CHOICE_DURATION), 1.);
        assert_eq!(motion.0["b"].value(back + CHOICE_DURATION), 0.);
        assert_eq!(motion.0["c"].value(back + CHOICE_DURATION), 0.);
    }

    #[test]
    fn separator_and_panel_timing() {
        let t = Instant::now();
        let edge = ScrollEdge::default();
        assert_eq!(edge.opacity(false, t), 0.);
        assert_eq!(edge.opacity(true, t), 0.);
        assert_eq!(edge.opacity(true, t + Duration::from_millis(75)), 0.5);
        assert_eq!(edge.opacity(true, t + Duration::from_millis(150)), 1.);
        let exit = t + Duration::from_millis(151);
        assert_eq!(edge.opacity(false, exit), 1.);
        let middle = exit + Duration::from_millis(75);
        assert_eq!(edge.opacity(false, middle), 0.5);
        assert_eq!(edge.opacity(true, middle), 0.5);
        assert_eq!(
            edge.opacity(false, middle + Duration::from_millis(75)),
            0.75
        );
        assert_eq!(edge.opacity(false, middle + Duration::from_millis(225)), 0.);
        let panel = Slide::panel(true);
        assert_eq!(panel.value_at(t), 1.);
        assert_eq!(
            (panel.enter.duration, panel.exit.duration),
            (PANEL_DURATION, PANEL_DURATION)
        );
    }

    #[test]
    fn switches_keep_the_same_overshoot_and_reverse_smoothly_over_300ms() {
        let t = Instant::now();
        let mut toggle = SwitchMotion::new(false);
        toggle.set_at(true, t);
        let midpoint = t + Duration::from_millis(150);
        let before = toggle.value_at(midpoint);
        assert!((before - 1.0874).abs() < 0.0001);
        toggle.set_at(false, midpoint);
        assert!((toggle.value_at(midpoint) - before).abs() < 0.00001);
        assert!(toggle.value_at(midpoint + Duration::from_millis(150)) < 0.);
        assert!(toggle.moving_at(midpoint + Duration::from_millis(299)));
        let end = midpoint + Duration::from_millis(300);
        assert!(!toggle.moving_at(end));
        assert_eq!(toggle.value_at(end), 0.);
    }
    #[test]
    fn panel_curve_interpolates_every_segment() {
        for stops in PANEL_STOPS.windows(2) {
            let [(a, first), (b, last)] = [stops[0], stops[1]];
            for t in [0., 0.25, 0.5, 1.] {
                let phase = a + (b - a) * t;
                let value = first + (last - first) * t;
                assert!((Curve::Panel.value(phase) - value).abs() < 1e-9);
                assert!((Curve::Panel.phase(value) - phase).abs() < 1e-9);
            }
        }
    }
    #[test]
    fn direction_and_reversal() {
        for mut slide in [
            Slide::filters(),
            Slide::short_panel(false),
            Slide::note_transfer(false),
            Slide::panel(false),
        ] {
            let t = Instant::now();
            let d = slide.enter.duration;
            slide.set_at(true, t);
            let opening = slide.value_at(t + d / 2);
            assert!((opening - 0.9506).abs() < 0.00001);
            assert_eq!(slide.value_at(t + d), 1.);
            slide.set_at(false, t + d);
            let early = t + d + slide.exit.duration.mul_f64(0.166666);
            let expected = 0.6;
            assert!((slide.value_at(early) - expected).abs() < 0.00001);
            let midway = t + d + slide.exit.duration / 2;
            let closing = slide.value_at(midway);
            let expected = 1. - 0.9506;
            assert!((closing - expected).abs() < 0.00001);
            assert_eq!(slide.value_at(t + d + slide.exit.duration), 0.);
            slide.set_at(true, midway);
            assert!((slide.value_at(midway) - closing).abs() < 0.00001);
            assert_eq!(slide.value_at(midway + d), 1.);
        }
    }
}

#[derive(Clone, Copy)]
struct EdgeFade {
    started: Instant,
    from: f32,
    scrolled: bool,
}
pub(crate) fn fade_progress(started: Instant, now: Instant) -> f32 {
    (now.saturating_duration_since(started).as_secs_f32() / 0.150).min(1.)
}

impl EdgeFade {
    fn opacity(self, now: Instant) -> f32 {
        let t = fade_progress(self.started, now);
        let to = if self.scrolled { 1. } else { 0. };
        self.from + (to - self.from) * t
    }
}

/// Each viewport keeps its own transition across render frames.
#[derive(Clone, Default)]
pub struct ScrollEdge(std::rc::Rc<std::cell::Cell<Option<EdgeFade>>>);

impl ScrollEdge {
    #[cfg(test)]
    pub fn scrolled(&self) -> bool {
        self.0.get().is_some_and(|fade| fade.scrolled)
    }
    pub fn opacity(&self, scrolled: bool, now: Instant) -> f32 {
        let previous = self.0.get();
        let value = previous.map_or(0., |fade| fade.opacity(now));
        if previous.is_some_and(|fade| fade.scrolled) != scrolled {
            self.0.set(Some(EdgeFade {
                started: now,
                from: value,
                scrolled,
            }));
        }
        value
    }
}
