#!/bin/sh
# Builds the release program and packs it for deployment:
#   dist/compareapp-<version>-linux-x86_64.tar.gz   (any Linux, via install.sh)
#   (Arch-based systems: run makepkg in this folder, see PKGBUILD)
# The archive holds the program, its icons and menu entry, and install.sh.
set -e

HERE="$(cd "$(dirname "$0")" && pwd)"
cd "$HERE"

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)"
NAME="compareapp-${VERSION}-linux-x86_64"
OUT="$HERE/dist"
STAGE="$OUT/$NAME"

cargo build --release

rm -rf "$STAGE"
mkdir -p "$STAGE/icons"
cp target/release/compare-app "$STAGE/compareapp"
for s in 16 32 48 64 128 256 512; do
    cp "assets/icons/hicolor/compareapp-$s.png" "$STAGE/icons/"
done
cp -R assets/icons/omarchy "$STAGE/omarchy"
cp package/install.sh package/compareapp.desktop package/README.txt "$STAGE/"
chmod 755 "$STAGE/install.sh" "$STAGE/compareapp"

tar -C "$OUT" -czf "$OUT/$NAME.tar.gz" "$NAME"
rm -rf "$STAGE"
(cd "$OUT" && sha256sum "$NAME.tar.gz" > "$NAME.tar.gz.sha256")

echo "Package written to $OUT/$NAME.tar.gz"
