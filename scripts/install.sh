#!/usr/bin/env bash
# Builds Friday from this checkout, installs `friday` and `fridayd`, and (re)starts fridayd
# as a background service that runs whenever you're logged in. Safe to run again after
# every `git pull` or code change: that's how you update.
#
#   scripts/install.sh               build, install, restart the service
#   scripts/install.sh --no-service  build and install only; run fridayd yourself
#   scripts/install.sh --uninstall   stop the service and remove the binaries
#                                    (keeps your config, data and keychain entries)
set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
bin_dir="$HOME/.cargo/bin"
fridayd="$bin_dir/fridayd"
label="dev.friday.fridayd"

say() { printf '\033[1m==> %s\033[0m\n' "$*"; }

# --- service helpers -------------------------------------------------------------------

mac_plist="$HOME/Library/LaunchAgents/$label.plist"
mac_log="$HOME/Library/Logs/friday/fridayd.log"
mac_target="gui/$(id -u)"
linux_unit="$HOME/.config/systemd/user/fridayd.service"

mac_stop() {
    if launchctl print "$mac_target/$label" >/dev/null 2>&1; then
        launchctl bootout "$mac_target/$label" 2>/dev/null || true
        # bootout returns before the job is gone; wait so bootstrap doesn't fail.
        for _ in $(seq 50); do
            launchctl print "$mac_target/$label" >/dev/null 2>&1 || break
            sleep 0.1
        done
    fi
}

mac_start() {
    mkdir -p "$(dirname "$mac_plist")" "$(dirname "$mac_log")"
    sed -e "s|@FRIDAYD@|$fridayd|" -e "s|@LOG@|$mac_log|" \
        "$repo/packaging/$label.plist" >"$mac_plist"
    mac_stop
    launchctl bootstrap "$mac_target" "$mac_plist"
}

linux_start() {
    mkdir -p "$(dirname "$linux_unit")"
    sed -e "s|@FRIDAYD@|$fridayd|" "$repo/packaging/fridayd.service" >"$linux_unit"
    systemctl --user daemon-reload
    systemctl --user enable fridayd >/dev/null
    systemctl --user restart fridayd
}

linux_stop() {
    if [ -f "$linux_unit" ]; then
        systemctl --user disable --now fridayd 2>/dev/null || true
        rm -f "$linux_unit"
        systemctl --user daemon-reload
    fi
}

# --- commands --------------------------------------------------------------------------

os="$(uname -s)"
mode="${1:-install}"

case "$mode" in
--uninstall)
    say "Stopping the fridayd service"
    case "$os" in
    Darwin) mac_stop; rm -f "$mac_plist" ;;
    Linux) linux_stop ;;
    esac
    say "Removing friday and fridayd from $bin_dir"
    rm -f "$bin_dir/friday" "$fridayd"
    echo "Your config, data and keychain entries are untouched."
    exit 0
    ;;
install | --no-service) ;;
*)
    echo "usage: $0 [--no-service | --uninstall]" >&2
    exit 2
    ;;
esac

if ! command -v cargo >/dev/null 2>&1; then
    [ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
fi
command -v cargo >/dev/null 2>&1 || { echo "cargo not found: install Rust from https://rustup.rs" >&2; exit 1; }

say "Building and installing friday and fridayd (release build; the first one takes a few minutes)"
cargo install --quiet --locked --path "$repo/crates/friday-cli" --root "$HOME/.cargo"
cargo install --quiet --locked --path "$repo/crates/fridayd" --root "$HOME/.cargo"

if [ ! -f "$("$bin_dir/friday" config path)" ]; then
    say "Writing a starter config"
    "$bin_dir/friday" config init
fi

if [ "$mode" = "--no-service" ]; then
    say "Installed. Start the daemon yourself with: fridayd"
    exit 0
fi

say "Restarting the fridayd service"
case "$os" in
Darwin) mac_start; log_hint="tail -f \"$mac_log\"" ;;
Linux) linux_start; log_hint="journalctl --user -u fridayd -f" ;;
*) echo "No service support for $os yet; run fridayd yourself." >&2; exit 0 ;;
esac

# Give the daemon a moment to open its socket, then report.
for _ in $(seq 30); do
    "$bin_dir/friday" status 2>/dev/null | grep -q "is running" && break
    sleep 0.2
done
"$bin_dir/friday" status
echo "Logs: $log_hint"
