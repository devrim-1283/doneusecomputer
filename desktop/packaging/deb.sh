#!/bin/bash
# Builds the Debian and Ubuntu package from target/release/usecomputer: packaging/deb.sh <output.deb>
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
root=$(mktemp -d); trap 'rm -rf "$root"' EXIT
chmod 755 "$root"
install -Dm755 target/release/usecomputer "$root/usr/bin/usecomputer"
install -Dm644 packaging/usecomputer.desktop "$root/usr/share/applications/usecomputer.desktop"
install -Dm644 ../assets/icon.png "$root/usr/share/icons/hicolor/256x256/apps/usecomputer.png"
install -Dm644 ../LICENSE "$root/usr/share/doc/usecomputer/copyright"
mkdir "$root/DEBIAN"
cat > "$root/DEBIAN/control" <<CONTROL
Package: usecomputer
Version: $version
Architecture: $(dpkg --print-architecture)
Maintainer: Devrim Tunçer <devrim@donedynamics.com>
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: libc6 (>= 2.35), libgcc-s1, libegl1, libgl1, libxkbcommon-x11-0, libxcursor1, libxi6, libx11-xcb1, at-spi2-core, xdg-utils, bash, curl, ca-certificates
Section: utils
Priority: optional
Homepage: https://github.com/devrim-1283/doneusecomputer
Description: Lets Claude use this computer
 Screen, mouse, keyboard and a chat box for Claude, as an MCP server.
 Needs an X11 session. Installs Claude Code at the first start if it is missing.
CONTROL
dpkg-deb --root-owner-group --build "$root" "$1"
