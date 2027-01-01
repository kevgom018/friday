#!/usr/bin/env bash
# Builds Friday from this checkout, installs `friday`, `fridayd` and the desktop app, and
# (re)starts fridayd as a background service that runs whenever you're logged in. Safe to
# run again after every `git pull` or code change: that's how you update.
#
#   scripts/install.sh               build, install, restart the service
#   scripts/install.sh --no-service  don't touch the service; run fridayd yourself
#   scripts/install.sh --no-app      leave out the desktop app (it needs Node.js to build)
#   scripts/install.sh --uninstall   stop the service and remove the programs
#                                    (keeps your config, data and keychain entries)
#
# On macOS it signs the programs if there's a certificate for it (scripts/signing.sh).
set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
bin_dir="$HOME/.cargo/bin"
fridayd="$bin_dir/fridayd"
# New programs are finished here first. fridayd may start again at any moment, and must
# not do so from one that isn't signed yet.
stage="$repo/target/install"
label="dev.friday.fridayd"
mac_app="$HOME/Applications/Friday.app"
linux_app="$bin_dir/friday-desktop"
linux_entry="$HOME/.local/share/applications/dev.friday.desktop"
linux_icon="$HOME/.local/share/icons/hicolor/128x128/apps/dev.friday.desktop.png"

# shellcheck source=scripts/signing.sh
. "$repo/scripts/signing.sh"
sign_hash="" signing_note=""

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

# --- desktop app -----------------------------------------------------------------------

# Why the app can't be built here, or nothing if it can.
app_blocker() {
    if ! command -v npm >/dev/null 2>&1; then
        echo "it needs Node.js 22 or later (https://nodejs.org)"
    elif [ "$os" = Linux ] && ! pkg-config --exists webkit2gtk-4.1 2>/dev/null; then
        echo "it needs WebKitGTK's development files (docs/operations.md)"
    fi
}

# macOS shows a running app instead of opening a newer copy of it, so an open Friday is
# restarted. Its turns run in fridayd and aren't affected.
mac_restart_app() {
    local running="Friday.app/Contents/MacOS/friday-desktop"
    pgrep -U "$(id -u)" -f "$running" >/dev/null || return 0
    say "Reopening the app"
    pkill -U "$(id -u)" -f "$running" || true
    for _ in $(seq 50); do
        pgrep -U "$(id -u)" -f "$running" >/dev/null || break
        sleep 0.1
    done
    open "$mac_app"
}

# put_in_place PROGRAM: in one step, so that there's always a whole one to run.
put_in_place() {
    mkdir -p "$bin_dir"
    cp "$stage/bin/$1" "$bin_dir/.$1.new"
    mv -f "$bin_dir/.$1.new" "$bin_dir/$1"
}

# The page that a paired phone opens. fridayd has it inside, so it's built first.
build_phone_app() {
    say "Building the app for phones"
    # Its packages stay inside apps/desktop/node_modules; nothing is installed globally.
    (cd "$repo/apps/desktop" && npm ci --no-fund --no-audit --silent && npm run --silent build:phone)
}

install_app() {
    say "Building the desktop app"
    case "$os" in
    Darwin)
        (cd "$repo/apps/desktop" && npx tauri build --bundles app)
        sign_program dev.friday.desktop "$repo/target/release/bundle/macos/Friday.app"
        mkdir -p "$(dirname "$mac_app")"
        rm -rf "$mac_app"
        ditto "$repo/target/release/bundle/macos/Friday.app" "$mac_app"
        # Every copy counts as the same app to macOS, which may then open an old one.
        rm -rf "$repo"/target/{debug,release}/bundle/macos/Friday.app
        ;;
    Linux)
        (cd "$repo/apps/desktop" && npx tauri build --no-bundle)
        install -Dm755 "$repo/target/release/friday-desktop" "$linux_app"
        install -Dm644 "$repo/apps/desktop/src-tauri/icons/128x128.png" "$linux_icon"
        mkdir -p "$(dirname "$linux_entry")"
        sed -e "s|@APP@|$linux_app|" "$repo/packaging/dev.friday.desktop" >"$linux_entry"
        ;;
    esac
}

# --- commands --------------------------------------------------------------------------

os="$(uname -s)"
mode=install
service=yes
app=yes
for option in "$@"; do
    case "$option" in
    --no-service) service=no ;;
    --no-app) app=no ;;
    --uninstall) mode=uninstall ;;
    *)
        echo "usage: $0 [--no-service] [--no-app] | --uninstall" >&2
        exit 2
        ;;
    esac
done

if [ "$mode" = uninstall ]; then
    say "Stopping the fridayd service"
    case "$os" in
    Darwin) mac_stop; rm -f "$mac_plist" ;;
    Linux) linux_stop ;;
    esac
    say "Removing friday, fridayd and the desktop app"
    rm -f "$bin_dir/friday" "$fridayd"
    case "$os" in
    Darwin) rm -rf "$mac_app" ;;
    Linux) rm -f "$linux_app" "$linux_entry" "$linux_icon" ;;
    esac
    echo "Your config, data and keychain entries are untouched."
    exit 0
fi

if ! command -v cargo >/dev/null 2>&1; then
    [ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
fi
command -v cargo >/dev/null 2>&1 || { echo "cargo not found: install Rust from https://rustup.rs" >&2; exit 1; }

# First, because it may ask something and the rest takes minutes.
[ "$os" != Darwin ] || choose_certificate "$fridayd"

# A problem with it must not keep the daemon from being updated.
phone_note=""
if ! command -v npm >/dev/null 2>&1; then
    phone_note="The app for phones was left out: it needs Node.js 22 or later (https://nodejs.org)."
else
    set +e
    (set -e; build_phone_app)
    phone_status=$?
    set -e
    [ "$phone_status" -eq 0 ] || phone_note="The app for phones could not be built (see above)."
fi
# An old page doesn't fit a new fridayd.
[ -z "$phone_note" ] || rm -rf "$repo/crates/fridayd/web/app"

say "Building and installing friday and fridayd (release build; the first one takes a few minutes)"
cargo install --quiet --locked --force --path "$repo/crates/friday-cli" --root "$stage"
cargo install --quiet --locked --force --path "$repo/crates/fridayd" --root "$stage"
if [ -n "$sign_hash" ]; then
    say "Signing them (the first time, macOS asks whether codesign may use your key: choose Always Allow)"
    sign_program dev.friday.cli "$stage/bin/friday"
    sign_program dev.friday.fridayd "$stage/bin/fridayd"
fi
put_in_place friday
put_in_place fridayd
check_signed dev.friday.cli "$bin_dir/friday"
check_signed dev.friday.fridayd "$fridayd"

if [ ! -f "$("$bin_dir/friday" config path)" ]; then
    say "Writing a starter config"
    "$bin_dir/friday" config init
fi

# A problem with the app must not keep the daemon from being updated.
app_note=""
if [ "$app" = yes ]; then
    blocker="$(app_blocker)"
    if [ -n "$blocker" ]; then
        app_note="The desktop app was left out: $blocker."
    else
        # Not `if (install_app)`: inside a condition, bash ignores `set -e`, and a failed
        # build would go on to replace the installed app.
        set +e
        (set -e; install_app)
        app_status=$?
        set -e
        if [ "$app_status" -ne 0 ]; then
            app_note="The desktop app could not be built (see above); everything else is installed."
        elif [ "$os" = Darwin ]; then
            check_signed dev.friday.desktop "$mac_app"
            mac_restart_app
            app_note="The app is in ~/Applications: open -a Friday"
        else
            app_note="The app is in your applications menu, as Friday. If it was open, quit it and open it again."
        fi
    fi
fi

if [ "$service" = no ]; then
    say "Installed. Start the daemon yourself with: fridayd"
    [ -z "$phone_note" ] || echo "$phone_note"
    [ -z "$app_note" ] || echo "$app_note"
    [ -z "$signing_note" ] || echo "$signing_note"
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
[ -z "$phone_note" ] || echo "$phone_note"
[ -z "$app_note" ] || echo "$app_note"
[ -z "$signing_note" ] || echo "$signing_note"
