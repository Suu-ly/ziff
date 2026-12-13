use super::Location;
use crate::viewer::Viewer;
use gpui::{Context, RenderImage, Task};
use std::time::{Duration, Instant};

/// Cumulative frame ends allow a late wakeup to skip directly to the right frame.
#[derive(Default)]
pub(super) struct Timeline(Vec<Duration>);

impl Timeline {
    pub fn new(image: &RenderImage) -> Self {
        if image.frame_count() < 2 {
            return Self::default();
        }
        let mut end = Duration::ZERO;
        Self(
            (0..image.frame_count())
                .map(|i| {
                    end += Duration::from(image.delay(i)).max(Duration::from_millis(10));
                    end
                })
                .collect(),
        )
    }

    pub fn animated(&self) -> bool {
        !self.0.is_empty()
    }

    fn frame(&self, elapsed: Duration) -> (usize, Duration) {
        let period = self.0.last().expect("animated timeline");
        let offset = Duration::from_nanos((elapsed.as_nanos() % period.as_nanos()) as u64);
        let index = self.0.partition_point(|end| *end <= offset);
        (index, self.0[index] - offset)
    }
}

/// A comparison has one logical clock, even when the sides have different frame rates.
/// Only canvases that pass the visibility test restart it during prepaint.
#[derive(Default)]
pub(super) struct Playback {
    pub paused: bool,
    elapsed: Duration,
    running: Option<Instant>,
    wake: Option<(Instant, Task<()>)>,
}

impl Playback {
    #[cfg(test)]
    pub fn running(&self) -> bool {
        self.running.is_some() && self.wake.is_some()
    }

    pub fn suspend(&mut self, now: Instant) {
        if let Some(start) = self.running.take() {
            self.elapsed += now.saturating_duration_since(start);
        }
    }

    pub fn toggle(&mut self, now: Instant) {
        self.suspend(now);
        self.paused = !self.paused;
        self.wake = None;
    }

    pub fn current_frame(&self, timeline: &Timeline) -> usize {
        timeline.frame(self.elapsed).0
    }

    pub fn frame(
        &mut self,
        timeline: &Timeline,
        location: Location,
        active: bool,
        cx: &mut Context<Viewer>,
    ) -> usize {
        let (index, delay) = timeline.frame(self.elapsed);
        if !active || self.paused {
            return index;
        }
        let executor = cx.background_executor().clone();
        let now = executor.now();
        let start = *self.running.get_or_insert(now);
        let deadline = start + delay;
        if self.wake.as_ref().is_none_or(|(due, _)| *due > deadline) {
            let timer = executor.timer(deadline.saturating_duration_since(now));
            self.wake = Some((
                deadline,
                cx.spawn(async move |viewer, cx| {
                    timer.await;
                    let _ = viewer.update(cx, |v, cx| {
                        if let Some(clock) = v.previews.players.get_mut(&location) {
                            clock.wake = None;
                            if clock.running.is_some() {
                                cx.notify();
                            }
                        }
                    });
                }),
            ));
        }
        index
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration as D;

    #[test]
    fn synchronized_sides_have_independent_frame_delays_and_pause_together() {
        let ms = D::from_millis;
        let a = Timeline(vec![ms(40), ms(100)]);
        let b = Timeline(vec![ms(70), ms(90)]);
        let start = Instant::now();
        let mut player = Playback {
            running: Some(start),
            ..Default::default()
        };
        player.toggle(start + ms(60));
        assert!(player.paused);
        assert_eq!(a.frame(player.elapsed), (1, ms(40)));
        assert_eq!(b.frame(player.elapsed), (0, ms(10)));
        player.toggle(start + ms(800));
        assert_eq!(player.elapsed, ms(60));
        player.running = Some(start + ms(800));
        player.suspend(start + ms(840));
        player.suspend(start + ms(1200));
        assert_eq!(a.frame(player.elapsed), (0, ms(40)));
        assert_eq!(b.frame(player.elapsed), (0, ms(60)));
    }
}
