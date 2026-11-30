#!/bin/sh
# Installs Compare for the current user (no administrator rights needed).
#
#   ./install.sh             install into ~/.local
#   ./install.sh --uninstall remove it again
set -e

HERE="$(cd "$(dirname "$0")" && pwd)"
BIN_DIR="$HOME/.local/bin"
APP_DIR="$HOME/.local/share/applications"
ICON_BASE="$HOME/.local/share/icons"
ICON_ROOT="$ICON_BASE/hicolor"
SIZES="16 32 48 64 128 256 512"

clear_old_icons() {
    rm -f "$ICON_ROOT"/*/apps/compare.png
}

if [ "$1" = "--uninstall" ]; then
    rm -f "$BIN_DIR/compare" "$APP_DIR/compare.desktop"
    clear_old_icons
    echo "Compare was removed. Your settings in ~/.local/share/compare-app were kept."
    exit 0
fi

mkdir -p "$BIN_DIR" "$APP_DIR"
install -m 755 "$HERE/compare" "$BIN_DIR/compare"
clear_old_icons
for s in $SIZES; do
    mkdir -p "$ICON_ROOT/${s}x${s}/apps"
    install -m 644 "$HERE/icons/compare-$s.png" "$ICON_ROOT/${s}x${s}/apps/compare.png"
done
sed "s|^Exec=.*|Exec=$BIN_DIR/compare %f|" "$HERE/compare.desktop" > "$APP_DIR/compare.desktop"
chmod 644 "$APP_DIR/compare.desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$APP_DIR" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "$ICON_ROOT" >/dev/null 2>&1 || true
fi

echo "Compare is installed in $BIN_DIR/compare."
case ":$PATH:" in
    *":$BIN_DIR:"*) ;;
    *) echo "Note: $BIN_DIR is not on your PATH yet, so start it from the app menu or with its full path." ;;
esac
