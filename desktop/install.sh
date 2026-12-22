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
if command -v claude >/dev/null 2>&1; then
  claude mcp remove --scope user usecomputer >/dev/null 2>&1 || true
  claude mcp add --scope user usecomputer -- "$bin/usecomputer" mcp
else
  echo "Claude Code was not found. Install it, then run: claude mcp add --scope user usecomputer -- $bin/usecomputer mcp"
fi
[ "$XDG_SESSION_TYPE" = wayland ] && echo "This is a Wayland session. Log out and choose an X11 (Xorg) session to use UseComputer."
exit 0
