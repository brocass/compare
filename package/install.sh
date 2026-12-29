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
OMARCHY_ICONS_DIR="$HOME/.config/omarchy/icons"
OMARCHY_ICON_SETS="papercraft arcade"

clear_icons() {
    rm -f "$ICON_ROOT"/*/apps/compareapp.png "$ICON_ROOT"/*/apps/compare.png
}

on_omarchy() {
    [ -d "$OMARCHY_ICONS_DIR" ] || [ -d "$HOME/.local/state/omarchy" ]
}

clear_omarchy_icons() {
    [ -d "$OMARCHY_ICONS_DIR" ] || return 0
    removed=0
    for set in $OMARCHY_ICON_SETS; do
        dst="$OMARCHY_ICONS_DIR/$set/compareapp.svg.tpl"
        src="$HERE/omarchy/$set/compareapp.svg.tpl"
        # Remove only the overlay we installed; leave a custom icon alone.
        if [ -f "$dst" ] && { [ ! -f "$src" ] || cmp -s "$src" "$dst"; }; then
            rm -f "$dst"
            rmdir "$OMARCHY_ICONS_DIR/$set" 2>/dev/null || true
            removed=1
        fi
    done
    if [ "$removed" = 1 ] && command -v omarchy-theme-set-icons >/dev/null 2>&1; then
        omarchy-theme-set-icons >/dev/null 2>&1 || true
    fi
}

install_omarchy_icons() {
    [ -d "$HERE/omarchy" ] || return 0
    # Only on Omarchy: overlay the templates into the active icon sets, where
    # Omarchy redraws them in the live theme's colours.
    on_omarchy || return 0
    installed=0
    for set in $OMARCHY_ICON_SETS; do
        src="$HERE/omarchy/$set/compareapp.svg.tpl"
        [ -f "$src" ] || continue
        mkdir -p "$OMARCHY_ICONS_DIR/$set"
        install -m 644 "$src" "$OMARCHY_ICONS_DIR/$set/compareapp.svg.tpl"
        installed=1
    done
    if [ "$installed" = 1 ] && command -v omarchy-theme-set-icons >/dev/null 2>&1; then
        omarchy-theme-set-icons >/dev/null 2>&1 || true
    fi
}

if [ "$1" = "--uninstall" ]; then
    # Also remove the pre-1.0.1 "compare" name (it clashed with ImageMagick).
    rm -f "$BIN_DIR/compareapp" "$BIN_DIR/compare" "$APP_DIR/compareapp.desktop" "$APP_DIR/compare.desktop"
    clear_icons
    clear_omarchy_icons
    echo "Compare was removed. Your settings in ~/.local/share/compare-app were kept."
    exit 0
fi

mkdir -p "$BIN_DIR" "$APP_DIR"
install -m 755 "$HERE/compareapp" "$BIN_DIR/compareapp"
clear_icons
if on_omarchy; then
    # Omarchy's themed icon is a scalable SVG. Smaller fixed-size PNGs in the
    # same user theme would outrank it and keep showing the old icon, so keep
    # just one large PNG as the fallback for Omarchy's "Original" icon set.
    mkdir -p "$ICON_ROOT/512x512/apps"
    install -m 644 "$HERE/icons/compareapp-512.png" "$ICON_ROOT/512x512/apps/compareapp.png"
else
    for s in $SIZES; do
        mkdir -p "$ICON_ROOT/${s}x${s}/apps"
        install -m 644 "$HERE/icons/compareapp-$s.png" "$ICON_ROOT/${s}x${s}/apps/compareapp.png"
    done
fi
install_omarchy_icons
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
