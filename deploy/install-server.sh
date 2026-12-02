#!/usr/bin/env bash
# Build and install a STRAFE dedicated server as a systemd service (Linux).
#   ./deploy/install-server.sh
# Then edit /opt/strafe/server.cfg and `sudo systemctl restart strafe-server`.
set -euo pipefail
cd "$(dirname "$0")/.."

echo "==> Building server (no audio/GPU libraries needed)"
cargo build --release --no-default-features

echo "==> Installing to /opt/strafe"
sudo useradd --system --no-create-home --shell /usr/sbin/nologin strafe 2>/dev/null || true
sudo mkdir -p /opt/strafe/maps
sudo install -m 755 target/release/strafe /opt/strafe/strafe
sudo cp -n deploy/server.cfg /opt/strafe/server.cfg || true
sudo cp maps/*.map /opt/strafe/maps/
sudo mkdir -p /opt/strafe/plugins /opt/strafe/mods /opt/strafe/data/demos
sudo cp -rn plugins/. /opt/strafe/plugins/ || true
sudo chown -R strafe:strafe /opt/strafe/data
sudo install -m 644 deploy/strafe-server.service /etc/systemd/system/strafe-server.service

echo "==> Starting service"
sudo systemctl daemon-reload
sudo systemctl enable --now strafe-server
sudo systemctl --no-pager status strafe-server | head -5

if command -v ufw >/dev/null && sudo ufw status | grep -q active; then
    echo "==> Opening UDP 27015 in ufw"
    sudo ufw allow 27015/udp
fi
echo "Done. Players join with: strafe --connect <this-server-ip>"
