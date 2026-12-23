#!/bin/sh
# Installs UseComputer for this user only, no root needed: the program, a menu entry, and the MCP entry in Claude Code.
# The experimental Wayland build comes with the same script. It gets names of its own and leaves the normal one alone.
set -e
cd "$(dirname "$0")"
name=usecomputer; title=UseComputer
[ -f usecomputer-wayland ] && name=usecomputer-wayland title="UseComputer (Wayland, experimental)"
bin="$HOME/.local/bin"; apps="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
mkdir -p "$bin" "$apps"
# Linux keeps only 15 letters of the name of a running program.
pkill -x "$(printf %.15s $name)" 2>/dev/null || true
install -m 755 $name "$bin/$name"
cat > "$apps/$name.desktop" <<ENTRY
[Desktop Entry]
Type=Application
Name=$title
Comment=Lets Claude use this computer
Exec="$bin/$name"
StartupWMClass=usecomputer
Categories=Utility;
ENTRY
echo "Installed: $bin/$name"
# Installs Claude Code if it is missing and connects UseComputer to it.
"$bin/$name" setup || echo "Open UseComputer to try again."
[ $name = usecomputer ] && [ "$XDG_SESSION_TYPE" = wayland ] && echo "This is a Wayland session. Log out and choose an X11 (Xorg) session to use UseComputer."
exit 0
