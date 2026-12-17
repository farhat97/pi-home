#!/bin/sh
# Installs (or removes) pi-home on the Raspberry Pi. Run as root on the Pi,
# from a copy of the deploy/ directory with the binaries next to it.
#
#   sudo ./install.sh                     install or upgrade (safe to rerun)
#   sudo ./install.sh uninstall           roll back: stop, remove, restore tty1 login
#   sudo ./install.sh uninstall --purge   also delete /etc/pihome and the pihome user
#
# Binaries are taken from $BIN_DIR, default: the directory containing this
# script, then ../target/{aarch64-unknown-linux-gnu,armv7-unknown-linux-gnueabihf}/release.
#
# DESTDIR=/some/dir stages everything under that directory without touching
# the system (no root, users or systemd needed); it is meant for testing.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
user=pihome
root=${DESTDIR:-}
bin=$root/usr/local/bin
lib=$root/usr/local/lib/pihome
conf=$root/etc/pihome
units=$root/etc/systemd/system
cache=$root/var/cache/pihome
services="pihome-session.service pihome-rotator.service"

say() { printf 'pihome: %s\n' "$*"; }
die() { printf 'pihome: error: %s\n' "$*" >&2; exit 1; }

[ -n "$root" ] || [ "$(id -u)" -eq 0 ] || die "run as root (sudo $0 $*)"

find_bin() {
    for d in ${BIN_DIR:-} "$here" \
        "$here/../target/aarch64-unknown-linux-gnu/release" \
        "$here/../target/armv7-unknown-linux-gnueabihf/release"; do
        [ -x "$d/$1" ] && { echo "$d/$1"; return; }
    done
    die "binary $1 not found; build it (see README) or set BIN_DIR"
}

# Copies a config into place only if it isn't there yet, so reruns keep edits.
install_config() { # SRC DEST MODE OWNER
    if [ -e "$2" ]; then
        say "keeping existing $2"
    elif [ -n "$root" ]; then
        install -m "$3" "$1" "$2"
        say "installed $2"
    else
        install -m "$3" -o "${4%:*}" -g "${4#*:}" "$1" "$2"
        say "installed $2"
    fi
}

# Lists an app in the apps file if it isn't there yet (upgrades keep edits).
ensure_app() { # NAME
    if grep -Eq "^[[:space:]]*$1[[:space:]]" "$conf/apps"; then
        return
    fi
    grep -E "^[[:space:]]*$1[[:space:]]" "$here/apps.example" >> "$conf/apps" \
        || die "$1 missing from $here/apps.example"
    say "added $1 to $conf/apps"
}

# True if a TOML key has a non-empty, uncommented value in a file.
has_value() { # FILE KEY
    grep -Eq "^[[:space:]]*$2[[:space:]]*=[[:space:]]*\"[^\"]+\"" "$1"
}

do_install() {
    command -v tmux >/dev/null || die "tmux is not installed (sudo apt install tmux)"
    if [ -z "$root" ]; then
        systemctl list-unit-files pihole-FTL.service >/dev/null 2>&1 \
            || say "warning: pihole-FTL.service not found; the dashboard needs Pi-hole v6"
    fi

    rotator=$(find_bin pihome-rotator)
    tui=$(find_bin pihole-tui)
    transit=$(find_bin transit-tui)

    if [ -z "$root" ] && ! id "$user" >/dev/null 2>&1; then
        useradd --system --home-dir /var/lib/pihome --create-home \
            --shell /usr/sbin/nologin "$user"
        say "created user $user"
    fi

    install -d -m 0755 "$bin" "$lib" "$units"
    install -m 0755 "$rotator" "$tui" "$transit" "$bin/"
    install -m 0755 "$here/run-app" "$here/start-session" "$lib/"

    if [ -n "$root" ]; then
        install -d -m 0750 "$conf"
        install -d -m 0755 "$cache"
    else
        install -d -m 0750 -o root -g "$user" "$conf"
        # The Metra schedule download is cached here by the service user.
        install -d -m 0755 -o "$user" -g "$user" "$cache"
    fi
    install -m 0644 "$here/tmux.conf" "$conf/tmux.conf"
    install_config "$here/apps.example" "$conf/apps" 0644 root:root
    install_config "$here/rotator.example.toml" "$conf/rotator.toml" 0644 root:root
    install_config "$here/pihole-tui.example.toml" "$conf/pihole-tui.toml" 0600 "$user:$user"
    install_config "$here/transit-tui.example.toml" "$conf/transit-tui.toml" 0600 "$user:$user"
    # These hold secrets: always owner-only, even if they were loosened.
    for f in pihole-tui.toml transit-tui.toml; do
        [ -n "$root" ] || chown "$user:$user" "$conf/$f"
        chmod 0600 "$conf/$f"
    done
    # Upgrades keep an edited apps file; make sure the new app is started.
    ensure_app transit-tui

    for s in $services; do
        install -m 0644 "$here/systemd/$s" "$units/$s"
    done
    if [ -z "$root" ]; then
        systemctl daemon-reload

        # The session owns tty1 from now on.
        systemctl disable getty@tty1.service >/dev/null 2>&1 || true
        systemctl enable $services
        # Restart so upgraded binaries and units take effect.
        systemctl restart $services
    fi
    say "installed; the display should show the dashboard now"
    if ! grep -Eq '^[[:space:]]*password[[:space:]]*=[[:space:]]*"[^"]+"' "$conf/pihole-tui.toml"; then
        say "next: put your Pi-hole app password in $conf/pihole-tui.toml"
    fi
    if ! has_value "$conf/transit-tui.toml" key && ! has_value "$conf/transit-tui.toml" token; then
        say "next: put your CTA key and/or Metra token and stations in $conf/transit-tui.toml"
    fi
    # rotator.toml is yours to edit, so an upgrade only tells you what to add.
    if ! grep -Eq '^[[:space:]]*name[[:space:]]*=[[:space:]]*"transit-tui"' "$conf/rotator.toml"; then
        say "to rotate the transit screens, add this to $conf/rotator.toml:"
        printf '\n[[apps]]\nname = "transit-tui"\ndwell_s = 90\n\n'
    fi
}

do_uninstall() {
    purge=${1:-}
    for s in $services; do
        [ -n "$root" ] || systemctl disable --now "$s" >/dev/null 2>&1 || true
        rm -f "$units/$s"
    done
    if [ -z "$root" ]; then
        systemctl daemon-reload
        systemctl enable getty@tty1.service
        systemctl start getty@tty1.service
    fi
    rm -f "$bin/pihome-rotator" "$bin/pihole-tui" "$bin/transit-tui"
    rm -rf "$lib" "$cache"
    [ -n "$root" ] || rm -rf /run/pihome
    if [ "$purge" = "--purge" ]; then
        rm -rf "$conf"
        if [ -z "$root" ] && id "$user" >/dev/null 2>&1; then
            userdel --remove "$user" 2>/dev/null || userdel "$user"
        fi
        say "removed configs and user $user"
    else
        say "kept $conf and user $user (use --purge to remove)"
    fi
    say "uninstalled; tty1 login restored"
}

case "${1:-install}" in
    install) do_install ;;
    uninstall) do_uninstall "${2:-}" ;;
    *) die "usage: $0 [install | uninstall [--purge]]" ;;
esac
