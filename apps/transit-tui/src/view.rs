//! The two 60x20 screens. Both share one scaffold: the app chrome, a header
//! row, a body, and a fixed alerts pane that overlaps the bottom border.
//!
//! ```text
//! ┌ transit: cta 1/2 ─────────────────────── [* o o] 42s ┐
//! │ BELMONT  RED BRN                              updated 4s │
//! │ RED > Howard                  Due  ███████████████   │
//! │ RED < 95th/Dan Ryan        4 min!  ██████████░░░░░   │
//! │ BRN > Kimball              7 min   ███████░░░░░░░░   │
//! ├ alerts ──────────────────────────────────────────┤
//! │ ! RED: minor delays near Jackson                 │
//! │ +2 more                                          │
//! └──────────────────────────────────────────────────┘
//! ```

use std::time::{Duration, Instant};

use pihome_ui::widgets::{Meter, fit, pane};
use pihome_ui::{Indicator, Theme, chrome, size_guard};
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget};

use crate::cta_model::{CtaModel, Row, label};
use crate::feed::{Feed, LIVE_FOR, State, short_age};
use crate::metra_model::{MetraModel, Snapshot};

/// Alerts pane: borders plus two content lines.
const ALERTS_HEIGHT: u16 = 4;
const ALERT_LINES: usize = 2;
const METER_WIDTH: u16 = 16;
const TIME_WIDTH: usize = 8;

/// Inputs that don't come from the models.
pub struct Context<'a> {
    pub theme: &'a Theme,
    pub indicator: Option<Indicator>,
    /// Monotonic now, for feed ages.
    pub now: Instant,
    /// Wall-clock Unix seconds, for Metra schedules.
    pub wall: i64,
    /// Header title, from the alternator.
    pub title: &'a str,
    pub refresh: Duration,
}

struct Areas {
    header: Rect,
    body: Rect,
    alerts: Rect,
}

fn scaffold(buf: &mut Buffer, area: Rect, cx: &Context) -> Areas {
    let block = chrome(cx.theme, cx.title, cx.indicator);
    let inner = block.inner(area);
    block.render(area, buf);
    let alerts = Rect::new(
        area.x,
        area.bottom() - ALERTS_HEIGHT,
        area.width,
        ALERTS_HEIGHT,
    );
    let header = Rect::new(inner.x + 1, inner.y, inner.width.saturating_sub(2), 1);
    let body_y = inner.y + 1;
    let body = Rect::new(
        inner.x + 1,
        body_y,
        inner.width.saturating_sub(2),
        alerts.y.saturating_sub(body_y),
    );
    Areas {
        header,
        body,
        alerts,
    }
}

fn warn_style(t: &Theme) -> Style {
    Style::new().fg(t.warn)
}

fn put_right(buf: &mut Buffer, area: Rect, line: &Line<'_>) {
    let w = line.width() as u16;
    let x = area.right().saturating_sub(w).max(area.x);
    buf.set_line(x, area.y, line, area.right() - x);
}

/// Freshness text for the header's right side.
fn freshness<T>(feed: &Feed<T>, state: &State, cx: &Context) -> Option<Span<'static>> {
    let t = cx.theme;
    match state {
        State::Ok => feed
            .age(cx.now)
            .map(|a| Span::styled(format!("updated {}", short_age(a)), t.dim_style())),
        State::Stale { age } => Some(Span::styled(
            format!("STALE {}", short_age(*age)),
            warn_style(t),
        )),
        _ => None,
    }
}

fn message(buf: &mut Buffer, body: Rect, lines: Vec<Line<'static>>) {
    let top = body.y + body.height.saturating_sub(lines.len() as u16) / 2;
    let rect = Rect::new(body.x, top, body.width, body.bottom().saturating_sub(top));
    Paragraph::new(lines)
        .alignment(Alignment::Center)
        .render(rect, buf);
}

fn waiting_message(
    t: &Theme,
    what: &str,
    err: Option<&String>,
    cx: &Context,
) -> Vec<Line<'static>> {
    let mut lines = vec![Line::styled(format!("waiting for {what}"), t.title_style())];
    if let Some(e) = err {
        lines.push(Line::styled(fit(e, 54, t.ellipsis), t.warn_line()));
    }
    lines.push(Line::styled(
        format!("retrying every {}s", cx.refresh.as_secs()),
        t.dim_style(),
    ));
    lines
}

fn fatal_message(t: &Theme, msg: &str, hint: &str) -> Vec<Line<'static>> {
    vec![
        Line::styled("cannot load arrivals", t.alert_style()),
        Line::styled(fit(msg, 54, t.ellipsis), t.text_style()),
        Line::styled(hint.to_owned(), t.dim_style()),
    ]
}

trait WarnLine {
    fn warn_line(&self) -> Style;
}
impl WarnLine for Theme {
    fn warn_line(&self) -> Style {
        warn_style(self)
    }
}

/// The alerts pane at the bottom of both screens.
fn alerts_pane<T>(
    buf: &mut Buffer,
    rect: Rect,
    feed: &Feed<T>,
    lines: Vec<Line<'static>>,
    cx: &Context,
) {
    let t = cx.theme;
    let state = feed.state(cx.now);
    let title = match &state {
        State::Stale { age } => format!("alerts (stale {})", short_age(*age)),
        _ => "alerts".to_owned(),
    };
    let block = pane(t, &title);
    let inner = block.inner(rect);
    block.render(rect, buf);
    let w = inner.width.saturating_sub(2);
    let lines = match state {
        State::Waiting(Some(_)) | State::Fatal(_) => {
            vec![Line::styled("alerts unavailable", t.dim_style())]
        }
        State::Waiting(None) => vec![Line::styled("loading alerts...", t.dim_style())],
        _ if lines.is_empty() => vec![Line::styled("no alerts", t.dim_style())],
        _ => lines,
    };
    for (i, line) in lines.iter().take(inner.height as usize).enumerate() {
        buf.set_line(inner.x + 1, inner.y + i as u16, line, w);
    }
}

fn alert_line(t: &Theme, prefix: &str, headline: &str, width: u16) -> Line<'static> {
    let text = if prefix.is_empty() {
        headline.to_owned()
    } else {
        format!("{prefix}: {headline}")
    };
    Line::from(vec![
        Span::styled("! ", t.alert_style()),
        Span::styled(
            fit(&text, width.saturating_sub(2) as usize, t.ellipsis),
            t.text_style(),
        ),
    ])
}

fn more_line(t: &Theme, hidden: usize) -> Line<'static> {
    Line::styled(format!("+{hidden} more"), t.dim_style())
}

// ---------------------------------------------------------------- CTA

fn line_color(label: &str) -> Color {
    match label {
        "RED" => Color::LightRed,
        "BLU" => Color::LightBlue,
        "BRN" => Color::Yellow,
        "GRN" => Color::LightGreen,
        "ORG" => Color::LightYellow,
        "PRP" => Color::Magenta,
        "PNK" => Color::LightMagenta,
        "YEL" => Color::LightYellow,
        _ => Color::Gray,
    }
}

fn cta_time(row: &Row, live: bool) -> String {
    if !live {
        return "--".into();
    }
    let base = if row.due {
        "Due".to_owned()
    } else {
        format!("{} min", row.minutes())
    };
    match (row.scheduled, row.delayed) {
        (true, true) => format!("~{base}!"),
        (true, false) => format!("~{base}"),
        (false, true) => format!("{base}!"),
        (false, false) => base,
    }
}

pub fn draw_cta(frame: &mut Frame, model: &CtaModel, station_id: &str, cx: &Context) {
    let Some(area) = size_guard(frame, cx.theme) else {
        return;
    };
    let t = cx.theme;
    let buf = frame.buffer_mut();
    let a = scaffold(buf, area, cx);
    let state = model.arrivals.state(cx.now);

    // Header: station and the lines serving it, freshness on the right.
    let name = model
        .station()
        .map_or_else(|| format!("station {station_id}"), str::to_uppercase);
    let mut spans = vec![Span::styled(fit(&name, 24, t.ellipsis), t.title_style())];
    for l in model.lines() {
        spans.push(Span::raw(" "));
        spans.push(Span::styled(l, Style::new().fg(line_color(l))));
    }
    buf.set_line(a.header.x, a.header.y, &Line::from(spans), a.header.width);
    if let Some(f) = freshness(&model.arrivals, &state, cx) {
        put_right(buf, a.header, &Line::from(f));
    }

    match &state {
        State::Waiting(err) => message(buf, a.body, waiting_message(t, "CTA", err.as_ref(), cx)),
        State::Fatal(msg) => {
            let hint = if msg.contains("key") {
                "check [cta] key in the config file"
            } else {
                "check [cta] station in the config file"
            };
            message(buf, a.body, fatal_message(t, msg, hint));
        }
        State::Ok | State::Stale { .. } => {
            let rows = model.rows(cx.now);
            if rows.is_empty() {
                message(
                    buf,
                    a.body,
                    vec![Line::styled("no upcoming trains", t.dim_style())],
                );
            }
            let live = model
                .arrivals
                .age(cx.now)
                .is_some_and(|age| age <= LIVE_FOR);
            for (i, row) in rows.iter().take(a.body.height as usize).enumerate() {
                cta_row(
                    buf,
                    Rect::new(a.body.x, a.body.y + i as u16, a.body.width, 1),
                    row,
                    live,
                    t,
                );
            }
        }
    }

    let (all, _) = model.alert_lines(usize::MAX);
    let fit_n = if all.len() > ALERT_LINES {
        ALERT_LINES - 1
    } else {
        ALERT_LINES
    };
    let (shown, hidden) = model.alert_lines(fit_n);
    let w = a.alerts.width.saturating_sub(4);
    let mut lines: Vec<_> = shown
        .iter()
        .map(|al| {
            let prefix = al.lines.first().map_or("", |l| label(l));
            alert_line(
                t,
                if prefix == "???" { "" } else { prefix },
                &al.headline,
                w,
            )
        })
        .collect();
    if hidden > 0 {
        lines.push(more_line(t, hidden));
    }
    alerts_pane(buf, a.alerts, &model.alerts, lines, cx);
}

fn cta_row(buf: &mut Buffer, rect: Rect, row: &Row, live: bool, t: &Theme) {
    let label_col = 3 + 1 + 1 + 1;
    let meter_w = METER_WIDTH;
    let dest_w =
        (rect.width as usize).saturating_sub(label_col + TIME_WIDTH + 1 + meter_w as usize);
    let time = cta_time(row, live);
    let time_style = if row.delayed && live {
        t.alert_style()
    } else {
        t.text_style()
    };
    let line = Line::from(vec![
        Span::styled(row.line, Style::new().fg(line_color(row.line))),
        Span::raw(" "),
        Span::styled(row.arrow.to_string(), t.dim_style()),
        Span::raw(" "),
        Span::styled(
            format!("{:<dest_w$}", fit(&row.dest, dest_w, t.ellipsis)),
            t.text_style(),
        ),
        Span::styled(format!("{time:>TIME_WIDTH$}"), time_style),
    ]);
    buf.set_line(rect.x, rect.y, &line, rect.width);
    if live && let Some(ratio) = row.meter() {
        let meter = Rect::new(rect.right() - meter_w, rect.y, meter_w, 1);
        Meter::new(t, ratio).label("").render(meter, buf);
    }
}

// -------------------------------------------------------------- Metra

pub fn draw_metra(frame: &mut Frame, model: &MetraModel, cx: &Context) {
    let Some(area) = size_guard(frame, cx.theme) else {
        return;
    };
    let t = cx.theme;
    let snap = model.snapshot(cx.wall, cx.now);
    let buf = frame.buffer_mut();
    let a = scaffold(buf, area, cx);

    let name = snap
        .stop_name
        .clone()
        .unwrap_or_else(|| model.stop_id.clone())
        .to_uppercase();
    let mut spans = vec![Span::styled(fit(&name, 24, t.ellipsis), t.title_style())];
    for r in &snap.routes {
        spans.push(Span::raw(" "));
        spans.push(Span::styled(r.clone(), Style::new().fg(t.accent)));
    }
    buf.set_line(a.header.x, a.header.y, &Line::from(spans), a.header.width);
    let mut right = Vec::new();
    if snap.clock_untrusted {
        right.push(Span::styled("clock? ", warn_style(t)));
    }
    if let Some(f) = freshness(&model.updates, &snap.state, cx) {
        right.push(f);
    }
    put_right(buf, a.header, &Line::from(right));

    match &snap.state {
        State::Waiting(err) => message(buf, a.body, waiting_message(t, "Metra", err.as_ref(), cx)),
        State::Fatal(msg) => {
            let hint = if msg.contains("token") {
                "check [metra] token in the config file"
            } else {
                "check [metra] stop_id in the config file"
            };
            message(buf, a.body, fatal_message(t, msg, hint));
        }
        State::Ok | State::Stale { .. } => metra_body(buf, a.body, &snap, t),
    }

    let (all, _) = model.alert_lines(cx.wall, cx.now, usize::MAX);
    let fit_n = if all.len() > ALERT_LINES {
        ALERT_LINES - 1
    } else {
        ALERT_LINES
    };
    let (shown, hidden) = model.alert_lines(cx.wall, cx.now, fit_n);
    let w = a.alerts.width.saturating_sub(4);
    let mut lines: Vec<_> = shown
        .iter()
        .map(|(route, h)| alert_line(t, route, h, w))
        .collect();
    if hidden > 0 {
        lines.push(more_line(t, hidden));
    }
    alerts_pane(buf, a.alerts, &model.alerts, lines, cx);
}

fn metra_body(buf: &mut Buffer, body: Rect, snap: &Snapshot, t: &Theme) {
    let mut lines: Vec<Line<'static>> = Vec::new();
    for g in &snap.groups {
        let arrow = if g.inbound { '>' } else { '<' };
        let dir = if g.inbound { "inbound" } else { "outbound" };
        lines.push(Line::from(vec![
            Span::styled(arrow.to_string(), t.dim_style()),
            Span::raw(" "),
            Span::styled(fit(&g.headsign, 28, t.ellipsis), t.title_style()),
            Span::styled(format!("  ({dir})  {}", g.route), t.dim_style()),
        ]));
        for r in &g.rows {
            let delay = if r.delay_min > 0 {
                format!("+{} !", r.delay_min)
            } else {
                String::new()
            };
            let mark = if r.scheduled_only { "~" } else { " " };
            let mins = if r.due {
                "Due".to_owned()
            } else {
                format!("{} min", r.minutes)
            };
            let style = if r.delay_min > 0 {
                t.alert_style()
            } else {
                t.text_style()
            };
            lines.push(Line::from(vec![
                Span::raw("  "),
                Span::styled(format!("{:>6}", r.clock), t.text_style()),
                Span::raw("  "),
                Span::styled(format!("{delay:<5}"), style),
                Span::styled(format!("{mark}{mins:>7}"), style),
            ]));
        }
    }
    if snap.empty {
        lines.push(Line::styled("no upcoming trains", t.dim_style()));
    }
    if snap.canceled > 0 {
        lines.push(Line::styled(
            format!("{} canceled", snap.canceled),
            warn_style(t),
        ));
    }
    for (i, line) in lines.iter().take(body.height as usize).enumerate() {
        buf.set_line(body.x, body.y + i as u16, line, body.width);
    }
}
