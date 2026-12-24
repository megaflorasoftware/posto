//! Moving something to where it goes instead of jumping there.

use std::time::{Duration, Instant};

/// How long that takes.
pub const GLIDE: Duration = Duration::from_millis(250);

/// How long the previewed page gets to lay itself out for more room, before it
/// gets that room.
const HEAD_START: Duration = Duration::from_millis(48);

/// A value on its way to a target.
pub struct Glide {
    from: f32,
    started: Instant,
    /// Where it was when last drawn.
    pub value: f32,
}

impl Glide {
    pub fn new(from: f32, now: Instant) -> Self {
        Self {
            from,
            started: now,
            value: from,
        }
    }

    /// One that gives the page more room, so it waits for the page first.
    pub fn making_room(from: f32, now: Instant) -> Self {
        Self::new(from, now + HEAD_START)
    }

    /// Moves it along. Returns `false` once it's there.
    pub fn advance(&mut self, target: f32, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.started);
        let left = 1. - elapsed.as_secs_f32() / GLIDE.as_secs_f32();
        // Fast at first, then slowing down into place.
        self.value = target + (self.from - target) * left.max(0.).powi(3);
        left > 0.
    }
}

/// A pane that slides in from its edge of the window and back out.
#[derive(Default)]
pub struct Slide {
    open: bool,
    glide: Option<Glide>,
}

impl Slide {
    /// Whether it's open, or about to be.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Opens or closes it from wherever it is now, at once unless `glide`.
    pub fn set_open(&mut self, open: bool, glide: bool, now: Instant) {
        if self.open != open {
            let from = self.shown();
            self.open = open;
            self.glide = glide.then(|| match open {
                true => Glide::new(from, now),
                false => Glide::making_room(from, now),
            });
        }
    }

    /// Opens or closes it gradually, but not before `delay`.
    pub fn set_open_after(&mut self, delay: Duration, open: bool, now: Instant) {
        if self.open != open {
            let from = self.shown();
            self.open = open;
            self.glide = Some(Glide::new(from, now + delay));
        }
    }

    /// Moves it along. Returns whether it needs another frame after this.
    pub fn advance(&mut self, now: Instant) -> bool {
        let target = self.target();
        let moving = self
            .glide
            .as_mut()
            .is_some_and(|glide| glide.advance(target, now));
        if !moving {
            self.glide = None;
        }
        moving
    }

    /// How much of it is in the window, from 0 to 1.
    pub fn shown(&self) -> f32 {
        self.glide
            .as_ref()
            .map_or(self.target(), |glide| glide.value)
    }

    fn target(&self) -> f32 {
        if self.open {
            1.
        } else {
            0.
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Slide, GLIDE};
    use std::time::{Duration, Instant};

    #[test]
    fn slides_in_and_back_out() {
        let start = Instant::now();
        let mut slide = Slide::default();
        slide.set_open(true, true, start);
        assert!(slide.is_open() && slide.shown() == 0.);
        assert!(slide.advance(start + GLIDE / 2));
        let midway = slide.shown();
        assert!(midway > 0. && midway < 1.);

        // Turned around, it goes back from where it is.
        slide.set_open(false, true, start + GLIDE / 2);
        assert_eq!(slide.shown(), midway);
        assert!(!slide.advance(start + GLIDE * 2));
        assert_eq!(slide.shown(), 0.);
    }

    #[test]
    fn what_ends_within_the_delay_never_shows() {
        let start = Instant::now();
        let mut slide = Slide::default();
        slide.set_open_after(GLIDE, true, start);
        assert!(slide.advance(start + GLIDE / 2));
        assert_eq!(slide.shown(), 0.);
        slide.set_open_after(Duration::ZERO, false, start + GLIDE / 2);
        slide.advance(start + GLIDE);
        assert_eq!(slide.shown(), 0.);
    }

    #[test]
    fn opens_at_once_without_a_glide() {
        let start = Instant::now();
        let mut slide = Slide::default();
        slide.set_open(true, false, start);
        assert_eq!(slide.shown(), 1.);
        assert!(!slide.advance(start));
    }
}
