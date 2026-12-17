# add-transit-tracker: status

**19/26 tasks done.** `transit-tui` shows one CTA station and one Metra stop on two alternating screens, with alerts. Fmt, clippy and all workspace tests pass. A live run against the mock APIs worked, including stale and recovery states.

## Open tasks

| Task | Needs |
|---|---|
| 2.1, 2.4 | CTA API key (real fixtures, HTTPS check) |
| 3.1, 3.2 | Metra token (confirm host, auth, endpoints; real fixtures) |
| 5.2 | `shellcheck` installed; real-root install untested |
| 5.3 | `scp`/`cross`/Pi commands in the docs unverified |
| 6.1 | On-device check on the 3.5" screen |

## Notes

- Metra URLs and auth follow Metra's legacy docs and are unconfirmed.
- With a wrong Pi clock, Metra uses the feed's timestamp as "now" (design D7 updated).
- Fresh installs rotate `transit-tui` before keys are set, so the slot shows the app restarting until you add a key.
- Nothing is committed.

## Next

Get the CTA key and Metra token, put them in `transit-tui.toml`, then rerun `/opsx:apply`.
