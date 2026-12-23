#!/bin/bash
# Opens a Hyprland window inside the running Wayland session and runs a command in it: hyprland.sh <usecomputer binary> <command...>
# It has its own D-Bus, input and permissions, so the tests do not touch the desktop around it.
# hyprland/ has stand-ins for xdotool and import, so box.py runs unchanged. LAYOUT and SCALE set the keyboard and the screen.
set -eu
binary=$(realpath "$1"); shift
export PATH=$(realpath "$(dirname "$0")/hyprland"):$PATH INPUT=${INPUT:-$(dirname "$binary")/examples/input} OTHER=${OTHER:-kitty}
[ -x "$INPUT" ] || { echo "Build the mouse and keyboard of the tests first: cargo build --features wayland --target-dir target/wayland --example input"; exit 1; }
# An AppImage runs from a folder with a new name each time.
case $binary in *.AppImage) binary='/tmp/\\.mount_[^/]+/usr/bin/usecomputer-wayland';; esac
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
cat > "$work/hyprland.lua" <<LUA
hl.monitor({ output = "", mode = "preferred", position = "0x0", scale = "1" })
hl.config({
  ecosystem = { enforce_permissions = true, no_update_news = true, no_donation_nag = true },
  misc = { disable_hyprland_logo = true, disable_splash_rendering = true },
  input = { kb_layout = "${LAYOUT:-us}" },
  animations = { enabled = false },
})
hl.permission({ binary = "$binary", type = "screencopy", mode = "allow" })
hl.permission({ binary = "$(command -v grim || echo none)", type = "screencopy", mode = "allow" })
LUA
cat > "$work/run.sh" <<'RUN'
# The first three keep it from replacing WAYLAND_DISPLAY and others in the systemd session of the user.
env -u HYPRLAND_INSTANCE_SIGNATURE -u DISPLAY HYPRLAND_NO_SD_VARS=1 HYPRLAND_NO_SD_NOTIFY=1 HYPRLAND_NO_SD_TARGET=1 Hyprland -c "$1/hyprland.lua" >"$1/log" 2>&1 &
compositor=$!
trap 'kill $compositor 2>/dev/null; wait $compositor 2>/dev/null' EXIT
shift
for _ in $(seq 50); do
    sleep 0.2
    found=$(hyprctl instances -j | python3 -c 'import json, sys; print(*[i["instance"] + " " + i["wl_socket"] for i in json.load(sys.stdin) if i["pid"] == int(sys.argv[1])])' $compositor 2>/dev/null || true)
    [ -n "$found" ] && break
done
[ -n "$found" ] || { echo "Hyprland did not start"; exit 1; }
export HYPRLAND_INSTANCE_SIGNATURE=${found% *} WAYLAND_DISPLAY=${found#* } XDG_SESSION_TYPE=wayland XDG_CURRENT_DESKTOP=Hyprland NO_AT_BRIDGE=0
# The outer window gets whatever size the desktop gives it. A screen without a window always has the same.
hyprctl output create headless HEADLESS-1 >/dev/null
hyprctl eval 'hl.monitor({ output = "WAYLAND-1", disabled = true })' >/dev/null
hyprctl eval 'hl.monitor({ output = "HEADLESS-1", mode = "1440x900@60", position = "0x0", scale = "'"${SCALE:-1}"'" })' >/dev/null
sleep 1
# Its warnings about this unusual start would lie over the box.
hyprctl dismissnotify >/dev/null
export DISPLAY=$(hyprctl repl 'return os.getenv("DISPLAY")' | tr -d '"')
"$@"
RUN
# The programs under test save their settings below HOME.
mkdir "$work/home"; mkdir -m 700 "$work/run"
# A runtime folder of its own keeps the accessibility bus and the sockets apart. Only the outer display is passed in.
# dbus-broker would start the accessibility registry through the systemd of the user, outside of this desktop.
export ATSPI_DBUS_IMPLEMENTATION=dbus-daemon
export WAYLAND_DISPLAY=$(realpath "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY") XDG_RUNTIME_DIR=$work/run
HOME="$work/home" XDG_CONFIG_HOME="$work/home/.config" XDG_DATA_HOME="$work/home/.local/share" dbus-run-session -- bash "$work/run.sh" "$work" "$@"
