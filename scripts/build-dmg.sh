#!/bin/zsh
# Builds dist/usecomputer-<version>-mac.dmg for Apple silicon and Intel. It does not touch the installed app.
# With a Developer ID certificate and NOTARY_PROFILE (made with `xcrun notarytool store-credentials`) Apple also approves
# the image, and it opens on other Macs without a warning.
set -euo pipefail
cd "${0:A:h}/.."
version=$(sed -n 's/^let appVersion = "\(.*\)"/\1/p' Sources/UseComputer/Support.swift)
ARCHS="arm64 x86_64" SKIP_INSTALL=1 ./scripts/build-app.sh
image=dist/usecomputer-$version-mac.dmg
folder=$(mktemp -d); trap 'rm -rf "$folder"' EXIT
cp -R dist/UseComputer.app "$folder/"
ln -s /Applications "$folder/Applications"
rm -f "$image"
hdiutil create -quiet -volname "UseComputer $version" -srcfolder "$folder" -format UDZO "$image"
if [[ -n "${NOTARY_PROFILE:-}" ]]; then
  xcrun notarytool submit "$image" --keychain-profile "$NOTARY_PROFILE" --wait
  xcrun stapler staple "$image"
else
  echo "Not notarized: other Macs show a warning the first time."
fi
echo "Built: $image"
