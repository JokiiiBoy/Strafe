#!/usr/bin/env bash
# Build the Linux downloads into dist/:
#   strafe-VERSION-linux-x86_64-setup.sh   self-extracting installer (per-user, no root)
#   strafe-VERSION-linux-x86_64.tar.gz     portable folder
#
# The game is compiled in a Debian 11 container (glibc 2.31) so the binary
# runs on practically any current distro. --native builds with the host
# toolchain instead (only runs on distros at least as new as yours).
set -euo pipefail
. "$(dirname "$0")/common.sh"

NATIVE=0
[ "${1:-}" = "--native" ] && NATIVE=1

cd "$ROOT"
if [ "$NATIVE" = 1 ]; then
    cargo build --release
    BIN="$ROOT/target/release/strafe"
else
    command -v docker >/dev/null || { echo "docker not found; install it or use --native" >&2; exit 1; }
    echo "==> Building in a Debian 11 container (glibc 2.31)"
    docker volume create strafe-cargo-registry >/dev/null
    docker run --rm \
        -v "$ROOT":/src -w /src \
        -v strafe-cargo-registry:/usr/local/cargo/registry \
        -e CARGO_TARGET_DIR=/src/target/linux-portable \
        -e HOST_UID="$(id -u)" -e HOST_GID="$(id -g)" \
        rust:1-bullseye sh -c '
            set -e
            # Debian 11 is past its support window; its packages live on the archive mirror.
            echo "deb http://archive.debian.org/debian bullseye main" > /etc/apt/sources.list
            rm -f /etc/apt/sources.list.d/*
            apt-get update -qq && apt-get install -y -qq --no-install-recommends libasound2-dev pkg-config >/dev/null
            cargo build --release --locked
            chown -R "$HOST_UID:$HOST_GID" /src/target/linux-portable
        '
    BIN="$ROOT/target/linux-portable/release/strafe"
fi

STAGE="$DIST/stage-linux"
rm -rf "$STAGE" && mkdir -p "$STAGE/deploy"
stage_common "$STAGE"
cp "$ROOT/OFFICIAL.md" "$ROOT/LICENSE" "$STAGE/"
cp "$ROOT/deploy/server.cfg" "$ROOT/deploy/strafe-server.service" "$ROOT/deploy/strafe-master.service" "$STAGE/deploy/"
cp "$ROOT/packaging/icon-256.png" "$STAGE/strafe.png"
install -m 755 "$BIN" "$STAGE/strafe"
strip "$STAGE/strafe" 2>/dev/null || true

NAME="strafe-$VERSION-linux-x86_64"
echo "==> $NAME.tar.gz"
rm -rf "$DIST/$NAME" && cp -R "$STAGE" "$DIST/$NAME"
tar -C "$DIST" -czf "$DIST/$NAME.tar.gz" "$NAME"
rm -rf "$DIST/$NAME"

echo "==> $NAME-setup.sh"
sed "s/@VERSION@/$VERSION/" "$ROOT/packaging/linux/installer-header.sh" > "$DIST/$NAME-setup.sh"
tar -C "$STAGE" -czf - . >> "$DIST/$NAME-setup.sh"
chmod 755 "$DIST/$NAME-setup.sh"

echo "glibc needed: $(objdump -T "$STAGE/strafe" | grep -o 'GLIBC_[0-9.]*' | sort -V | tail -1)"
ls -lh "$DIST/$NAME.tar.gz" "$DIST/$NAME-setup.sh"
