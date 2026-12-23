# transit-tui

Fullscreen CTA arrivals and Metra departures for the pi-home 3.5" display
(60x20 terminal). One app, two screens that alternate every `switch_s` seconds
(default 20) inside its single slot in the rotation. Either screen is optional.

```
┌ transit: cta 1/2 ─────────────────────────── [* o o] 42s ┐
│ BELMONT RED BRN PRP                           updated 4s │
│ RED > Howard                        Due ██████████████░  │
│ RED > Howard                      4 min █████████░░░░░░  │
│ RED < 95th/Dan Ryan              3 min! ██████████░░░░░  │
│ BRN > Kimball                     6 min █████░░░░░░░░░░  │
│ BRN < Loop                       12 min                  │
├ alerts ──────────────────────────────────────────────────┤
│ ! RED: Red Line: minor delays near Jackson               │
│                                                          │
└──────────────────────────────────────────────────────────┘

┌ transit: metra 2/2 ───────────────────────── [* o o] 42s ┐
│ RAVENSWOOD UP-N                               updated 0s │
│ > Union Station  (inbound)  UP-N                         │
│    7:42a  +6 !   18 min                                  │
│    8:12a       ~ 42 min                                  │
│ < Kenosha  (outbound)  UP-N                              │
│    7:55a       ~ 25 min                                  │
│ 1 canceled                                               │
├ alerts ──────────────────────────────────────────────────┤
│ no alerts                                                │
└──────────────────────────────────────────────────────────┘
```

Markers that don't rely on color: `!` after a time means delayed (CTA) and
`+N !` is minutes late (Metra); `~` means a scheduled time, not a live
prediction. A bar fills as a CTA train gets within 10 minutes.

## Data sources

- **CTA**: the Train Tracker API (arrivals) and Customer Alerts API. Needs a
  free key. Minutes away are computed from the API's own prediction and
  arrival times, so the Pi's clock doesn't matter.
- **Metra**: GTFS-realtime trip updates and alerts, joined to Metra's static
  GTFS schedule (downloaded once a day to `cache_dir`, only the rows for your
  stop are kept). Needs an API token. Metra minutes do depend on a correct
  clock; the Pi has no RTC, so if its clock looks wrong the app uses the
  feed's own timestamp instead and shows `clock?` in the header.

The Metra host, auth parameter and endpoint paths are taken from Metra's
legacy API documentation and are not yet confirmed against the live service
(see the change's `design.md`, D4).

## What it shows when things go wrong

| Situation | Screen |
|---|---|
| API never answered since start | "waiting for CTA/Metra", with the last error and the retry interval |
| Invalid CTA key / unknown station | "cannot load arrivals" naming the problem |
| Metra token rejected / stop id not in the schedule | same, naming the problem |
| API stops answering | last data stays up, header shows `STALE 40s` |
| Predictions older than 5 minutes | CTA shows `--`; Metra falls back to scheduled times (`~`) |
| Alerts feed fails | arrivals keep updating; the alerts pane says "alerts unavailable" or `(stale 3m)` |
| One agency down | only that screen is affected |

## Setup

See the top-level README for keys and install. Config lives in
`/etc/pihome/transit-tui.toml` (mode 0600; the app warns if others can read
it). Keys never appear in logs or on screen. Logs go to
`<state_dir>/transit-tui.log` (default `/run/pihome/transit-tui.log`); set
`TRANSIT_TUI_LOG` to put them elsewhere and `RUST_LOG=debug` for more detail.

## Running standalone for development

No keys or Pi needed: a mock of both APIs ships as a cargo example. It writes a
ready-to-use config to `$TMPDIR/transit-tui-mock/transit-tui.toml`.

```sh
# Terminal 1: fake CTA + Metra APIs on http://127.0.0.1:8054
cargo run -p transit-tui --example mock_transit

# Terminal 2 (the path is printed by the mock):
cargo run -p transit-tui -- --config /tmp/transit-tui-mock/transit-tui.toml
```

Size terminal 2 to 60x20 to see the device layout (`tmux new -x 60 -y 20`).
Screens switch every 10 s in the mock config. Press `q` to quit.

- **Outage:** stop the mock with Ctrl-C; both screens turn stale. Restart it to
  watch them recover.
- **Console colors:** `PIHOME_COLOR=16` forces the 16-color theme used on the
  Linux console.

## Tests

```sh
cargo test -p transit-tui
```

The view tests are `insta` snapshots of the 60x20 screens in each state. After
an intentional layout change, review them with `cargo insta review` (or rerun
with `INSTA_UPDATE=always` and check the diff). API tests run against local
mock servers with synthetic fixtures built from the documented formats.
