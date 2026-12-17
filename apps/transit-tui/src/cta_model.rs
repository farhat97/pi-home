//! CTA screen model: arrivals grouped by line and direction, with elapsed-time
//! countdown, plus the alerts feed.

use std::time::{Duration, Instant};

use crate::cta_api::{Alert, Arrival, Arrivals, CtaError};
use crate::feed::Feed;

/// Meters appear for arrivals this close.
pub const METER_WITHIN_S: i64 = 600;
/// A row this far past its arrival time is gone.
const GRACE_S: i64 = 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub line: &'static str,
    pub arrow: char,
    pub dest: String,
    /// Seconds until arrival at render time (may be slightly negative).
    pub secs: i64,
    pub due: bool,
    pub delayed: bool,
    pub scheduled: bool,
}

impl Row {
    pub fn minutes(&self) -> i64 {
        (self.secs.max(0)) / 60
    }

    /// 0..=1 fill for rows within [`METER_WITHIN_S`], `None` further out.
    pub fn meter(&self) -> Option<f64> {
        (self.due || self.secs <= METER_WITHIN_S)
            .then(|| (1.0 - self.secs.max(0) as f64 / METER_WITHIN_S as f64).clamp(0.0, 1.0))
    }
}

pub struct CtaModel {
    pub arrivals: Feed<Arrivals>,
    pub alerts: Feed<Vec<Alert>>,
    pub per_direction: usize,
}

pub enum CtaUpdate {
    Arrivals(Result<Arrivals, CtaError>),
    Alerts(Result<Vec<Alert>, CtaError>),
}

impl CtaModel {
    pub fn new(per_direction: usize) -> Self {
        Self {
            arrivals: Feed::default(),
            alerts: Feed::default(),
            per_direction,
        }
    }

    pub fn apply(&mut self, update: CtaUpdate, now: Instant) {
        match update {
            CtaUpdate::Arrivals(Ok(a)) => self.arrivals.ok(a, now),
            CtaUpdate::Arrivals(Err(e)) => record(&mut self.arrivals, e),
            CtaUpdate::Alerts(Ok(a)) => self.alerts.ok(a, now),
            CtaUpdate::Alerts(Err(e)) => record(&mut self.alerts, e),
        }
    }

    pub fn station(&self) -> Option<&str> {
        self.arrivals.data().map(|a| a.station.as_str())
    }

    /// Distinct line labels in the loaded arrivals, in canonical order.
    pub fn lines(&self) -> Vec<&'static str> {
        let mut v: Vec<_> = self
            .arrivals
            .data()
            .map(|a| a.items.iter().map(|x| label(&x.line)).collect())
            .unwrap_or_default();
        v.sort_by_key(|l| line_order(l));
        v.dedup();
        v
    }

    /// Rows grouped by (line, direction), soonest first, limited per group.
    pub fn rows(&self, now: Instant) -> Vec<Row> {
        let (Some(data), Some(fetched)) = (self.arrivals.data(), self.arrivals.fetched()) else {
            return Vec::new();
        };
        let elapsed = now.saturating_duration_since(fetched).as_secs() as i64;
        let mut keyed: Vec<(usize, char, Row)> = data
            .items
            .iter()
            .map(|a| (a, a.eta_secs - elapsed))
            .filter(|(_, secs)| *secs > -GRACE_S)
            .map(|(a, secs)| {
                let lab = label(&a.line);
                let row = Row {
                    line: lab,
                    arrow: arrow(a),
                    dest: a.dest.clone(),
                    secs,
                    due: a.approaching && secs < 120 || secs < 60,
                    delayed: a.delayed,
                    scheduled: a.scheduled,
                };
                (line_order(lab), row.arrow, row)
            })
            .collect();
        // '>' (direction 1) before '<' (direction 5), as in the design mockup.
        keyed.sort_by_key(|k| (k.0, k.1 == '<', k.2.secs));
        let mut out: Vec<Row> = Vec::new();
        let mut count = 0;
        let mut last: Option<(usize, char)> = None;
        for (ord, arrow, row) in keyed {
            if last != Some((ord, arrow)) {
                last = Some((ord, arrow));
                count = 0;
            }
            count += 1;
            if count <= self.per_direction {
                out.push(row);
            }
        }
        out
    }

    /// Alerts to show, most severe first, with the count that did not fit.
    pub fn alert_lines(&self, fit: usize) -> (Vec<&Alert>, usize) {
        let all: Vec<&Alert> = self
            .alerts
            .data()
            .map(|a| a.iter().collect())
            .unwrap_or_default();
        let hidden = all.len().saturating_sub(fit);
        (all.into_iter().take(fit).collect(), hidden)
    }
}

fn record<T>(feed: &mut Feed<T>, e: CtaError) {
    match e {
        CtaError::Network(m) => feed.network_error(m),
        CtaError::Auth(m) => feed.fatal_error(format!("CTA API key error: {m}")),
        CtaError::Station(m) => feed.fatal_error(format!("CTA station error: {m}")),
        // An unrecognized body is treated like an outage: keep what we have.
        CtaError::Decode(m) => feed.network_error(m),
    }
}

fn arrow(a: &Arrival) -> char {
    if a.dir == "5" { '<' } else { '>' }
}

/// Three-letter label for a CTA route code.
pub fn label(rt: &str) -> &'static str {
    match rt.to_ascii_lowercase().as_str() {
        "red" => "RED",
        "blue" => "BLU",
        "brn" | "brown" => "BRN",
        "g" | "green" => "GRN",
        "org" | "orange" => "ORG",
        "p" | "pexp" | "purple" => "PRP",
        "pink" => "PNK",
        "y" | "yellow" => "YEL",
        _ => "???",
    }
}

fn line_order(label: &str) -> usize {
    ["RED", "BLU", "BRN", "GRN", "ORG", "PRP", "PNK", "YEL"]
        .iter()
        .position(|l| *l == label)
        .unwrap_or(99)
}

/// Seconds for tests and views: how long ago the arrivals loaded.
pub fn since(t: Option<Instant>, now: Instant) -> Option<Duration> {
    t.map(|t| now.saturating_duration_since(t))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cta_api::parse_arrivals;
    use crate::feed::State;

    const OK: &str = include_str!("../tests/fixtures/cta/arrivals_ok.json");

    fn loaded(per_direction: usize) -> (CtaModel, Instant) {
        let t0 = Instant::now();
        let mut m = CtaModel::new(per_direction);
        m.apply(CtaUpdate::Arrivals(parse_arrivals(OK, "41320")), t0);
        (m, t0)
    }

    #[test]
    fn grouped_ordered_and_limited() {
        let (m, t0) = loaded(2);
        let rows = m.rows(t0);
        let desc: Vec<_> = rows
            .iter()
            .map(|r| (r.line, r.arrow, r.dest.as_str(), r.minutes()))
            .collect();
        assert_eq!(
            desc,
            vec![
                ("RED", '>', "Howard", 0), // approaching: Due
                ("RED", '>', "Howard", 4),
                ("RED", '<', "95th/Dan Ryan", 4),
                ("BRN", '>', "Kimball", 7),
                ("BRN", '<', "Loop", 13),
            ]
        );
        // Four Red northbound exist; limit 2 keeps the two soonest.
        assert_eq!(
            rows.iter()
                .filter(|r| r.line == "RED" && r.arrow == '>')
                .count(),
            2
        );
    }

    #[test]
    fn limit_is_configurable() {
        let (m, t0) = loaded(4);
        assert_eq!(
            m.rows(t0)
                .iter()
                .filter(|r| r.line == "RED" && r.arrow == '>')
                .count(),
            4
        );
    }

    #[test]
    fn due_flags_and_markers() {
        let (m, t0) = loaded(4);
        let rows = m.rows(t0);
        let due: Vec<_> = rows.iter().filter(|r| r.due).collect();
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].dest, "Howard");
        assert!(rows.iter().any(|r| r.delayed && r.dest == "95th/Dan Ryan"));
        assert!(rows.iter().any(|r| r.scheduled && r.minutes() == 11));
    }

    #[test]
    fn meters_only_within_ten_minutes() {
        let (m, t0) = loaded(4);
        let rows = m.rows(t0);
        let near = rows.iter().find(|r| r.minutes() == 4).unwrap();
        let m4 = near.meter().unwrap();
        let far = rows.iter().find(|r| r.minutes() == 11).unwrap();
        assert_eq!(far.meter(), None);
        let due = rows.iter().find(|r| r.due).unwrap();
        assert!(due.meter().unwrap() > m4, "closer trains fill more");
    }

    #[test]
    fn countdown_between_polls() {
        let (m, t0) = loaded(2);
        // 4-minute arrival, 60 s later with no new poll: about 3 minutes.
        let rows = m.rows(t0 + Duration::from_secs(60));
        let red_north = rows
            .iter()
            .find(|r| r.line == "RED" && r.arrow == '>' && !r.due)
            .unwrap();
        assert_eq!(red_north.minutes(), 3);
        // Long after the arrival time the row disappears instead of going negative.
        let rows = m.rows(t0 + Duration::from_secs(300));
        assert!(rows.iter().all(|r| r.secs > -30));
        assert!(!rows.iter().any(|r| r.dest == "95th/Dan Ryan"));
    }

    #[test]
    fn no_trains_and_waiting() {
        let m = CtaModel::new(2);
        assert!(m.rows(Instant::now()).is_empty());
        assert_eq!(m.arrivals.state(Instant::now()), State::Waiting(None));
        let mut m = CtaModel::new(2);
        m.apply(
            CtaUpdate::Arrivals(Ok(Arrivals {
                station: "Belmont".into(),
                items: vec![],
            })),
            Instant::now(),
        );
        assert!(m.rows(Instant::now()).is_empty());
        assert_eq!(m.arrivals.state(Instant::now()), State::Ok);
    }

    #[test]
    fn errors_classified_into_states() {
        let (mut m, t0) = loaded(2);
        m.apply(
            CtaUpdate::Arrivals(Err(CtaError::Network("down".into()))),
            t0,
        );
        assert!(matches!(m.arrivals.state(t0), State::Stale { .. }));
        assert!(!m.rows(t0).is_empty(), "stale data kept");
        m.apply(CtaUpdate::Arrivals(Err(CtaError::Auth("bad".into()))), t0);
        assert!(matches!(m.arrivals.state(t0), State::Fatal(s) if s.contains("key")));
        m.apply(CtaUpdate::Arrivals(parse_arrivals(OK, "41320")), t0);
        assert_eq!(m.arrivals.state(t0), State::Ok);
        m.apply(
            CtaUpdate::Arrivals(Err(CtaError::Station("41320: x".into()))),
            t0,
        );
        assert!(matches!(m.arrivals.state(t0), State::Fatal(s) if s.contains("41320")));
    }

    #[test]
    fn alerts_failure_is_independent() {
        let (mut m, t0) = loaded(2);
        m.apply(CtaUpdate::Alerts(Err(CtaError::Network("x".into()))), t0);
        assert_eq!(m.arrivals.state(t0), State::Ok);
        assert!(matches!(m.alerts.state(t0), State::Waiting(Some(_))));
    }

    #[test]
    fn alert_lines_and_overflow() {
        let t0 = Instant::now();
        let mut m = CtaModel::new(2);
        let al = |h: &str, s| Alert {
            headline: h.into(),
            lines: vec!["Red".into()],
            severity: s,
        };
        m.apply(
            CtaUpdate::Alerts(Ok(vec![al("a", 3), al("b", 2), al("c", 1)])),
            t0,
        );
        let (shown, hidden) = m.alert_lines(1);
        assert_eq!((shown.len(), hidden), (1, 2));
        assert_eq!(shown[0].headline, "a");
    }

    #[test]
    fn lines_in_canonical_order() {
        let (m, _) = loaded(2);
        assert_eq!(m.lines(), vec!["RED", "BRN"]);
        assert_eq!(m.station(), Some("Belmont"));
    }
}
