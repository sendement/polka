#!/bin/sh
# Builds Polka for 64-bit ARM Linux and packs it as
# dist/polka-<version>-aarch64.tar.gz: both programs plus the desktop entry,
# D-Bus services, portal and icon, laid out under usr/ like the Arch package.
# Runs in the dev container (.devcontainer/), or anywhere with the same
# cross toolchain and arm64 libraries.
set -eu
cd "$(dirname "$0")/.."

target=aarch64-unknown-linux-gnu
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
out="target/$target/release"
stage="target/dist/polka-$version-aarch64"

cargo build --release --locked --target "$target" -p polka -p polka-tui

rm -rf "$stage"
install -Dm755 "$out/polka" "$stage/usr/bin/polka"
install -Dm755 "$out/polka-tui" "$stage/usr/bin/polka-tui"
install -Dm644 packaging/polka.desktop "$stage/usr/share/applications/polka.desktop"
install -Dm644 packaging/io.github.sendement.Polka.FileManager1.service "$stage/usr/share/dbus-1/services/io.github.sendement.Polka.FileManager1.service"
install -Dm644 packaging/org.freedesktop.impl.portal.desktop.polka.service "$stage/usr/share/dbus-1/services/org.freedesktop.impl.portal.desktop.polka.service"
install -Dm644 packaging/polka.portal "$stage/usr/share/xdg-desktop-portal/portals/polka.portal"
install -Dm644 packaging/polka.svg "$stage/usr/share/icons/hicolor/scalable/apps/polka.svg"
install -Dm644 README.md "$stage/usr/share/doc/polka/README.md"
install -Dm644 LICENSE "$stage/usr/share/licenses/polka/LICENSE"

mkdir -p dist
tar -C target/dist --owner=0 --group=0 -czf "dist/polka-$version-aarch64.tar.gz" "polka-$version-aarch64"
file "$out/polka" "$out/polka-tui"
echo "dist/polka-$version-aarch64.tar.gz"
