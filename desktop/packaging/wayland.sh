#!/bin/bash
# Packs the experimental Wayland build as an AppImage and a .tar.gz into out/wayland: packaging/wayland.sh
# First: cargo build --release --features wayland --target-dir target/wayland
# Names, menu entry and Claude Code entry differ from the normal packages, so neither replaces the other.
set -euo pipefail
cd "$(dirname "$0")/.."
name=usecomputer-wayland
version=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
# The first part of an AppImage. It mounts the rest and starts it. A fixed version, checked before use.
runtime=https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64
sum=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
[ "$(uname -m)" = x86_64 ] || { echo "The Wayland build is packed for Intel and AMD only"; exit 1; }
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
package=$name-experimental-$version-linux-x64
mkdir -p out/wayland

install -Dm755 target/wayland/release/usecomputer "$work/$package/$name"
install -m755 install.sh "$work/$package/install.sh"
install -m644 ../LICENSE README.md "$work/$package/"
tar -C "$work" --owner=0 --group=0 -czf "out/wayland/$package.tar.gz" "$package"

root=$work/root
install -Dm755 target/wayland/release/usecomputer "$root/usr/bin/$name"
install -Dm644 ../LICENSE "$root/usr/share/doc/$name/copyright"
install -Dm644 ../assets/icon.png "$root/$name.png"
ln -s "$name.png" "$root/.DirIcon"
ln -s "usr/bin/$name" "$root/AppRun"
sed -e 's/^Name=.*/Name=UseComputer (Wayland, experimental)/' -e "s|^Exec=.*|Exec=$name|" -e "s/^Icon=.*/Icon=$name/" packaging/usecomputer.desktop > "$root/$name.desktop"
chmod 755 "$root"
curl -fsSL --retry 3 -o "$work/runtime" "$runtime"
echo "$sum  $work/runtime" | sha256sum --check --quiet
mksquashfs "$root" "$work/files" -all-root -no-xattrs -noappend -no-progress -quiet -comp zstd
cat "$work/runtime" "$work/files" > "out/wayland/$package.AppImage"
chmod 755 "out/wayland/$package.AppImage"
ls -l out/wayland
