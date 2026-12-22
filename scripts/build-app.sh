#!/bin/zsh
# Builds and signs dist/UseComputer.app and installs it. A stable signature keeps the macOS permissions across updates.
# SKIP_INSTALL=1 only builds. ARCHS="arm64 x86_64" builds for both kinds of Mac.
set -euo pipefail
cd "${0:A:h}/.."
version=$(sed -n 's/^let appVersion = "\(.*\)"/\1/p' Sources/UseComputer/Support.swift)
target=${INSTALL_DIR:-$HOME/Applications}/UseComputer.app
# A Developer ID signature opens on every Mac, so it comes first.
identities=$(security find-identity -v -p codesigning)
identity=${CODESIGN_IDENTITY:-$(awk '/Developer ID Application/ {best = $2} /Apple Development/ && !other {other = $2} END {print best ? best : other}' <<< "$identities")}
[[ -n "$identity" ]] || { echo "No signing identity found. Set CODESIGN_IDENTITY." >&2; exit 1 }

flags=(-c release)
for arch in ${=ARCHS:-}; do flags+=(--arch $arch); done
swift build $flags
app=dist/UseComputer.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$(swift build $flags --show-bin-path)/UseComputer" "$app/Contents/MacOS/UseComputer"
cp assets/icon.icns "$app/Contents/Resources/icon.icns"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.donedynamics.usecomputer</string>
<key>CFBundleName</key><string>UseComputer</string>
<key>CFBundleExecutable</key><string>UseComputer</string>
<key>CFBundleIconFile</key><string>icon</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>CFBundleDevelopmentRegion</key><string>tr</string>
<key>LSMinimumSystemVersion</key><string>14.0</string>
<key>NSDocumentsFolderUsageDescription</key><string>Not defterin Belgeler klasöründeyse Claude notları okuyup kendi klasörüne yazar.</string>
<key>LSUIElement</key><true/>
</dict></plist>
PLIST
codesign --force --options runtime --timestamp --sign "$identity" "$app"
codesign --verify --strict "$app"
[[ -z "${SKIP_INSTALL:-}" ]] || { echo "Built: $app"; exit 0 }

pkill -f "$target/Contents/MacOS/UseComputer" || true
while pgrep -qf "$target/Contents/MacOS/UseComputer"; do sleep 0.1; done
mkdir -p "${target:h}"
rm -rf "$target"
cp -R "$app" "$target"
echo "Installed: $target"
