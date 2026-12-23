# Tasks

## 1. Crate scaffold and config

- [x] 1.1 Add `apps/transit-tui` to the workspace with the same dependency set as `pihole-tui`; verify `cargo build -p transit-tui` succeeds on the host
- [x] 1.2 Implement `config.rs` with `[cta]` (key, station, per-direction limit 2, arrivals refresh 30s with 15s floor, alerts 300s), `[metra]` (token, stop id, departures per direction 3, trip updates 30s with 15s floor, alerts 300s), `switch_s` 20, cache and state dirs; `deny_unknown_fields`; a present section without key/id is an error; neither section is an error; secrets redacted in `Debug`; verify unit tests for each scenario in the spec's "Configuration" requirement
- [x] 1.3 Add the 0600 permission warning for the config file; verify a test with a world-readable temp file returns a warning naming the file

## 2. CTA source

- [ ] 2.1 Capture real Train Tracker and Customer Alerts responses (success, invalid key, invalid station, empty, single-object alerts) as fixtures under `apps/transit-tui/tests/fixtures/cta`; verify each is valid JSON and contains no real API key
- [x] 2.2 Implement the CTA arrivals client with typed errors (`Network`, `Auth`, `Station`, `Decode`) and tolerant decoding; verify wiremock tests for success, both `errCd` errors returned with HTTP 200, HTTP 500, and a malformed row
- [x] 2.3 Implement the CTA alerts client (station-filtered, object-or-array); verify wiremock tests for zero, one and many alerts
- [ ] 2.4 Confirm the CTA endpoint works over HTTPS with rustls and record the result in design.md and the README; verify with a real request using a developer key (manual, not committed)
- [x] 2.5 Implement CTA timestamp parsing, `arrT − prdt` minutes (midnight and year rollover), grouping, per-direction limit, soonest-first order, "Due", delayed and scheduled flags, and elapsed-time countdown; verify unit tests per spec scenario

## 3. Metra source

- [ ] 3.1 With a real Metra token, verify the live host, auth parameter and whether the protobuf and JSON trip update and alerts endpoints work; record the decision for D4 in design.md; verify by a written note in design.md listing the confirmed URLs and the auth failure shape (manual, token not committed)
- [ ] 3.2 Capture real Metra fixtures (trip updates, alerts, 401 response) and a small trimmed static GTFS zip containing the chosen stop, past-midnight times and a calendar exception; verify the files contain no token and the zip stays under 200 KB
- [x] 3.3 Implement realtime decoding (generated protobuf code committed, or JSON per 3.1) and the Metra client with typed errors (`Network`, `Auth`, `Stop`, `Schedule`, `Decode`); verify wiremock tests for success, 401, HTTP 500 and a malformed entity
- [x] 3.4 Implement the static GTFS cache: download to `/var/cache/pihome` with atomic rename, at-most-daily refresh, cached fallback when refresh fails, streaming reduction to the configured stop's rows joined to trips, routes and service calendars; verify tests on the fixture zip for first start, failed refresh with cache, and no schedule at all
- [x] 3.5 Implement departure assembly: schedule joined with realtime by trip id, delay calculation, canceled-trip count, schedule-only marking, `America/Chicago` placement including DST and `25:10:00` times, and the clock-trust predicate; verify unit tests per spec scenario and a DST-transition test
- [x] 3.6 Implement the Metra alerts client and filtering by stop or route, newest first, with "+N more"; verify wiremock tests including an alert that does not affect the stop

## 4. App state, alternation and views

- [x] 4.1 Implement per-source models for waiting / ok / stale / error states with independent last-success tracking and the 5-minute rule for live predictions; verify unit tests with a fake clock for each stale and recovery scenario, including one source failing while the other is healthy
- [x] 4.2 Implement the alternator (CTA first, `switch_s` timer, one-agency no-op, active-screen marker, hidden screens keep polling); verify unit tests with a fake clock for alternation, one-agency-only, and a screen in an error state still taking its turn
- [x] 4.3 Implement the CTA view using `pihome_ui` chrome, theme, size guard, `pane` and `Meter` (station header with line names, rows, meter for ≤10 min, `!`/`~` markers, line colors with 16-color fallback, alerts pane, error and empty states); verify insta snapshots at 60x20 and 80x30 for ok, stale, auth error, station error, empty, and too-small, all console-safe
- [x] 4.4 Implement the Metra view (stop and route header, direction groups, scheduled time plus minutes, `+N !` delay, `~` schedule-only, canceled note, clock-untrusted note, alerts pane, token/stop/schedule error states); verify insta snapshots at 60x20 for the same set of states, all console-safe
- [x] 4.5 Implement `main.rs`: pollers for each source plus the daily GTFS refresh on a current-thread runtime, channel to the draw loop, 250 ms frames, rotation indicator from `StateDir`, clean quit; verify with the mock server by running the app and checking it draws, alternates, updates, and survives a mock outage and restart
- [x] 4.6 Add `examples/mock_transit.rs` serving CTA and Metra fixtures; verify `cargo run -p transit-tui --example mock_transit` plus the app against it works without keys
- [x] 4.7 Add a log-capture test that fails a request for each agency and asserts neither the CTA key nor the Metra token appears in logs or error strings; verify it passes

## 5. Deploy and docs

- [x] 5.1 Add `deploy/transit-tui.example.toml` (documented `[cta]` and `[metra]` sections, placeholders, example stations), add `transit-tui` to `apps.example` and `rotator.example.toml`; verify the rotator config parses with the rotator's tests or a dry run
- [ ] 5.2 Update `install.sh` to install the binary, a 0600 config (never overwriting edits), the cache directory owned by the service user, append to `/etc/pihome/apps` if absent, print the `rotator.toml` snippet and a "set your CTA key, Metra token and stations" hint, and remove binary and cache on uninstall; verify with `shellcheck` and a run against a temp root (rerun leaves an edited config unchanged)
- [ ] 5.3 Document setup in `README.md` and the Pi setup notes (getting a CTA key, requesting a Metra key through the license agreement, finding the CTA `mapid` and Metra stop id, enabling one or both agencies, adding to rotation, cross-compiling for armv7/aarch64); verify every documented command runs as written
- [x] 5.4 Run `cargo fmt --check`, `cargo clippy --workspace -- -D warnings`, and `cargo test --workspace`; verify all pass and the existing pihole and rotator tests are unaffected

## 6. On-device check

- [ ] 6.1 Build for the Pi, install, and verify on the 3.5" screen that both screens render without wrapping and alternate, the app sits in rotation without taking over the screen, each agency recovers independently after unplugging the network, and Metra shows schedule-only times when the clock is wrong

## Workflow follow-up

- Archive the change after the on-device check, syncing the `transit-tracker` spec into `openspec/specs/`.
