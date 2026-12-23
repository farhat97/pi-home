# Design

## Context

See proposal.md for motivation. The foundation from `add-pihole-dashboard` is in place: each app is its own binary in `apps/`, runs fullscreen in a tmux window, reads a TOML config from `/etc/pihome/`, and uses `pihome-ui` for header, theme, size guard and widgets. `apps/pihole-tui` is the reference: a poller thread running a current-thread tokio runtime sends results over an `mpsc` channel to a synchronous ratatui draw loop (250 ms frames), with `config.rs`, `api.rs`, `model.rs` and `view.rs` split apart and wiremock plus insta used in tests.

Constraints: 480x320 screen (60x20 cells minimum), Linux console limits (console-safe glyphs, 16 colors), Pi 4B in 32- or 64-bit builds, a Pi with no RTC (the clock can be wrong right after boot), and API keys that must stay out of logs and off the screen.

External data (field names below are from public docs and must be re-checked against live responses during implementation):
- **CTA Train Tracker** `ttarrivals.aspx?key=…&mapid=<station>&max=<n>&outputType=JSON`. Returns `ctatt.tmst`, `errCd`/`errNm`, `eta[]` with `staNm`, `stpDe`, `rt`, `destNm`, `trDr`, `prdt`, `arrT`, `isApp`, `isSch`, `isDly`, `isFlt`. Errors arrive with HTTP 200 and a non-zero `errCd`. Times are Chicago local without a zone. Free key, 100,000 requests/day.
- **CTA Customer Alerts** `alerts.aspx?outputType=JSON&activeonly=true&stationid=<mapid>`, no key. A single alert may be an object instead of an array.
- **Metra GTFS-realtime** (trip updates and alerts) plus the **static GTFS zip**. Metra's [developer page](https://metra.com/developers) requires an API key obtained through a license agreement. Per [Transitland](https://www.transit.land/feeds/f-metra~rt) the key goes in an `api_token` query parameter. Metra's [legacy API page](https://legacy.metra.com/metra-gtfs-api) lists host `gtfsapi.metrarail.com` with raw (`/gtfs/raw/tripUpdates.dat`, `/gtfs/raw/alerts.dat`) and JSON (`/gtfs/tripUpdates`, `/gtfs/alerts`) endpoints, but that page is marked legacy, so the host, auth and URLs are unconfirmed until verified with a real key. The realtime feed carries only updates keyed by trip and stop ids; names, headsigns and scheduled times live in the static GTFS.

## Goals / Non-Goals

**Goals:**
- One app that looks and behaves like `pihole-tui` (same module split, same stale/error handling, same chrome) but hosts two screens.
- Correct CTA minutes without time zone handling or a correct Pi clock; Metra minutes that are honest when the clock is untrustworthy.
- One agency failing, or being unconfigured, never disturbs the other.
- Parsing and layout fully testable offline.

**Non-Goals:**
- Extracting a shared "poller app" framework from the apps. Revisit with a third app.
- More than one station per agency, a generic multi-agency provider abstraction, or changes to the rotator, signal contract or `pihome-ui`.

## Decisions

**D1. One crate `apps/transit-tui` with two sources and one draw loop.** Modules: `config`, `cta` (client, decoding, model), `metra` (realtime client, `gtfs` static cache, model), `screens` (alternator and shared row/alert widgets), `view_cta`, `view_metra`, `main`. Each source is a small struct with its own poller, model and view; the draw loop owns both models. *Alternatives:* two separate apps would double config, install and tmux plumbing but nothing else; one screen per agency inside a shared abstraction is premature with two sources whose data shapes differ (CTA gives arrivals, Metra needs a schedule join).

**D2. Alternation is internal, not rotator-driven.** The rotator treats the app as one slot (dwell configured in `rotator.toml`). Inside it, the app alternates screens every `switch_s` seconds (default 20) using a monotonic timer, starting with CTA, showing `1/2`-style screen markers in the header next to the rotator indicator. With one agency configured the alternator is a no-op. *Alternative:* two rotator entries sharing the binary with a `--screen` flag: avoids internal timing but runs two processes and two tmux windows, and gives the alternation to the rotator's coarse dwell. Rejected for the added deploy surface; can be adopted later because the screens are already independent.

**D3. CTA minutes = `arrT − prdt`** from the same response (see Context), with elapsed monotonic time subtracted between polls. No chrono/time zone database; only the `YYYY-MM-DDTHH:MM:SS` difference, parsed with a tiny days-from-civil function; a bad row is dropped, not the poll.

**D4. Metra realtime via protobuf, JSON as fallback.** Decode `FeedMessage` with `prost` and a vendored copy of `gtfs-realtime.proto` compiled at build time (committed generated code, so cross-builds don't need `protoc`). If the JSON endpoints are confirmed and stable, decoding them with `serde` avoids the protobuf dependency on armv7; the first Metra task is to confirm which path the live API supports and record the decision here. Only trip updates for trips that stop at the configured stop id are kept.

**D5. Metra static GTFS is cached and reduced.** On start and then at most daily, download the GTFS zip to `/var/cache/pihome/metra-gtfs.zip` (atomic temp-file + rename, conditional request if the server supports it). Parse with `zip` + `csv`, streaming `stop_times.txt` and keeping only rows for the configured stop id, joined with `trips` (route, headsign, direction, service) and `calendar`/`calendar_dates` to know which trips run today. The reduced index (a few hundred rows) is rebuilt after each download. A cached copy is used when a refresh fails. *Alternative:* load the whole feed into memory: wasteful on a Pi, and Metra's `stop_times` is large.

**D6. Metra departure assembly.** For "today" and the next few hours, take scheduled departures at the stop from the index, apply realtime updates by `trip_id` (predicted time or delay), drop `CANCELED` trips (counting them), and mark trips with no update as schedule-only. Times are Unix epochs from the feed; scheduled times are local wall-clock strings from GTFS, so the stop's agency time zone (`America/Chicago`, from `agency.txt`) is needed to place them on the timeline. The only zone-dependent code is one small function with unit tests across DST; Metra scheduled times past midnight (`25:10:00`) are handled. *Alternative:* skip the schedule and show only trips in the realtime feed: misses trips with no update and cannot show headsigns reliably.

**D7. Clock trust.** Metra minutes depend on the Pi's clock, unlike CTA. The clock is trusted when it is later than a build-time floor date (2026-01-01) and, when a realtime feed has loaded, within 15 minutes of the feed header's timestamp. When it is not trusted, the app uses the feed's own timestamp, advanced by the time since it arrived, as "now", so departures are still placed correctly, and the header shows `clock?`. If the clock is untrusted and no feed has loaded yet, the Metra screen waits ("clock not set; waiting for realtime feed") instead of guessing. This is a small, testable predicate. *Alternative considered:* assume NTP works, which is usually true, but the first minute after boot would show wrong data silently. *Earlier draft:* show scheduled times only while untrusted; rejected because without a trustworthy "now" it cannot tell which scheduled trips are upcoming.

**D8. Independent pollers, tagged updates.** Four tasks on one current-thread runtime (CTA arrivals 30 s, CTA alerts 300 s, Metra trip updates 30 s, Metra alerts 300 s, plus the daily GTFS refresh) send tagged messages to the draw loop. Models track their own last-success instants. Trip update and arrival intervals have a 15 s floor; at 30 s each agency makes under 3,000 requests/day.

**D9. Typed errors per source.** CTA: `Network`, `Auth`, `Station`, `Decode`. Metra: `Network`, `Auth` (401/403), `Stop` (id not in the schedule), `Schedule` (no usable static data), `Decode`. `Auth`/`Station`/`Stop` replace the list on that screen with a message; `Network` shows a stale banner over the last data. CTA `errCd` values and Metra's auth failure shape are pinned by fixtures captured from the real APIs, not assumed from docs.

**D10. Key handling.** Both secrets are query parameters (CTA `key`, Metra `api_token`). The HTTP clients never log URLs; `reqwest` errors go through `without_url` before reaching logs or the screen. A test asserts neither secret appears in captured logs of failing requests. The config permission check is copied from `pihole-tui` (promoting it to `pihome-ui` is deferred per Non-Goals).

**D11. Layouts for 60x20.**
```
+- transit ------------------------ 1/2 [o o *] 18s -+
| BELMONT   Red  Brown  Purple              updated 4s |
+------------------------------------------------------+
| RED  > Howard           Due    [||||||||||||||||]    |
| RED  > Howard          11 min                        |
| RED  < 95th/Dan Ryan    4 min  [||||||||||........]  |
| BRN  > Kimball          7 min  [|||||||...........]  |
| BRN  < Loop            13 min                        |
+- alerts --------------------------------------------+
| ! Red: minor delays near Jackson                     |
| +2 more                                              |
+------------------------------------------------------+

+- transit ------------------------ 2/2 [o o *] 8s --+
| RAVENSWOOD  UP-N                    updated 12s      |
+------------------------------------------------------+
| > Union Station  (inbound)                           |
|   7:42a   4 min                                      |
|   8:12a  +6 ! 12 min                                 |
|   8:42a ~ 39 min                                     |
| < Kenosha  (outbound)                                |
|   7:55a  17 min                                      |
|   8:25a  47 min                                      |
+- alerts --------------------------------------------+
| UP-N: Inbound 8:12 delayed, signal problem           |
| 1 canceled                                           |
+------------------------------------------------------+
```
Both screens use a fixed 4-row alerts pane and give the rest to rows, cutting the farthest departures when space runs out. Delays show `+N !`, schedule-only rows show `~`, so nothing relies on color. CTA line codes map to 3-letter labels and the nearest of the 16 console colors; Metra shows its route id as text. The CTA meter fill is `1 − minutes/10` via the existing `Meter` widget.

**D12. Alerts selection.** CTA: station-filtered, sorted by `SeverityScore`. Metra: alerts whose informed entities name the configured stop or its route, newest first. Both truncate with `pihome_ui::widgets::fit` and show "+N more".

**D13. No urgent signals.** The app does not use the signal contract (rush-hour and "train due" behavior is out of scope); omitting `signal_name` keeps adding it later backward compatible.

**D14. Tests.** wiremock-backed tests for each client (success, error cases, malformed rows, single-object CTA alerts, protobuf or JSON Metra fixtures, 401), pure unit tests for time math (CTA difference, Metra zone and DST, past-midnight times), GTFS reduction on a small fixture zip, departure assembly, clock-trust predicate, alternator timing, and insta snapshots of both screens at 60x20 for ok, stale, error, empty and one-agency-only states, asserted console-safe via `pihome_ui::testing`. A `mock_transit` example serves fixtures for both agencies so layouts can be run on a dev machine without keys.

## Risks / Trade-offs

- **[Metra API host, auth or format differs from the legacy docs]** → Task 3.1 verifies against the live API with a real token before fixtures are captured, and D4 allows protobuf or JSON.
- **[Metra token requires a license agreement and approval]** → Called out in the proposal and README; the app works with only CTA configured, so it can be built and verified in two stages.
- **[Static GTFS is large or its schema has quirks (past-midnight times, calendar_dates exceptions, frequency-less trips)]** → Streaming parse that retains only the stop's rows; unit tests with a trimmed fixture feed; cached fallback.
- **[Wrong Pi clock after boot]** → Clock-trust predicate (D7) so Metra shows schedule-only data rather than wrong minutes; CTA is immune by D3.
- **[Protobuf adds build complexity on armv7]** → Commit generated code, avoid `protoc` at build time; JSON fallback if needed.
- **[Internal alternation duplicates rotator-like logic]** → Kept to a tiny timer (D2); the screens are independent so they can be split into two rotator entries later.
- **[CTA or Metra change field names]** → Tolerant decoding (`serde` defaults, optional fields), a bad row drops only itself, fixtures come from real responses.
- **[Keys in query strings can appear in server or proxy logs]** → Unavoidable with both APIs; both keys are free and revocable.
- **[Plain-HTTP CTA endpoint]** → Use HTTPS (rustls is already built in) after confirming it works; fall back to HTTP only if needed and note it in the README.

## Migration Plan

Additive. Build, run `install.sh` (rerun-safe): installs the binary, a 0600 `transit-tui.toml`, the cache directory owned by the pihome user, appends `transit-tui` to `/etc/pihome/apps` if absent, and prints the `[[apps]] name = "transit-tui"` snippet to add to the user-edited `rotator.toml` (fresh installs get it from the example). Rollback: remove the line from `apps` and `rotator.toml`, or `install.sh uninstall`, which also removes the binary and cache.

## Open Questions

- Which CTA station and Metra stop go in the example config (the mockups use Belmont `mapid` 41320 and a UP-N stop). Only affects the example file.
- Default dwell for the combined slot (suggest 90 s, i.e. about four screen switches) and the default `switch_s` of 20. Tune on the device.
