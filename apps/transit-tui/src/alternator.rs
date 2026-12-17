//! Which screen is showing. The rotator sees one app; inside it, screens
//! take turns on a monotonic timer (design D2). Which screen is up never
//! depends on data state, so a screen in an error state still gets its turn
//! and the problem stays visible.

use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Cta,
    Metra,
}

impl Screen {
    pub fn name(self) -> &'static str {
        match self {
            Screen::Cta => "cta",
            Screen::Metra => "metra",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Alternator {
    screens: Vec<Screen>,
    switch: Duration,
    start: Instant,
}

impl Alternator {
    pub fn new(screens: Vec<Screen>, switch: Duration, start: Instant) -> Self {
        assert!(!screens.is_empty() && !switch.is_zero());
        Self {
            screens,
            switch,
            start,
        }
    }

    pub fn active(&self, now: Instant) -> Screen {
        self.screens[self.index(now)]
    }

    /// `(1-based position, count)` for the header, e.g. `1/2`.
    pub fn position(&self, now: Instant) -> (usize, usize) {
        (self.index(now) + 1, self.screens.len())
    }

    fn index(&self, now: Instant) -> usize {
        let elapsed = now.saturating_duration_since(self.start);
        (elapsed.as_secs() / self.switch.as_secs().max(1)) as usize % self.screens.len()
    }

    /// Header title: just the app name for one screen, `name n/m` for several.
    pub fn title(&self, now: Instant) -> String {
        match self.position(now) {
            (_, 1) => format!("transit: {}", self.active(now).name()),
            (i, n) => format!("transit: {} {i}/{n}", self.active(now).name()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(20);

    #[test]
    fn alternates_every_switch_interval() {
        let t0 = Instant::now();
        let a = Alternator::new(vec![Screen::Cta, Screen::Metra], S, t0);
        let at = |s| t0 + Duration::from_secs(s);
        assert_eq!(a.active(at(0)), Screen::Cta);
        assert_eq!(a.active(at(19)), Screen::Cta);
        assert_eq!(a.active(at(20)), Screen::Metra);
        assert_eq!(a.active(at(39)), Screen::Metra);
        assert_eq!(a.active(at(40)), Screen::Cta);
        assert_eq!(a.active(at(1000)), Screen::Cta);
    }

    #[test]
    fn marker_shows_position() {
        let t0 = Instant::now();
        let a = Alternator::new(vec![Screen::Cta, Screen::Metra], S, t0);
        assert_eq!(a.title(t0), "transit: cta 1/2");
        assert_eq!(a.title(t0 + S), "transit: metra 2/2");
    }

    #[test]
    fn single_screen_never_switches() {
        let t0 = Instant::now();
        let a = Alternator::new(vec![Screen::Metra], S, t0);
        for s in [0, 20, 40, 9999] {
            assert_eq!(a.active(t0 + Duration::from_secs(s)), Screen::Metra);
        }
        assert_eq!(a.title(t0), "transit: metra");
        assert_eq!(a.position(t0), (1, 1));
    }

    #[test]
    fn before_start_is_the_first_screen() {
        let t0 = Instant::now();
        let a = Alternator::new(vec![Screen::Cta, Screen::Metra], S, t0 + S);
        assert_eq!(a.active(t0), Screen::Cta);
    }
}
