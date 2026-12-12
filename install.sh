#!/usr/bin/env bash
# Copyright 2026 Nefas Dei
# SPDX-License-Identifier: Apache-2.0
set -euo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"

if ! command -v cargo >/dev/null 2>&1; then
  echo "Rust/Cargo is required to build from source."
  echo "  Arch: sudo pacman -S rust | Debian/Ubuntu: sudo apt install cargo rustc"
  echo "  Fedora: sudo dnf install cargo rustc | Nix/NixOS: nix develop (see GUIDE.md)"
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
