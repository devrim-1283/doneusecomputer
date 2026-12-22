#!/bin/bash
# Builds the Windows installer from target/release/usecomputer.exe: packaging/msi.sh <output.msi>. Needs WiX 3 and Git Bash.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
wix=$(ls -d "/c/Program Files (x86)/WiX Toolset v3"*/bin | tail -1)
{ printf '{\\rtf1\\ansi\\deff0{\\fonttbl{\\f0 Segoe UI;}}\\f0\\fs18 '; sed 's/$/\\line/' ../LICENSE; printf '}'; } > target/license.rtf
"$wix/candle.exe" -nologo -arch x64 -dVersion="$version" -ext WixUIExtension -ext WixUtilExtension -out target/usecomputer.wixobj packaging/usecomputer.wxs
"$wix/light.exe" -nologo -cultures:tr-TR,en-US -ext WixUIExtension -ext WixUtilExtension -spdb -out "$1" target/usecomputer.wixobj
