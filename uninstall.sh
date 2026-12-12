#!/usr/bin/env bash
# Copyright 2026 Nefas Dei
# SPDX-License-Identifier: Apache-2.0
set -euo pipefail
sudo systemctl disable --now quanta-bond.service 2>/dev/null || true
sudo rm -f /etc/systemd/system/quanta-bond.service /usr/bin/quanta-bond
sudo systemctl daemon-reload
echo "Quanta Bond removed. NetworkManager connection profiles and MPTCP settings were not changed."
