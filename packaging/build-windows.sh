#!/usr/bin/env bash
# Build the Windows downloads into dist/ (from Linux):
#   strafe-VERSION-windows-x64-setup.exe    installer (Start menu, desktop icon, uninstaller)
#   strafe-VERSION-windows-x64.zip          portable folder
#
# --no-installer builds only the .zip.
#
# Needs: cargo-xwin (cargo install cargo-xwin), the x86_64-pc-windows-msvc
# target (rustup target add x86_64-pc-windows-msvc), llvm (for the icon) and
# wine (to run the Inno Setup compiler; downloaded on first use into its own
# Wine prefix under ~/.cache/strafe-build).
set -euo pipefail
. "$(dirname "$0")/common.sh"

INSTALLER=1
[ "${1:-}" = "--no-installer" ] && INSTALLER=0

cd "$ROOT"
echo "==> Building strafe.exe"
cargo xwin build --release --target x86_64-pc-windows-msvc
EXE="$ROOT/target/x86_64-pc-windows-msvc/release/strafe.exe"

STAGE="$DIST/stage-windows"
rm -rf "$STAGE" && mkdir -p "$STAGE/deploy"
stage_common "$STAGE"
cp "$ROOT/deploy/server.cfg" "$STAGE/deploy/"
cp "$EXE" "$STAGE/strafe.exe"
# Windows-friendly line endings for the files people open in Notepad.
sed 's/$/\r/' "$ROOT/LICENSE" > "$STAGE/LICENSE.txt"
sed 's/$/\r/' "$ROOT/deploy/server.cfg" > "$STAGE/deploy/server.cfg"

NAME="strafe-$VERSION-windows-x64"
echo "==> $NAME.zip"
rm -f "$DIST/$NAME.zip"
python3 - "$STAGE" "$DIST/$NAME.zip" "$NAME" <<'PY'
import os, sys, zipfile
stage, out, top = sys.argv[1:]
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
    for d, _, files in os.walk(stage):
        for f in sorted(files):
            p = os.path.join(d, f)
            z.write(p, os.path.join(top, os.path.relpath(p, stage)))
PY

if [ "$INSTALLER" = 0 ]; then
    ls -lh "$DIST/$NAME.zip"
    exit 0
fi

echo "==> $NAME-setup.exe"
export WINEPREFIX="${STRAFE_WINEPREFIX:-$HOME/.cache/strafe-build/wine}"
export WINEDEBUG=-all
ISCC="$WINEPREFIX/drive_c/InnoSetup/ISCC.exe"
if [ ! -f "$ISCC" ]; then
    command -v wine >/dev/null || { echo "wine not found: can't build the installer (the .zip is ready)" >&2; exit 1; }
    echo "    first run: installing Inno Setup 6 into $WINEPREFIX"
    mkdir -p "$WINEPREFIX" "$HOME/.cache/strafe-build"
    IS="$HOME/.cache/strafe-build/innosetup.exe"
    [ -f "$IS" ] || curl -fL --retry 3 -o "$IS" "https://jrsoftware.org/download.php/is.exe"
    wineboot -i >/dev/null 2>&1 || true
    wine "$IS" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- '/DIR=C:\InnoSetup' >/dev/null 2>&1
    [ -f "$ISCC" ] || { echo "Inno Setup install failed" >&2; exit 1; }
fi
cd "$ROOT/packaging/windows"
wine "$ISCC" /Q "/DVersion=$VERSION" "/DStage=$(winepath -w "$STAGE")" "/DOutDir=$(winepath -w "$DIST")" strafe.iss
ls -lh "$DIST/$NAME.zip" "$DIST/$NAME-setup.exe"
