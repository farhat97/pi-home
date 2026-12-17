# pi-home

Raspberry Pi home gadget: btop-style terminal dashboards on the Pi's 3.5"
GPIO display (Pi-hole stats, CTA and Metra arrivals), one fullscreen app at a
time, rotating on a schedule. Planned
and tracked with [OpenSpec](openspec/).

```
systemd
 ├─ pihome-session.service   tmux session "pihome" on tty1, status bar off
 │    ├─ window pihole-tui    (each app in a respawn loop)
 │    └─ window transit-tui
 └─ pihome-rotator.service   tmux select-window on a schedule,
                             writes /run/pihome/state.json, reads signals/
```

| Path | What |
|---|---|
| `crates/pihome-ui` | Shared theme, panes, meters, graphs, header chrome, size guard, rotator file contract. See its [README](crates/pihome-ui/README.md). |
| `crates/pihome-rotator` | Switches tmux windows, publishes rotation state, honours urgent signals. |
| `apps/pihole-tui` | Pi-hole v6 dashboard. See its [README](apps/pihole-tui/README.md). |
| `apps/transit-tui` | CTA arrivals and Metra departures, two alternating screens. See its [README](apps/transit-tui/README.md). |
| `deploy/` | systemd units, `tmux.conf`, respawn wrapper, example configs, `install.sh`. |

## Prerequisites

- Raspberry Pi 4B with Raspberry Pi OS, 64-bit (`aarch64`) or 32-bit (`armv7`)
  (Lite, or set to boot to console: `sudo raspi-config` → *System Options* →
  *Boot* → *Console*). Check which with `dpkg --print-architecture` (`arm64` or
  `armhf`); `uname -m` can say `aarch64` on a 32-bit OS, and a binary built for
  the wrong one fails with "No such file or directory".
- The 3.5" display working as the **console** on tty1 (the text login prompt
  shows up on it). Driver setup depends on the panel and isn't covered here.
- **Pi-hole v6**, installed with its official installer
  (`curl -sSL https://install.pi-hole.net | bash`). The v5 API is not supported.
- `tmux` on the Pi: `sudo apt install tmux`.
- On the build machine: Rust (via rustup) and, for cross-compiling,
  [`cross`](https://github.com/cross-rs/cross) plus Docker or Podman.

### Console font

The layouts target a **60x20** grid: 480x320 px with an 8x16 font. Terminus
8x16 is the font used. Set it in `/etc/default/console-setup`:

```sh
FONTFACE="Terminus"
FONTSIZE="8x16"
```

then `sudo setupcon` (or reboot). With a 6x12 font the grid is 80x26, which
also works but is hard to read at arm's length. Below 60x20 every app shows
"terminal too small" instead of its layout.

## Build

Cross-compile on a laptop (needs Docker running; `Cross.toml` sets the target):

```sh
cargo install cross --locked
# 64-bit Pi OS (arm64):
cross build --release --target aarch64-unknown-linux-gnu --workspace
# 32-bit Pi OS (armhf):
cross build --release --target armv7-unknown-linux-gnueabihf --workspace
```

The binaries land in `target/<target>/release/` (`pihome-rotator`, `pihole-tui`,
`transit-tui`).

Or build on the Pi itself (slower): install Rust there and run
`cargo build --release --workspace`; the binaries land in `target/release/`.

Tests run anywhere: `cargo test --workspace`. The tmux integration test needs
`tmux` installed.

## Install on the Pi

Copy the deploy directory and the three binaries to the Pi, side by side:

```sh
rel=target/aarch64-unknown-linux-gnu/release   # or target/armv7-unknown-linux-gnueabihf/release
ssh pi@pi.local mkdir -p pihome
scp -r deploy/* $rel/pihome-rotator $rel/pihole-tui $rel/transit-tui pi@pi.local:pihome/
```

Then on the Pi:

```sh
cd ~/pihome
sudo ./install.sh
```

The script, which is safe to rerun for upgrades:

- creates a `pihome` system user,
- installs the binaries to `/usr/local/bin` and the helper scripts to
  `/usr/local/lib/pihome`,
- installs configs to `/etc/pihome/` (`rotator.toml`, `apps`,
  `pihole-tui.toml` and `transit-tui.toml` with mode 0600, `tmux.conf`);
  existing configs are kept, but an older `apps` file gets `transit-tui`
  appended and the script prints the `[[apps]]` entry to add to your
  `rotator.toml`,
- creates `/var/cache/pihome`, where the Metra schedule download is cached,
- installs and enables `pihome-session.service` and `pihome-rotator.service`,
  disables `getty@tty1` (the login prompt), and (re)starts both services.

Finally, give the dashboard its Pi-hole password:

1. Create an app password in the Pi-hole web UI (*Settings → Web interface /
   API*, Expert mode, *Configure app password*). It's shown once.
2. `sudo nano /etc/pihome/pihole-tui.toml` and set `password = "..."`.
   The file stays `0600`, owned by `pihome`.
3. The app re-reads its config when it restarts: `sudo systemctl restart pihome-session`.

The display should now show the Pi-hole dashboard, and it comes back on every
boot with no login prompt.

### CTA and Metra arrivals

The `transit-tui` app shows one CTA station and one Metra stop, on two screens
that alternate every 20 seconds inside its single rotation slot. Each is
optional: configure either section of `/etc/pihome/transit-tui.toml`, or both.
Until a section has its key, the app refuses to start (the slot shows it
restarting), so set at least one before relying on the rotation.

1. **CTA key** (free): apply at
   <https://www.transitchicago.com/developers/traintrackerapply/>, then set
   `[cta] key`. Set `station` to your station's `mapid` (for example `41320`
   is Belmont); CTA publishes the list in its Train Tracker documentation.
2. **Metra token**: request a GTFS-realtime API key at
   <https://metra.com/developers> (it requires agreeing to Metra's license
   agreement), then set `[metra] token`. Set `stop_id` to your station's GTFS
   stop id (for example `RAVENSWOOD`), found in `stops.txt` of Metra's static
   GTFS feed. The default Metra URLs come from Metra's legacy API page; if
   Metra has moved them, override `api_url` and `gtfs_url` in the same section.
3. `sudo systemctl restart pihome-session`.

The first Metra start downloads the static schedule (cached in
`/var/cache/pihome`, refreshed daily), so that screen shows "waiting for Metra
schedule" for a few seconds. Logs: `/run/pihome/transit-tui.log`.

To try it with no keys or Pi, see the app's [README](apps/transit-tui/README.md).

### Configuration

| File | Purpose |
|---|---|
| `/etc/pihome/apps` | One line per tmux window: `NAME COMMAND...` |
| `/etc/pihome/rotator.toml` | Rotation order, dwell time per app (default 60 s), session name, state dir |
| `/etc/pihome/pihole-tui.toml` | API URL, password, refresh intervals |
| `/etc/pihome/transit-tui.toml` | CTA key and station, Metra token and stop, refresh and screen-switch intervals |
| `/etc/pihome/tmux.conf` | Display session look; overwritten on reinstall |

After editing `apps` or `tmux.conf`: `sudo systemctl restart pihome-session`.
After editing `rotator.toml`: `sudo systemctl restart pihome-rotator`.

## Running pihome via SSH

Everything here runs on the Pi, so connect from your laptop first. If your
terminal sets an unusual `TERM` (kitty sends `xterm-kitty`), tmux and the apps
fail with "missing or unsuitable terminal". Either install the terminfo on the
Pi (`sudo apt install kitty-terminfo`) or connect with a common one:

```sh
TERM=xterm-256color ssh -t pi@pi.local
```

A terminal smaller than 60x20 shows "terminal too small" in the apps (and, when
attached to the display session, shrinks the physical layout until you detach),
so make the window at least that big.

### The whole display

The display is a tmux session owned by the `pihome` user. Attach read-only to
see exactly what the screen shows, while rotation carries on:

```sh
TERM=xterm-256color ssh -t pi@pi.local 'sudo -u pihome tmux attach -r -t =pihome'
```

Detach with `Ctrl-b d`. Read-only mode (`-r`) stops keystrokes from reaching
the apps. Windows are sized to the smallest attached client, so a bigger SSH
terminal won't change the physical layout. You see whichever app the rotator
has selected, so wait for the one you want (each stays up for its `dwell_s`,
and the transit app alternates CTA and Metra every `switch_s`).

### One app on its own

To look at a single app regardless of the rotation, run it in your SSH
terminal as the service user. Use a scratch state directory: by default both
apps write their rotator signal files and logs to `/run/pihome`, and a second
instance there would overwrite the live app's files. This copies the config
(keys included) with the state directory changed, and keeps the copy private:

Pick the app, then run the block (it works for both):

```sh
app=transit-tui      # or: app=pihole-tui
sudo -u pihome sh -c "
  umask 077; mkdir -p /tmp/pihome-test
  sed 's|^state_dir *=.*|state_dir = \"/tmp/pihome-test\"|' /etc/pihome/$app.toml > /tmp/pihome-test/$app.toml
  TERM=\${TERM:-xterm-256color} /usr/local/bin/$app --config /tmp/pihome-test/$app.toml"
```

Quit with `Ctrl-C`, then delete the copy: `sudo rm -rf /tmp/pihome-test`. The
run's log is `/tmp/pihome-test/$app.log`.

After editing a config, the display's own copy of the app picks it up when it
restarts: `sudo pkill transit-tui` (or `pihole-tui`) is enough, because the
session relaunches it. Use `sudo systemctl restart pihome-session` after
changing `apps` or `tmux.conf`.

### Checks

```sh
cat /run/pihome/state.json                 # what the rotator is doing
ls /run/pihome/signals/                    # apps asking for the screen
journalctl -u pihome-rotator -f            # rotator log
cat /run/pihome/pihole-tui.log             # dashboard log
cat /run/pihome/transit-tui.log            # transit log
systemctl status pihome-session pihome-rotator
```

## Roll back

```sh
cd ~/pihome
sudo ./install.sh uninstall          # stop and remove services and binaries,
                                     # re-enable and start the tty1 login
sudo ./install.sh uninstall --purge  # also delete /etc/pihome and the pihome user
```

Without `--purge` the configs (including the app password and transit keys) stay in
`/etc/pihome` for a later reinstall. To revoke the app password itself,
create a new one in the Pi-hole web UI.
