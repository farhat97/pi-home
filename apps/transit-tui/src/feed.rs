//! Freshness bookkeeping for one polled data source (arrivals, alerts, ...).
//! Every source has its own `Feed`, so one failing never blanks another.

use std::time::{Duration, Instant};

/// Predictions older than this are never presented as live.
pub const LIVE_FOR: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Nothing loaded yet; the last error, if any, explains why.
    Waiting(Option<String>),
    Ok,
    /// Showing the last known data after failed polls.
    Stale {
        age: Duration,
    },
    /// The API rejected the request (bad key, unknown station, ...): replaces the data.
    Fatal(String),
}

#[derive(Debug, Clone)]
pub struct Feed<T> {
    data: Option<T>,
    fetched: Option<Instant>,
    failing: bool,
    last_error: Option<String>,
    fatal: Option<String>,
}

impl<T> Default for Feed<T> {
    fn default() -> Self {
        Self {
            data: None,
            fetched: None,
            failing: false,
            last_error: None,
            fatal: None,
        }
    }
}

impl<T> Feed<T> {
    pub fn ok(&mut self, data: T, now: Instant) {
        self.data = Some(data);
        self.fetched = Some(now);
        self.failing = false;
        self.last_error = None;
        self.fatal = None;
    }

    /// A transient failure: keep the last data, mark it stale.
    pub fn network_error(&mut self, msg: String) {
        self.failing = true;
        self.last_error = Some(msg);
    }

    /// The API refused the request; shown instead of data until it recovers.
    pub fn fatal_error(&mut self, msg: String) {
        self.fatal = Some(msg);
        self.last_error = None;
    }

    pub fn data(&self) -> Option<&T> {
        self.data.as_ref()
    }

    pub fn fetched(&self) -> Option<Instant> {
        self.fetched
    }

    pub fn age(&self, now: Instant) -> Option<Duration> {
        self.fetched.map(|t| now.saturating_duration_since(t))
    }

    /// True while the data may be presented as live: loaded, not failing,
    /// and not older than [`LIVE_FOR`].
    pub fn is_live(&self, now: Instant) -> bool {
        !self.failing && self.within_live_window(now)
    }

    /// True while the data is recent enough to show its predictions at all,
    /// even if the latest poll failed (it is then shown as stale, not hidden).
    pub fn within_live_window(&self, now: Instant) -> bool {
        self.age(now).is_some_and(|a| a <= LIVE_FOR)
    }

    pub fn state(&self, now: Instant) -> State {
        if let Some(f) = &self.fatal {
            return State::Fatal(f.clone());
        }
        match (self.data.as_ref(), self.age(now)) {
            (Some(_), Some(age)) if self.failing || age > LIVE_FOR => State::Stale { age },
            (Some(_), _) => State::Ok,
            (None, _) => State::Waiting(self.last_error.clone()),
        }
    }
}

/// `4s`, `3m`, `2h` for a header or stale marker.
pub fn short_age(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..=99 => format!("{s}s"),
        100..=5999 => format!("{}m", s / 60),
        _ => format!("{}h", s / 3600),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifecycle() {
        let t0 = Instant::now();
        let mut f: Feed<u8> = Feed::default();
        assert_eq!(f.state(t0), State::Waiting(None));

        f.network_error("down".into());
        assert_eq!(f.state(t0), State::Waiting(Some("down".into())));

        f.ok(1, t0);
        assert_eq!(f.state(t0 + Duration::from_secs(10)), State::Ok);
        assert!(f.is_live(t0 + Duration::from_secs(10)));

        f.network_error("down".into());
        let later = t0 + Duration::from_secs(40);
        assert_eq!(
            f.state(later),
            State::Stale {
                age: Duration::from_secs(40)
            }
        );
        assert!(!f.is_live(later));
        assert_eq!(f.data(), Some(&1));

        f.ok(2, later);
        assert_eq!(f.state(later), State::Ok);
    }

    #[test]
    fn old_data_is_not_live_even_without_errors() {
        let t0 = Instant::now();
        let mut f = Feed::default();
        f.ok(1, t0);
        let old = t0 + Duration::from_secs(301);
        assert!(!f.is_live(old));
        assert!(matches!(f.state(old), State::Stale { .. }));
    }

    #[test]
    fn fatal_replaces_data_then_recovers() {
        let t0 = Instant::now();
        let mut f = Feed::default();
        f.ok(1, t0);
        f.fatal_error("bad key".into());
        assert_eq!(f.state(t0), State::Fatal("bad key".into()));
        f.ok(2, t0);
        assert_eq!(f.state(t0), State::Ok);
    }

    #[test]
    fn ages() {
        assert_eq!(short_age(Duration::from_secs(4)), "4s");
        assert_eq!(short_age(Duration::from_secs(180)), "3m");
        assert_eq!(short_age(Duration::from_secs(7300)), "2h");
    }
}
