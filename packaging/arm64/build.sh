#!/bin/sh
# Builds Polka for 64-bit ARM Linux and packs it as
# dist/polka-<version>-aarch64.tar.gz: both programs plus the desktop entry,
# D-Bus services, portal and icon, laid out under usr/ like the Arch package.
#
#   packaging/arm64/build.sh
#
# Needs Docker or Podman, nothing else: the cross toolchain and the arm64
# libraries live in the image beside this script, built on first use, and
# the build's own files stay in a volume (not in target/). Where an aarch64
# cross setup is already at hand (the dev container, or your own), it builds
# directly.
set -eu
cd "$(dirname "$0")/../.."

if [ -z "${CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER:-}" ]; then
  engine=$(command -v podman || command -v docker || true)
  if [ -z "$engine" ]; then
    echo "Needs Docker or Podman (or an aarch64 cross toolchain set up for cargo)." >&2
    exit 1
  fi
  # Root in a rootful Docker container is the real root: dist/ is handed back
  # to you. (Rootless Podman and Docker already write as you.)
  owner=
  case "$engine" in
    *docker) "$engine" info --format '{{.SecurityOptions}}' 2> /dev/null | grep -q rootless || owner="$(id -u):$(id -g)" ;;
  esac
  "$engine" build -t polka-arm64 packaging/arm64
  exec "$engine" run --rm \
    -v "$PWD:/src:z" -v polka-arm64-target:/src/target -v polka-arm64-cargo:/usr/local/cargo/registry \
    -w /src -e OWNER="$owner" \
    polka-arm64 sh packaging/arm64/build.sh
fi

target=aarch64-unknown-linux-gnu
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1 | tr -d '\r')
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
if [ -n "${OWNER:-}" ]; then chown -R "$OWNER" dist; fi
echo "dist/polka-$version-aarch64.tar.gz"
