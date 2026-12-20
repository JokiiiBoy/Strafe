# Shared by build-linux.sh and build-windows.sh.
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIST="$ROOT/dist"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)"

# Copy the files every install ships with into $1.
stage_common() {
    dest="$1"
    mkdir -p "$dest"
    cp -R "$ROOT/plugins" "$ROOT/mods" "$ROOT/maps" "$ROOT/hud-examples" "$dest/"
    cp "$ROOT/README.md" "$ROOT/MODDING.md" "$dest/"
}
