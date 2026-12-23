#!/bin/bash
# Checks the packages in out/wayland without a desktop: they start, connect themselves to Claude Code under their own name,
# and leave an installed normal UseComputer as it is. It uses a home folder of its own and a stand-in for Claude Code.
set -euo pipefail
cd "$(dirname "$0")/.."
image=$(realpath out/wayland/*.AppImage); archive=$(realpath out/wayland/*.tar.gz)
export HOME=$(mktemp -d); trap 'rm -rf "$HOME"' EXIT
# Works without FUSE too.
export APPIMAGE_EXTRACT_AND_RUN=1
unset XDG_DATA_HOME USECOMPUTER_HOME
state=$HOME/.local/share/usecomputer; calls=$HOME/calls
mkdir -p "$state" "$HOME/.local/bin"
printf '#!/bin/sh\necho "$*" >> "%s"\n' "$calls" > "$HOME/claude"; chmod +x "$HOME/claude"
echo "{\"claudePath\": \"$HOME/claude\"}" > "$state/policy.json"
echo normal > "$HOME/.local/bin/usecomputer"; echo /usr/bin/usecomputer > "$state/connected.txt"

"$image" --version | grep '^usecomputer-wayland '
"$image" setup
grep -qx "mcp add --scope user usecomputer-wayland -- $image mcp" "$calls"
echo "PASS  the AppImage connects under its own name and with its own path"
mkdir "$HOME/unpacked"; tar -C "$HOME/unpacked" -xzf "$archive"
"$HOME"/unpacked/*/install.sh
grep -qx "mcp add --scope user usecomputer-wayland -- $HOME/.local/bin/usecomputer-wayland mcp" "$calls"
test -f "$HOME/.local/share/applications/usecomputer-wayland.desktop"
echo "PASS  the archive installs"
! grep -E 'user usecomputer( |$)' "$calls"
[ "$(cat "$HOME/.local/bin/usecomputer")" = normal ] && [ "$(cat "$state/connected.txt")" = /usr/bin/usecomputer ]
test ! -e "$HOME/.local/share/applications/usecomputer.desktop"
echo "PASS  the normal UseComputer is untouched"
