#!/bin/sh
# Installs UseComputer for this user only, no root needed: the program, a menu entry, and the MCP entry in Claude Code.
set -e
cd "$(dirname "$0")"
bin="$HOME/.local/bin"; apps="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
mkdir -p "$bin" "$apps"
pkill -x usecomputer 2>/dev/null || true
install -m 755 usecomputer "$bin/usecomputer"
cat > "$apps/usecomputer.desktop" <<ENTRY
[Desktop Entry]
Type=Application
Name=UseComputer
Comment=Lets Claude use this computer
Exec="$bin/usecomputer"
StartupWMClass=usecomputer
Categories=Utility;
ENTRY
echo "Installed: $bin/usecomputer"
# Installs Claude Code if it is missing and connects UseComputer to it.
"$bin/usecomputer" setup || echo "Open UseComputer to try again."
[ "$XDG_SESSION_TYPE" = wayland ] && echo "This is a Wayland session. Log out and choose an X11 (Xorg) session to use UseComputer."
exit 0
