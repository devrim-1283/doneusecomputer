#!/bin/zsh
# Builds, signs and installs UseComputer.app. A stable signature keeps the macOS permissions across updates.
set -euo pipefail
cd "${0:A:h}/.."
version=$(sed -n 's/^let appVersion = "\(.*\)"/\1/p' Sources/UseComputer/Support.swift)
target=${INSTALL_DIR:-$HOME/Applications}/UseComputer.app
identity=${CODESIGN_IDENTITY:-$(security find-identity -v -p codesigning | awk '/Apple Development|Developer ID Application/ {print $2; exit}')}
[[ -n "$identity" ]] || { echo "No signing identity found. Set CODESIGN_IDENTITY." >&2; exit 1 }

swift build -c release
app=dist/UseComputer.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp .build/release/UseComputer "$app/Contents/MacOS/UseComputer"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.donedynamics.usecomputer</string>
<key>CFBundleName</key><string>UseComputer</string>
<key>CFBundleExecutable</key><string>UseComputer</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>CFBundleDevelopmentRegion</key><string>tr</string>
<key>LSMinimumSystemVersion</key><string>14.0</string>
<key>NSDocumentsFolderUsageDescription</key><string>Not defterin Belgeler klasöründeyse Claude notları okuyup kendi klasörüne yazar.</string>
<key>LSUIElement</key><true/>
</dict></plist>
PLIST
codesign --force --options runtime --sign "$identity" "$app"
codesign --verify --strict "$app"

pkill -f "$target/Contents/MacOS/UseComputer" || true
while pgrep -qf "$target/Contents/MacOS/UseComputer"; do sleep 0.1; done
mkdir -p "${target:h}"
rm -rf "$target"
cp -R "$app" "$target"
echo "Installed: $target"
