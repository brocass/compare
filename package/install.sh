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

clear_icons() {
    rm -f "$ICON_ROOT"/*/apps/compareapp.png "$ICON_ROOT"/*/apps/compare.png
}

if [ "$1" = "--uninstall" ]; then
    # Also remove the pre-1.0.1 "compare" name (it clashed with ImageMagick).
    rm -f "$BIN_DIR/compareapp" "$BIN_DIR/compare" "$APP_DIR/compareapp.desktop" "$APP_DIR/compare.desktop"
    clear_icons
    echo "Compare was removed. Your settings in ~/.local/share/compare-app were kept."
    exit 0
fi

mkdir -p "$BIN_DIR" "$APP_DIR"
install -m 755 "$HERE/compareapp" "$BIN_DIR/compareapp"
clear_icons
for s in $SIZES; do
    mkdir -p "$ICON_ROOT/${s}x${s}/apps"
    install -m 644 "$HERE/icons/compareapp-$s.png" "$ICON_ROOT/${s}x${s}/apps/compareapp.png"
done
sed "s|^Exec=.*|Exec=$BIN_DIR/compareapp %f|" "$HERE/compareapp.desktop" > "$APP_DIR/compareapp.desktop"
chmod 644 "$APP_DIR/compareapp.desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$APP_DIR" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "$ICON_ROOT" >/dev/null 2>&1 || true
fi

echo "Compare is installed in $BIN_DIR/compareapp."
case ":$PATH:" in
    *":$BIN_DIR:"*) ;;
    *) echo "Note: $BIN_DIR is not on your PATH yet, so start it from the app menu or with its full path." ;;
esac
