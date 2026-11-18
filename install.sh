#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"

if ! command -v cargo >/dev/null 2>&1; then
  echo "Rust/Cargo is required. Install it with: sudo pacman -S rust"
  exit 1
fi

cd "$ROOT"
cargo build --release
sudo install -Dm755 target/release/quanta-bond /usr/bin/quanta-bond
sudo install -Dm644 systemd/quanta-bond.service /etc/systemd/system/quanta-bond.service
sudo systemctl daemon-reload
sudo systemctl enable --now quanta-bond.service

echo
echo "Quanta Bond installed. Try: quanta-bond status"
echo "Service logs: journalctl -u quanta-bond -f"
