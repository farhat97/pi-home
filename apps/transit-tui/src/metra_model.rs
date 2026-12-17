//! Metra screen model: scheduled departures joined with realtime updates.

use std::collections::HashSet;
use std::time::Instant;

use crate::feed::{Feed, State};
use crate::gtfs::ScheduleIndex;
use crate::metra_api::{MetraAlert, MetraError, TripUpdates};
use crate::timefmt::{chicago_clock, chicago_date, gtfs_local_to_unix};

/// How far ahead departures are listed.
pub const WINDOW_AHEAD_S: i64 = 6 * 3600;
/// Largest gap between a trip's scheduled time and an undated update for it
/// to be the same run (the same trip repeats every service day).
const SAME_RUN_S: i64 = 12 * 3600;
/// A departure this far past is gone.
const GRACE_S: i64 = 60;
/// 2026-01-01T00:00:00Z: a clock earlier than this has certainly not been set.
pub const CLOCK_FLOOR: i64 = 1_767_225_600;
/// Largest believable gap between the Pi's clock and the feed's timestamp.
pub const CLOCK_TOLERANCE_S: i64 = 900;

/// One upcoming departure at the stop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dep {
    pub trip_id: String,
    pub route: String,
    pub headsign: String,
    pub dir: u8,
    /// Scheduled departure, Unix seconds.
    pub sched: i64,
    /// Predicted departure when the feed has one.
    pub pred: Option<i64>,
}

impl Dep {
    pub fn effective(&self) -> i64 {
        self.pred.unwrap_or(self.sched)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Departures {
    pub deps: Vec<Dep>,
    /// Canceled (or stop-skipping) trips that would otherwise have been listed.
    pub canceled: usize,
}

/// Joins the schedule with the feed for the next few hours around `now`.
pub fn assemble(idx: &ScheduleIndex, updates: Option<&TripUpdates>, now: i64) -> Departures {
    let mut out = Departures::default();
    let (today, wd) = chicago_date(now);
    let days = [
        (chicago_date(now - 86_400).0, (wd + 6) % 7),
        (today, wd),
        (chicago_date(now + 86_400).0, (wd + 1) % 7),
    ];
    let mut seen = HashSet::new();
    for dep in &idx.deps {
        for (date, weekday) in &days {
            if !idx.runs_on(&dep.service_id, date, *weekday) {
                continue;
            }
            let Some(sched) = gtfs_local_to_unix(date, &dep.time) else {
                continue;
            };
            if !seen.insert((dep.trip_id.as_str(), date.as_str())) {
                continue;
            }
            let in_window = |t: i64| t > now - GRACE_S && t <= now + WINDOW_AHEAD_S;
            // An update without a start date must not leak onto the same trip's
            // run on another service day: it only fits the day whose time is near.
            let info = updates.and_then(|u| {
                u.trips.iter().find(|t| {
                    t.trip_id == dep.trip_id
                        && match t.start_date.as_deref() {
                            Some(d) => d == date,
                            None => {
                                t.predicted
                                    .map_or((sched - now).abs(), |p| (p - sched).abs())
                                    <= SAME_RUN_S
                            }
                        }
                })
            });
            if let Some(i) = info
                && (i.canceled || i.skipped)
            {
                if in_window(sched) {
                    out.canceled += 1;
                }
                continue;
            }
            let pred = info.and_then(|i| i.predicted.or(i.delay.map(|d| sched + d)));
            if !in_window(pred.unwrap_or(sched)) {
                continue;
            }
            out.deps.push(Dep {
                trip_id: dep.trip_id.clone(),
                route: idx.route_name(&dep.route_id),
                headsign: dep.headsign.clone(),
                dir: dep.dir,
                sched,
                pred,
            });
        }
    }
    out.deps
        .sort_by_key(|d| (d.dir, d.effective(), d.trip_id.clone()));
    out
}

/// The Pi has no RTC, so its clock can be wrong right after boot.
pub fn clock_trusted(wall: i64, feed_time: Option<i64>) -> bool {
    wall >= CLOCK_FLOOR && feed_time.is_none_or(|f| (wall - f).abs() <= CLOCK_TOLERANCE_S)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowView {
    /// `7:42a`, the scheduled time.
    pub clock: String,
    pub minutes: i64,
    pub due: bool,
    /// Whole minutes late, 0 when on time.
    pub delay_min: i64,
    /// No live prediction for this trip.
    pub scheduled_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub inbound: bool,
    pub headsign: String,
    pub route: String,
    pub rows: Vec<RowView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub state: State,
    pub stop_name: Option<String>,
    pub routes: Vec<String>,
    pub groups: Vec<Group>,
    pub canceled: usize,
    pub clock_untrusted: bool,
    /// Schedule trips exist but none are left today/soon.
    pub empty: bool,
}

pub enum MetraUpdate {
    /// `Ok(None)` means "keep the current schedule".
    Schedule(Result<Option<ScheduleIndex>, MetraError>),
    Updates(Result<TripUpdates, MetraError>),
    Alerts(Result<Vec<MetraAlert>, MetraError>),
}

pub struct MetraModel {
    pub schedule: Feed<ScheduleIndex>,
    pub updates: Feed<TripUpdates>,
    pub alerts: Feed<Vec<MetraAlert>>,
    pub per_direction: usize,
    pub stop_id: String,
}

impl MetraModel {
    pub fn new(stop_id: impl Into<String>, per_direction: usize) -> Self {
        Self {
            schedule: Feed::default(),
            updates: Feed::default(),
            alerts: Feed::default(),
            per_direction,
            stop_id: stop_id.into(),
        }
    }

    pub fn apply(&mut self, update: MetraUpdate, now: Instant) {
        match update {
            MetraUpdate::Schedule(Ok(Some(idx))) => self.schedule.ok(idx, now),
            MetraUpdate::Schedule(Ok(None)) => {}
            MetraUpdate::Schedule(Err(e)) => record_schedule(&mut self.schedule, e),
            MetraUpdate::Updates(Ok(u)) => self.updates.ok(u, now),
            MetraUpdate::Updates(Err(e)) => record(&mut self.updates, e),
            MetraUpdate::Alerts(Ok(a)) => self.alerts.ok(a, now),
            MetraUpdate::Alerts(Err(e)) => record(&mut self.alerts, e),
        }
    }

    /// `(unix now, clock trusted)`. With an untrusted clock the feed's own
    /// timestamp, advanced by the time since it arrived, stands in for "now".
    pub fn reference_now(&self, wall: i64, now: Instant) -> Option<(i64, bool)> {
        let feed_time = self.updates.data().and_then(|u| u.feed_time);
        if clock_trusted(wall, feed_time) {
            return Some((wall, true));
        }
        let age = self.updates.age(now)?.as_secs() as i64;
        feed_time.map(|f| (f + age, false))
    }

    pub fn snapshot(&self, wall: i64, now: Instant) -> Snapshot {
        let mut snap = Snapshot {
            state: State::Ok,
            stop_name: self.schedule.data().map(|i| i.stop_name.clone()),
            routes: Vec::new(),
            groups: Vec::new(),
            canceled: 0,
            clock_untrusted: false,
            empty: false,
        };
        // Fatal errors (bad token, unknown stop) win over everything.
        for st in [self.schedule.state(now), self.updates.state(now)] {
            if let State::Fatal(_) = st {
                snap.state = st;
                return snap;
            }
        }
        let Some(idx) = self.schedule.data() else {
            snap.state = self.schedule.state(now);
            return snap;
        };
        snap.routes = {
            let mut r: Vec<_> = idx
                .route_ids()
                .into_iter()
                .map(|id| idx.route_name(id))
                .collect();
            r.sort();
            r
        };
        let Some((ref_now, trusted)) = self.reference_now(wall, now) else {
            snap.state = State::Waiting(Some("clock not set; waiting for realtime feed".into()));
            return snap;
        };
        snap.clock_untrusted = !trusted;
        // Old predictions are not presented as live: fall back to the schedule.
        let live = self.updates.within_live_window(now);
        let updates = live.then(|| self.updates.data()).flatten();
        let deps = assemble(idx, updates, ref_now);
        snap.canceled = deps.canceled;
        snap.empty = deps.deps.is_empty();

        for dir in [1u8, 0u8] {
            let mut rows = Vec::new();
            let (mut headsign, mut route) = (String::new(), String::new());
            for d in deps
                .deps
                .iter()
                .filter(|d| d.dir == dir)
                .take(self.per_direction)
            {
                if rows.is_empty() {
                    headsign = d.headsign.clone();
                    route = d.route.clone();
                }
                let secs = d.effective() - ref_now;
                let late = d.pred.map_or(0, |p| p - d.sched);
                rows.push(RowView {
                    clock: chicago_clock(d.sched),
                    minutes: secs.max(0) / 60,
                    due: secs < 60,
                    delay_min: if late >= 60 { (late + 30) / 60 } else { 0 },
                    scheduled_only: d.pred.is_none(),
                });
            }
            if !rows.is_empty() {
                snap.groups.push(Group {
                    inbound: dir == 1,
                    headsign,
                    route,
                    rows,
                });
            }
        }
        snap.state = match self.updates.state(now) {
            // Schedule is usable even if realtime has never loaded.
            State::Waiting(_) => State::Ok,
            st => st,
        };
        snap
    }

    /// Active alerts for the stop or its routes: `(route prefix, header)`.
    pub fn alert_lines(
        &self,
        wall: i64,
        now: Instant,
        fit: usize,
    ) -> (Vec<(String, String)>, usize) {
        let Some(all) = self.alerts.data() else {
            return (Vec::new(), 0);
        };
        let ref_now = self.reference_now(wall, now).map_or(wall, |r| r.0);
        let idx = self.schedule.data();
        let routes: HashSet<&str> = idx.map(|i| i.route_ids()).unwrap_or_default();
        let relevant: Vec<(String, String)> = all
            .iter()
            .filter(|a| a.active_at(ref_now))
            .filter(|a| {
                a.stops.contains(&self.stop_id)
                    || a.routes.iter().any(|r| routes.contains(r.as_str()))
            })
            .map(|a| {
                let route = a
                    .routes
                    .iter()
                    .find(|r| routes.contains(r.as_str()))
                    .or(a.routes.first())
                    .cloned()
                    .unwrap_or_default();
                (route, a.header.clone())
            })
            .collect();
        let hidden = relevant.len().saturating_sub(fit);
        (relevant.into_iter().take(fit).collect(), hidden)
    }
}

fn record<T>(feed: &mut Feed<T>, e: MetraError) {
    match e {
        MetraError::Network(m) | MetraError::Decode(m) => feed.network_error(m),
        MetraError::Auth(m) => feed.fatal_error(format!("Metra token error: {m}")),
        MetraError::Stop(m) => feed.fatal_error(format!("Metra stop error: {m}")),
        MetraError::Schedule(m) => feed.network_error(m),
    }
}

fn record_schedule(feed: &mut Feed<ScheduleIndex>, e: MetraError) {
    match e {
        MetraError::Stop(m) => feed.fatal_error(format!("Metra stop error: {m} not in schedule")),
        MetraError::Network(m) | MetraError::Schedule(m) | MetraError::Decode(m) => {
            feed.network_error(format!("waiting for Metra schedule: {m}"))
        }
        MetraError::Auth(m) => feed.fatal_error(format!("Metra token error: {m}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gtfs::synth;
    use crate::metra_api::{TripInfo, synth as feedsynth};
    use crate::timefmt::days_from_civil;
    use std::io::Cursor;
    use std::time::Duration;

    fn idx() -> ScheduleIndex {
        ScheduleIndex::from_zip(Cursor::new(synth::zip_bytes()), synth::STOP).unwrap()
    }

    /// Unix time for a Chicago local wall clock on a CST date (UTC-6).
    fn cst(y: i64, m: i64, d: i64, h: i64, min: i64) -> i64 {
        days_from_civil(y, m, d) * 86_400 + (h + 6) * 3600 + min * 60
    }

    fn info(id: &str) -> TripInfo {
        TripInfo {
            trip_id: id.into(),
            start_date: None,
            canceled: false,
            skipped: false,
            predicted: None,
            delay: None,
        }
    }

    fn ids(d: &Departures) -> Vec<&str> {
        d.deps.iter().map(|d| d.trip_id.as_str()).collect()
    }

    #[test]
    fn schedule_only_window() {
        // Thursday 2026-12-03 07:30 local.
        let d = assemble(&idx(), None, cst(2026, 12, 3, 7, 30));
        // Sorted by direction (outbound 0 first) then time; Saturday T6 and past-window T5 excluded,
        // exception service T8 included.
        assert_eq!(ids(&d), vec!["T4", "T1", "T2", "T3", "T8"]);
        assert!(d.deps.iter().all(|x| x.pred.is_none()));
        assert_eq!(d.canceled, 0);
    }

    #[test]
    fn past_midnight_trip_belongs_to_the_previous_service_day() {
        // 00:30 on Thursday: T5 (25:10 on Wednesday's service) leaves at 01:10 today.
        let now = cst(2026, 12, 3, 0, 30);
        let d = assemble(&idx(), None, now);
        let t5 = d
            .deps
            .iter()
            .find(|x| x.trip_id == "T5")
            .expect("T5 listed");
        assert_eq!(t5.sched, cst(2026, 12, 3, 1, 10));
        assert_eq!(t5.dir, 0);
    }

    #[test]
    fn realtime_overrides_and_delays() {
        let now = cst(2026, 12, 3, 7, 30);
        let mut u = TripUpdates::default();
        let mut t1 = info("T1");
        t1.predicted = Some(cst(2026, 12, 3, 7, 48)); // 6 minutes late
        let mut t3 = info("T3");
        t3.delay = Some(120);
        u.trips = vec![t1, t3];
        let d = assemble(&idx(), Some(&u), now);
        let t1 = d.deps.iter().find(|x| x.trip_id == "T1").unwrap();
        assert_eq!(t1.pred, Some(cst(2026, 12, 3, 7, 48)));
        let t3 = d.deps.iter().find(|x| x.trip_id == "T3").unwrap();
        assert_eq!(t3.pred, Some(t3.sched + 120));
        let t2 = d.deps.iter().find(|x| x.trip_id == "T2").unwrap();
        assert_eq!(t2.pred, None, "no update: schedule only");
    }

    #[test]
    fn undated_update_only_applies_to_its_own_service_day() {
        let now = cst(2026, 12, 3, 7, 30);
        let mut t1 = info("T1");
        t1.predicted = Some(cst(2026, 12, 3, 7, 48));
        let u = TripUpdates {
            feed_time: None,
            trips: vec![t1],
        };
        let d = assemble(&idx(), Some(&u), now);
        let t1s: Vec<_> = d.deps.iter().filter(|x| x.trip_id == "T1").collect();
        assert_eq!(
            t1s.len(),
            1,
            "yesterday's and tomorrow's runs are outside the window"
        );
        assert_eq!(t1s[0].pred.unwrap() - t1s[0].sched, 360);
        // An explicit start date for another day does not match today's run.
        let mut other = info("T2");
        other.start_date = Some("20261204".into());
        other.canceled = true;
        let d = assemble(
            &idx(),
            Some(&TripUpdates {
                feed_time: None,
                trips: vec![other],
            }),
            now,
        );
        assert!(ids(&d).contains(&"T2") && d.canceled == 0);
    }

    #[test]
    fn canceled_and_skipped_are_hidden_and_counted() {
        let now = cst(2026, 12, 3, 7, 30);
        let mut c = info("T2");
        c.canceled = true;
        let mut s = info("T3");
        s.skipped = true;
        let u = TripUpdates {
            feed_time: None,
            trips: vec![c, s],
        };
        let d = assemble(&idx(), Some(&u), now);
        assert!(!ids(&d).contains(&"T2") && !ids(&d).contains(&"T3"));
        assert_eq!(d.canceled, 2);
        // A canceled trip far outside the window is not counted.
        let mut far = info("T5");
        far.canceled = true;
        let d = assemble(
            &idx(),
            Some(&TripUpdates {
                feed_time: None,
                trips: vec![far],
            }),
            now,
        );
        assert_eq!(d.canceled, 0);
    }

    #[test]
    fn dst_aware_placement() {
        // Summer: CDT. 07:42 local on 2026-07-02 (Thursday) is 12:42 UTC.
        let now = days_from_civil(2026, 7, 2) * 86_400 + 12 * 3600 + 30 * 60;
        let d = assemble(&idx(), None, now);
        let t1 = d.deps.iter().find(|x| x.trip_id == "T1").unwrap();
        assert_eq!(
            t1.sched,
            days_from_civil(2026, 7, 2) * 86_400 + 12 * 3600 + 42 * 60
        );
    }

    #[test]
    fn clock_trust() {
        let feed = cst(2026, 12, 3, 7, 30);
        assert!(clock_trusted(feed + 5, Some(feed)));
        assert!(clock_trusted(feed, None));
        assert!(!clock_trusted(feed + 3600, Some(feed)), "far from the feed");
        assert!(
            !clock_trusted(86_400, None),
            "before the floor (epoch-ish boot clock)"
        );
    }

    fn model_with(updates: Option<TripUpdates>) -> (MetraModel, Instant) {
        let t0 = Instant::now();
        let mut m = MetraModel::new(synth::STOP, 3);
        m.apply(MetraUpdate::Schedule(Ok(Some(idx()))), t0);
        if let Some(u) = updates {
            m.apply(MetraUpdate::Updates(Ok(u)), t0);
        }
        (m, t0)
    }

    #[test]
    fn snapshot_groups_limit_and_minutes() {
        let wall = cst(2026, 12, 3, 7, 30);
        let mut t1 = info("T1");
        t1.predicted = Some(cst(2026, 12, 3, 7, 48));
        let (m, t0) = model_with(Some(TripUpdates {
            feed_time: Some(wall),
            trips: vec![t1],
        }));
        let s = m.snapshot(wall, t0);
        assert_eq!(s.state, State::Ok);
        assert_eq!(s.stop_name.as_deref(), Some("Ravenswood"));
        assert_eq!(s.routes, vec!["UP-N"]);
        assert_eq!(s.groups.len(), 2);
        let inbound = &s.groups[0];
        assert!(inbound.inbound);
        assert_eq!(inbound.headsign, "Union Station");
        assert_eq!(inbound.rows.len(), 3, "limited per direction");
        let r = &inbound.rows[0];
        assert_eq!(
            (r.clock.as_str(), r.minutes, r.delay_min, r.scheduled_only),
            ("7:42a", 18, 6, false)
        );
        assert!(inbound.rows[1].scheduled_only);
        assert_eq!(s.groups[1].rows[0].clock, "7:55a");
        assert!(!s.clock_untrusted);
    }

    #[test]
    fn due_under_a_minute() {
        let wall = cst(2026, 12, 3, 7, 41) + 30;
        let (m, t0) = model_with(Some(TripUpdates {
            feed_time: Some(wall),
            trips: vec![],
        }));
        let s = m.snapshot(wall, t0);
        assert!(s.groups[0].rows[0].due);
        assert_eq!(s.groups[0].rows[0].minutes, 0);
    }

    #[test]
    fn untrusted_clock_uses_the_feed_time() {
        let feed_time = cst(2026, 12, 3, 7, 30);
        let (m, t0) = model_with(Some(TripUpdates {
            feed_time: Some(feed_time),
            trips: vec![],
        }));
        // The Pi thinks it is 1970: departures are still placed correctly from the feed's time.
        let s = m.snapshot(1000, t0 + Duration::from_secs(60));
        assert!(s.clock_untrusted);
        assert_eq!(s.groups[0].rows[0].minutes, 11, "07:42 minus 07:31");
    }

    #[test]
    fn untrusted_clock_without_feed_waits() {
        let (m, t0) = model_with(None);
        let s = m.snapshot(1000, t0);
        assert!(
            matches!(s.state, State::Waiting(Some(ref m)) if m.contains("clock")),
            "{:?}",
            s.state
        );
        // With a sane clock the schedule alone is enough.
        let s = m.snapshot(cst(2026, 12, 3, 7, 30), t0);
        assert_eq!(s.state, State::Ok);
        assert!(s.groups[0].rows.iter().all(|r| r.scheduled_only));
    }

    #[test]
    fn old_predictions_fall_back_to_schedule() {
        let wall = cst(2026, 12, 3, 7, 30);
        let mut t1 = info("T1");
        t1.predicted = Some(cst(2026, 12, 3, 7, 48));
        let (m, t0) = model_with(Some(TripUpdates {
            feed_time: Some(wall),
            trips: vec![t1],
        }));
        let later = t0 + Duration::from_secs(301);
        let s = m.snapshot(wall + 301, later);
        assert!(matches!(s.state, State::Stale { .. }));
        let first = s.groups[0].rows.first().unwrap();
        assert!(first.scheduled_only && first.delay_min == 0, "{first:?}");
    }

    #[test]
    fn failed_poll_keeps_recent_predictions() {
        let wall = cst(2026, 12, 3, 7, 30);
        let mut t1 = info("T1");
        t1.predicted = Some(cst(2026, 12, 3, 7, 48));
        let (mut m, t0) = model_with(Some(TripUpdates {
            feed_time: Some(wall),
            trips: vec![t1],
        }));
        m.apply(
            MetraUpdate::Updates(Err(MetraError::Network("x".into()))),
            t0,
        );
        let later = t0 + Duration::from_secs(120);
        let s = m.snapshot(wall + 120, later);
        assert!(matches!(s.state, State::Stale { .. }));
        let first = &s.groups[0].rows[0];
        assert!(!first.scheduled_only && first.delay_min == 6, "{first:?}");
    }

    #[test]
    fn errors_map_to_states() {
        let wall = cst(2026, 12, 3, 7, 30);
        let (mut m, t0) = model_with(Some(TripUpdates {
            feed_time: Some(wall),
            trips: vec![],
        }));
        m.apply(
            MetraUpdate::Updates(Err(MetraError::Network("x".into()))),
            t0,
        );
        assert!(matches!(m.snapshot(wall, t0).state, State::Stale { .. }));
        assert!(!m.snapshot(wall, t0).groups.is_empty(), "stale data kept");
        m.apply(
            MetraUpdate::Updates(Err(MetraError::Auth("HTTP 401".into()))),
            t0,
        );
        assert!(matches!(m.snapshot(wall, t0).state, State::Fatal(ref s) if s.contains("token")));
        m.apply(
            MetraUpdate::Updates(Ok(TripUpdates {
                feed_time: Some(wall),
                trips: vec![],
            })),
            t0,
        );
        assert_eq!(m.snapshot(wall, t0).state, State::Ok);
        m.apply(
            MetraUpdate::Schedule(Err(MetraError::Stop("RAVENSWOOD".into()))),
            t0,
        );
        assert!(
            matches!(m.snapshot(wall, t0).state, State::Fatal(ref s) if s.contains("RAVENSWOOD"))
        );
    }

    #[test]
    fn waiting_for_schedule() {
        let t0 = Instant::now();
        let mut m = MetraModel::new(synth::STOP, 3);
        assert_eq!(
            m.snapshot(cst(2026, 12, 3, 7, 30), t0).state,
            State::Waiting(None)
        );
        m.apply(
            MetraUpdate::Schedule(Err(MetraError::Network("offline".into()))),
            t0,
        );
        let s = m.snapshot(cst(2026, 12, 3, 7, 30), t0);
        assert!(
            matches!(s.state, State::Waiting(Some(ref e)) if e.contains("schedule")),
            "{:?}",
            s.state
        );
    }

    #[test]
    fn alerts_filtered_by_stop_or_route_and_activity() {
        let wall = cst(2026, 12, 3, 7, 30);
        let (mut m, t0) = model_with(None);
        let a =
            |h: &str, routes: &[&str], stops: &[&str], start: i64, end: Option<i64>| MetraAlert {
                header: h.into(),
                routes: routes.iter().map(|s| s.to_string()).collect(),
                stops: stops.iter().map(|s| s.to_string()).collect(),
                start: Some(start),
                end,
            };
        m.apply(
            MetraUpdate::Alerts(Ok(vec![
                a("route alert", &["UP-N"], &[], wall - 100, None),
                a("stop alert", &[], &["RAVENSWOOD"], wall - 200, None),
                a("other line", &["MD-W"], &[], wall - 300, None),
                a("expired", &["UP-N"], &[], wall - 900, Some(wall - 10)),
                a("future", &["UP-N"], &[], wall + 900, None),
            ])),
            t0,
        );
        let (lines, hidden) = m.alert_lines(wall, t0, 5);
        let headers: Vec<_> = lines.iter().map(|l| l.1.as_str()).collect();
        assert_eq!(headers, vec!["route alert", "stop alert"]);
        assert_eq!(lines[0].0, "UP-N");
        assert_eq!(hidden, 0);
        let (lines, hidden) = m.alert_lines(wall, t0, 1);
        assert_eq!((lines.len(), hidden), (1, 1));
    }

    #[test]
    fn alerts_failure_does_not_touch_departures() {
        let wall = cst(2026, 12, 3, 7, 30);
        let (mut m, t0) = model_with(Some(TripUpdates {
            feed_time: Some(wall),
            trips: vec![],
        }));
        m.apply(
            MetraUpdate::Alerts(Err(MetraError::Network("x".into()))),
            t0,
        );
        assert_eq!(m.snapshot(wall, t0).state, State::Ok);
        assert!(matches!(m.alerts.state(t0), State::Waiting(Some(_))));
    }

    #[test]
    fn feed_synth_roundtrips_into_updates() {
        // The builders used by tests and the mock server produce feeds the parser reads.
        let bytes = feedsynth::feed(5, vec![feedsynth::trip("T1", synth::STOP, Some(10), None)]);
        let u = crate::metra_api::parse_trip_updates(&bytes, synth::STOP).unwrap();
        assert_eq!(u.trips.len(), 1);
    }
}
