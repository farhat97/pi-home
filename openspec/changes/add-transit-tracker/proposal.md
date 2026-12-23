# Proposal

## Why

The pi-home display rotates between fullscreen apps, but Pi-hole is the only one so far. The next app from the original dashboard design is a transit tracker: a glance at the 3.5" screen on the way out the door should say when the next trains leave from the two stations that matter, one CTA and one Metra, and whether those lines have problems.

## What Changes

- Add `transit-tui`, a fullscreen terminal app with two screens that alternate on a short timer inside its single rotation slot: a CTA screen and a Metra screen, each using the full 60x20 area.
- CTA screen: live arrivals for one configured CTA station, grouped by line and direction (CTA Train Tracker API), with a service alerts pane (CTA Customer Alerts API).
- Metra screen: upcoming departures for one configured Metra stop, both directions, built from Metra's GTFS-realtime trip updates joined to the static GTFS schedule, with a service alerts pane from Metra's alerts feed.
- Add a config file (`transit-tui.toml`) with a `[cta]` and a `[metra]` section (API key or token, station or stop id, intervals) and a screen-switch interval, installed with mode 0600 like the Pi-hole config. A missing section disables that screen.
- Cache the Metra static GTFS schedule on disk and refresh it daily.
- Wire the app into the deploy assets: `apps` list, rotator example config, install script (binary, config, cache directory, uninstall).
- Reuse the existing rotator contract, shared header and theme unchanged. The app joins the normal rotation and raises no urgent signals.

Out of scope: more than one station per agency, rush-hour rotation weighting, "train due soon" jump-to-app interrupts, bus tracking, ticketing or fares, and any change to the rotator or `pihome-ui`.

## Capabilities

### New Capabilities
- `transit-tracker`: live CTA arrivals and Metra departures for one configured station each, with service alerts, stale-data and error handling, key handling, and alternating fullscreen screens on the 480x320 display.

### Modified Capabilities
<!-- None. The existing rotator and chrome specs already cover how a new app plugs in. -->

## Impact

- New crate `apps/transit-tui` (workspace member), reusing `pihome-ui`, `reqwest`, `tokio`, `ratatui`, `serde`, `wiremock` (tests) already in the workspace, plus new dependencies for GTFS-realtime protobuf decoding (`prost`) and reading the static GTFS zip (`zip`, `csv`).
- `deploy/`: new `transit-tui.example.toml`, entries in `apps.example` and `rotator.example.toml`, changes to `install.sh` (including a cache directory such as `/var/cache/pihome`).
- `README.md` and the Pi setup notes get a short transit section.
- Network: outbound calls from the Pi to `lapi.transitchicago.com` and to Metra's GTFS host. Requires two keys from the user: a free CTA Train Tracker key and a Metra GTFS-realtime API key (obtained by agreeing to Metra's license agreement).
