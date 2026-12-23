//! Snapshots of both screens at the 60x20 minimum (and a larger size), in
//! the 16-color console theme, in every state the specs call out.

use std::io::Cursor;
use std::time::{Duration, Instant};

use pihome_ui::testing::{assert_console_safe, buffer_text, render};
use pihome_ui::{Indicator, Theme};
use transit_tui::cta_api::{Alert, Arrivals, CtaError, parse_arrivals};
use transit_tui::cta_model::{CtaModel, CtaUpdate};
use transit_tui::gtfs::{ScheduleIndex, synth};
use transit_tui::metra_api::{MetraAlert, MetraError, TripInfo, TripUpdates};
use transit_tui::metra_model::{MetraModel, MetraUpdate};
use transit_tui::timefmt::days_from_civil;
use transit_tui::view::{Context, draw_cta, draw_metra};

const OK: &str = include_str!("fixtures/cta/arrivals_ok.json");

fn cx<'a>(theme: &'a Theme, now: Instant, wall: i64, title: &'a str) -> Context<'a> {
    Context {
        theme,
        indicator: Some(Indicator {
            active: 0,
            count: 3,
            next_in_s: 42,
            pinned: false,
        }),
        now,
        wall,
        title,
        refresh: Duration::from_secs(30),
    }
}

fn cst(h: i64, m: i64) -> i64 {
    days_from_civil(2026, 12, 3) * 86_400 + (h + 6) * 3600 + m * 60
}

fn alert(h: &str, line: &str, sev: i32) -> Alert {
    Alert {
        headline: h.into(),
        lines: vec![line.into()],
        severity: sev,
    }
}

fn cta_screen(model: &CtaModel, at: Instant, w: u16, h: u16) -> String {
    let theme = Theme::basic16();
    let buf = render(w, h, |f| {
        draw_cta(f, model, "41320", &cx(&theme, at, 0, "transit: cta 1/2"))
    });
    assert_console_safe(&buf);
    buffer_text(&buf)
}

fn cta_loaded() -> (CtaModel, Instant) {
    let t0 = Instant::now();
    let mut m = CtaModel::new(2);
    m.apply(CtaUpdate::Arrivals(parse_arrivals(OK, "41320")), t0);
    m.apply(CtaUpdate::Alerts(Ok(vec![])), t0);
    (m, t0)
}

#[test]
fn cta_ok_no_alerts() {
    let (m, t0) = cta_loaded();
    let s = cta_screen(&m, t0, 60, 20);
    assert!(
        s.contains("BELMONT") && s.contains("no alerts") && s.contains("Due"),
        "{s}"
    );
    insta::assert_snapshot!(s);
}

#[test]
fn cta_ok_larger_terminal() {
    let (m, t0) = cta_loaded();
    insta::assert_snapshot!(cta_screen(&m, t0, 80, 30));
}

#[test]
fn cta_alerts_overflow() {
    let (mut m, t0) = cta_loaded();
    m.apply(
        CtaUpdate::Alerts(Ok(vec![
            alert("Brown Line trains skipping Diversey because of a very long track problem description", "Brn", 60),
            alert("Red Line: minor delays near Jackson", "Red", 20),
            alert("Elevator at Belmont out of service", "41320", 5),
        ])),
        t0,
    );
    let s = cta_screen(&m, t0, 60, 20);
    assert!(s.contains("+2 more"), "{s}");
    insta::assert_snapshot!(s);
}

#[test]
fn cta_stale_keeps_rows() {
    let (mut m, t0) = cta_loaded();
    m.apply(
        CtaUpdate::Arrivals(Err(CtaError::Network("timed out".into()))),
        t0,
    );
    let s = cta_screen(&m, t0 + Duration::from_secs(40), 60, 20);
    assert!(s.contains("STALE 40s") && s.contains("Howard"), "{s}");
    insta::assert_snapshot!(s);
}

#[test]
fn cta_old_predictions_are_not_live() {
    let (m, t0) = cta_loaded();
    let s = cta_screen(&m, t0 + Duration::from_secs(400), 60, 20);
    assert!(s.contains("--") && !s.contains(" min"), "{s}");
}

#[test]
fn cta_key_error() {
    let (mut m, t0) = cta_loaded();
    m.apply(
        CtaUpdate::Arrivals(Err(CtaError::Auth("Invalid API key".into()))),
        t0,
    );
    let s = cta_screen(&m, t0, 60, 20);
    assert!(s.contains("key") && !s.contains("Howard"), "{s}");
    insta::assert_snapshot!(s);
}

#[test]
fn cta_station_error() {
    let t0 = Instant::now();
    let mut m = CtaModel::new(2);
    m.apply(
        CtaUpdate::Arrivals(Err(CtaError::Station("41320: unknown".into()))),
        t0,
    );
    let s = cta_screen(&m, t0, 60, 20);
    assert!(s.contains("41320"), "{s}");
    insta::assert_snapshot!(s);
}

#[test]
fn cta_empty_and_waiting() {
    let t0 = Instant::now();
    let mut m = CtaModel::new(2);
    let waiting = cta_screen(&m, t0, 60, 20);
    assert!(waiting.contains("waiting for CTA"), "{waiting}");
    insta::assert_snapshot!("cta_waiting", waiting);
    m.apply(
        CtaUpdate::Arrivals(Err(CtaError::Network("connection refused".into()))),
        t0,
    );
    insta::assert_snapshot!("cta_waiting_with_error", cta_screen(&m, t0, 60, 20));
    m.apply(
        CtaUpdate::Arrivals(Ok(Arrivals {
            station: "Belmont".into(),
            items: vec![],
        })),
        t0,
    );
    let s = cta_screen(&m, t0, 60, 20);
    assert!(s.contains("no upcoming trains"), "{s}");
    insta::assert_snapshot!("cta_empty", s);
}

#[test]
fn cta_alerts_feed_failing_does_not_hide_arrivals() {
    let t0 = Instant::now();
    let mut m = CtaModel::new(2);
    m.apply(CtaUpdate::Arrivals(parse_arrivals(OK, "41320")), t0);
    m.apply(CtaUpdate::Alerts(Err(CtaError::Network("x".into()))), t0);
    let s = cta_screen(&m, t0, 60, 20);
    assert!(
        s.contains("Howard") && s.contains("alerts unavailable"),
        "{s}"
    );
}

#[test]
fn cta_too_small() {
    let (m, t0) = cta_loaded();
    let s = cta_screen(&m, t0, 59, 19);
    assert!(s.contains("terminal too small"), "{s}");
}

// ------------------------------------------------------------------ Metra

fn idx() -> ScheduleIndex {
    ScheduleIndex::from_zip(Cursor::new(synth::zip_bytes()), synth::STOP).unwrap()
}

fn trip(id: &str) -> TripInfo {
    TripInfo {
        trip_id: id.into(),
        start_date: None,
        canceled: false,
        skipped: false,
        predicted: None,
        delay: None,
    }
}

fn metra_screen(model: &MetraModel, at: Instant, wall: i64) -> String {
    let theme = Theme::basic16();
    let buf = render(60, 20, |f| {
        draw_metra(f, model, &cx(&theme, at, wall, "transit: metra 2/2"))
    });
    assert_console_safe(&buf);
    buffer_text(&buf)
}

fn metra_loaded(wall: i64) -> (MetraModel, Instant) {
    let t0 = Instant::now();
    let mut m = MetraModel::new(synth::STOP, 3);
    m.apply(MetraUpdate::Schedule(Ok(Some(idx()))), t0);
    let mut t1 = trip("T1");
    t1.predicted = Some(cst(7, 48));
    let mut c = trip("T3");
    c.canceled = true;
    m.apply(
        MetraUpdate::Updates(Ok(TripUpdates {
            feed_time: Some(wall),
            trips: vec![t1, c],
        })),
        t0,
    );
    m.apply(MetraUpdate::Alerts(Ok(vec![])), t0);
    (m, t0)
}

#[test]
fn metra_ok_with_delay_cancel_and_schedule_only() {
    let wall = cst(7, 30);
    let (m, t0) = metra_loaded(wall);
    let s = metra_screen(&m, t0, wall);
    assert!(
        s.contains("RAVENSWOOD") && s.contains("+6 !") && s.contains("1 canceled"),
        "{s}"
    );
    assert!(s.contains("~"), "schedule-only marker: {s}");
    insta::assert_snapshot!(s);
}

#[test]
fn metra_alerts() {
    let wall = cst(7, 30);
    let (mut m, t0) = metra_loaded(wall);
    let a = |h: &str, route: &str, start| MetraAlert {
        header: h.into(),
        routes: vec![route.into()],
        stops: vec![],
        start: Some(start),
        end: None,
    };
    m.apply(
        MetraUpdate::Alerts(Ok(vec![
            a(
                "Inbound 8:12 delayed, signal problem near Clybourn",
                "UP-N",
                wall - 10,
            ),
            a("Weekend schedule change", "UP-N", wall - 20),
            a("Some other line", "MD-W", wall - 30),
        ])),
        t0,
    );
    let s = metra_screen(&m, t0, wall);
    assert!(
        s.contains("UP-N: Inbound") && !s.contains("other line"),
        "{s}"
    );
    insta::assert_snapshot!(s);
}

#[test]
fn metra_stale() {
    let wall = cst(7, 30);
    let (mut m, t0) = metra_loaded(wall);
    m.apply(
        MetraUpdate::Updates(Err(MetraError::Network("timed out".into()))),
        t0,
    );
    let s = metra_screen(&m, t0 + Duration::from_secs(90), wall + 90);
    assert!(s.contains("STALE 90s"), "{s}");
    insta::assert_snapshot!(s);
}

#[test]
fn metra_token_and_stop_errors() {
    let wall = cst(7, 30);
    let (mut m, t0) = metra_loaded(wall);
    m.apply(
        MetraUpdate::Updates(Err(MetraError::Auth("HTTP 401 Unauthorized".into()))),
        t0,
    );
    let s = metra_screen(&m, t0, wall);
    assert!(s.contains("token"), "{s}");
    insta::assert_snapshot!("metra_token_error", s);
    let (mut m, t0) = metra_loaded(wall);
    m.apply(
        MetraUpdate::Schedule(Err(MetraError::Stop("RAVENSWOOD".into()))),
        t0,
    );
    let s = metra_screen(&m, t0, wall);
    assert!(s.contains("RAVENSWOOD"), "{s}");
    insta::assert_snapshot!("metra_stop_error", s);
}

#[test]
fn metra_waiting_for_schedule() {
    let t0 = Instant::now();
    let mut m = MetraModel::new(synth::STOP, 3);
    m.apply(
        MetraUpdate::Schedule(Err(MetraError::Network("connection refused".into()))),
        t0,
    );
    let s = metra_screen(&m, t0, cst(7, 30));
    assert!(s.contains("waiting for Metra"), "{s}");
    insta::assert_snapshot!(s);
}

#[test]
fn metra_clock_not_set_uses_feed_time() {
    let wall_feed = cst(7, 30);
    let (m, t0) = metra_loaded(wall_feed);
    let s = metra_screen(&m, t0, 1_000);
    assert!(s.contains("clock?") && s.contains("7:42a"), "{s}");
    insta::assert_snapshot!(s);
}

#[test]
fn metra_no_trains_left() {
    // Sunday night: no weekday service in the window.
    let wall = days_from_civil(2026, 12, 6) * 86_400 + 4 * 3600;
    let t0 = Instant::now();
    let mut m = MetraModel::new(synth::STOP, 3);
    m.apply(MetraUpdate::Schedule(Ok(Some(idx()))), t0);
    m.apply(MetraUpdate::Alerts(Ok(vec![])), t0);
    let s = metra_screen(&m, t0, wall);
    assert!(s.contains("no upcoming trains"), "{s}");
}
