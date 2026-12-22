#!/bin/bash
# Installs the .deb on this machine, starts the app as a new user would, and removes it. The machine must not have Claude Code yet.
set -euo pipefail
cd "$(dirname "$0")/.."
sudo apt-get install -y -qq ./out/usecomputer-*.deb >/dev/null
/usr/bin/usecomputer --version
test -f /usr/share/applications/usecomputer.desktop
! command -v claude
tests/desktop.sh bash -c '/usr/bin/usecomputer & for n in $(seq 120); do [ -f ~/.local/share/usecomputer/connected.txt ] && break; sleep 1; done; sleep 6; import -window root shots/first-start.png; kill %1'
~/.local/bin/claude --version
python3 -c "import json, os; entry = json.load(open(os.path.expanduser('~/.claude.json')))['mcpServers']['usecomputer']; print(entry); assert entry['command'] == '/usr/bin/usecomputer'"
sudo apt-get remove -y -qq usecomputer >/dev/null
test ! -e /usr/bin/usecomputer
echo "PASS  the package installs, gets Claude Code, connects to it and leaves"
