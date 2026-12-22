#!/bin/bash
# Starts a virtual desktop (screen, window manager, compositor, accessibility) and runs the given command in it.
export DISPLAY=:9 XDG_RUNTIME_DIR=/tmp/run NO_AT_BRIDGE=0 GTK_MODULES=gail:atk-bridge LIBGL_ALWAYS_SOFTWARE=1
mkdir -p $XDG_RUNTIME_DIR && chmod 700 $XDG_RUNTIME_DIR
Xvfb :9 -screen 0 1440x900x24 +extension GLX +extension Composite >/dev/null 2>&1 &
until xdpyinfo >/dev/null 2>&1; do sleep 0.1; done
setxkbmap ${LAYOUT:-us} 2>/dev/null
xsetroot -solid '#3b5b7a'
exec dbus-run-session -- bash -c 'openbox & [ -n "$NO_COMPOSITOR" ] || picom --backend xrender >/dev/null 2>&1 & sleep 1; "$@"' _ "$@"
