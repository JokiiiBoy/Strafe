#!/bin/sh
# STRAFE installer for Linux (x86_64). Self-extracting: the game is appended
# to this script as a tar.gz archive.
#
#   sh strafe-VERSION-linux-x86_64-setup.sh              install for your user (no root needed)
#   sh strafe-VERSION-linux-x86_64-setup.sh --prefix DIR install somewhere else
#   sh strafe-VERSION-linux-x86_64-setup.sh --extract DIR only unpack (portable copy)
#
# Uninstall later with: ~/.local/share/strafe/uninstall.sh
set -eu

VERSION="@VERSION@"
PREFIX="${XDG_DATA_HOME:-$HOME/.local/share}/strafe"
BIN_DIR="$HOME/.local/bin"
APPS_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
ICON_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/256x256/apps"
EXTRACT_ONLY=""

while [ $# -gt 0 ]; do
    case "$1" in
        --prefix) PREFIX="$2"; shift 2 ;;
        --extract) EXTRACT_ONLY="$2"; shift 2 ;;
        -h|--help) sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "unknown option: $1 (try --help)" >&2; exit 1 ;;
    esac
done

# The archive starts on the line after __ARCHIVE__.
ARCHIVE_LINE=$(awk '/^__ARCHIVE__$/ { print NR + 1; exit }' "$0")
unpack() { tail -n +"$ARCHIVE_LINE" "$0" | tar -xz -C "$1"; }

if [ -n "$EXTRACT_ONLY" ]; then
    mkdir -p "$EXTRACT_ONLY"
    unpack "$EXTRACT_ONLY"
    echo "STRAFE $VERSION unpacked to $EXTRACT_ONLY. Run $EXTRACT_ONLY/strafe"
    exit 0
fi

[ "$(uname -m)" = "x86_64" ] || { echo "STRAFE needs a 64-bit x86 (x86_64) Linux; this is $(uname -m)." >&2; exit 1; }

echo "Installing STRAFE $VERSION to $PREFIX"
if [ -d "$PREFIX" ]; then
    # Upgrade: replace the game, keep anything the player added or changed.
    rm -f "$PREFIX/strafe"
fi
mkdir -p "$PREFIX" "$BIN_DIR" "$APPS_DIR" "$ICON_DIR"
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
unpack "$TMP"
# New files go in; files the player edited (server.cfg, plugins) are kept.
cp -R -n "$TMP/." "$PREFIX/" 2>/dev/null || cp -R "$TMP/." "$PREFIX/"
cp -f "$TMP/strafe" "$PREFIX/strafe"
cp -f "$TMP/README.md" "$TMP/LICENSE" "$PREFIX/" 2>/dev/null || true
chmod 755 "$PREFIX/strafe"

ln -sf "$PREFIX/strafe" "$BIN_DIR/strafe"
cp -f "$PREFIX/strafe.png" "$ICON_DIR/strafe.png"

cat > "$APPS_DIR/strafe.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=STRAFE
GenericName=Multiplayer FPS
Comment=Fast movement shooter: bhop, surf, trickshots
Exec="$PREFIX/strafe" --launcher
Path=$PREFIX
Icon=strafe
Terminal=false
Categories=Game;ActionGame;
Keywords=fps;shooter;bhop;surf;arena;
StartupWMClass=strafe
DESKTOP

cat > "$APPS_DIR/strafe-server.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=STRAFE Dedicated Server
Comment=Run a STRAFE server with an admin console
Exec="$PREFIX/strafe" --server --config "$PREFIX/deploy/server.cfg"
Path=$PREFIX
Icon=strafe
Terminal=true
Categories=Game;
DESKTOP

cat > "$PREFIX/uninstall.sh" <<UNINSTALL
#!/bin/sh
# Removes STRAFE. Your settings (~/.config/strafe) are kept; delete them by hand if you like.
set -e
rm -f "$BIN_DIR/strafe" "$APPS_DIR/strafe.desktop" "$APPS_DIR/strafe-server.desktop" "$ICON_DIR/strafe.png"
rm -rf "$PREFIX"
command -v update-desktop-database >/dev/null && update-desktop-database "$APPS_DIR" 2>/dev/null || true
echo "STRAFE uninstalled."
UNINSTALL
chmod 755 "$PREFIX/uninstall.sh"

command -v update-desktop-database >/dev/null && update-desktop-database "$APPS_DIR" 2>/dev/null || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q "${ICON_DIR%/256x256/apps}" 2>/dev/null || true

echo
echo "Done! Start STRAFE from your applications menu, or run: strafe"
case ":$PATH:" in
    *":$BIN_DIR:"*) ;;
    *) echo "(Add $BIN_DIR to your PATH to use the 'strafe' command.)" ;;
esac
if ! ldconfig -p 2>/dev/null | grep -q libasound.so.2; then
    echo
    echo "Note: STRAFE needs ALSA for sound (libasound2 / alsa-lib). Install it with"
    echo "  Debian/Ubuntu: sudo apt install libasound2    Fedora: sudo dnf install alsa-lib    Arch: sudo pacman -S alsa-lib"
fi
echo "Uninstall: $PREFIX/uninstall.sh"
exit 0
__ARCHIVE__
