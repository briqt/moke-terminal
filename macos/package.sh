#!/usr/bin/env bash
# Copyright (C) 2026 郑州墨客智能科技有限公司
# SPDX-License-Identifier: GPL-3.0-or-later
set -euo pipefail
cd "$(dirname "$0")/.."
source macos/check-package.sh
mac_package_paths "$@"
mac_check_app "$app" com.mokelabs.terminal
mkdir -p "$3"
[[ ! -e $image && ! -L $image ]] || mac_fail "Disk image already exists"
python3 -I - "$app" "$image" <<'PY'
import subprocess
import sys
import tempfile
from pathlib import Path

app, image = map(Path, sys.argv[1:])
with tempfile.TemporaryDirectory(prefix="moke-image-") as stage:
    root = Path(stage)
    subprocess.run(["ditto", app, root / app.name], check=True)
    (root / "Applications").symlink_to("/Applications")
    subprocess.run(["hdiutil", "create", "-srcfolder", root, "-volname", "Moke Terminal",
                    "-fs", "HFS+", "-format", "UDZO", image], check=True)
PY
