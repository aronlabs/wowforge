#!/usr/bin/env bash
set -euo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN_DIR="${HOME}/.local/bin"
APP_DIR="${HOME}/.local/share/applications"
ICON_DIR="${HOME}/.local/share/icons/hicolor/scalable/apps"
SYSTEMD_DIR="${HOME}/.config/systemd/user"

cd "${REPO_DIR}"
echo "==> Building wowforge release binaries..."
cargo build --release --workspace

mkdir -p "${BIN_DIR}" "${APP_DIR}" "${ICON_DIR}" "${SYSTEMD_DIR}"

install -m 755 target/release/wowforge-cli "${BIN_DIR}/wowforge-cli"
install -m 755 target/release/wowforge-tray "${BIN_DIR}/wowforge-tray"
install -m 755 target/release/wowforge-ui "${BIN_DIR}/wowforge-ui"
install -m 644 assets/wowforge.svg "${ICON_DIR}/wowforge.svg"

cat > "${APP_DIR}/WoWForge.desktop" <<EOF
[Desktop Entry]
Name=WoWForge
Comment=Lightweight native Rust World of Warcraft addon manager
Exec=${BIN_DIR}/wowforge-ui %u
Icon=wowforge
Terminal=false
Type=Application
Categories=Game;Utility;
StartupWMClass=WoWForge
MimeType=x-scheme-handler/curseforge;
EOF

if command -v xdg-mime >/dev/null 2>&1; then
  xdg-mime default WoWForge.desktop x-scheme-handler/curseforge || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "${APP_DIR}" || true
fi

cat > "${SYSTEMD_DIR}/wowforge-tray.service" <<EOF
[Unit]
Description=WoWForge System Tray & Addon Update Checker
After=graphical-session.target network-online.target
Wants=network-online.target

[Service]
Type=simple
ExecStart=${BIN_DIR}/wowforge-tray
Restart=on-failure
RestartSec=10

[Install]
WantedBy=graphical-session.target
EOF

systemctl --user daemon-reload
systemctl --user enable --now wowforge-tray.service

echo "==> Installed wowforge-cli, wowforge-tray, wowforge-ui to ${BIN_DIR}"
echo "==> Enabled wowforge-tray.service"
