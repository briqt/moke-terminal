#!/usr/bin/env python3
# Copyright (C) 2026 郑州墨客智能科技有限公司
# SPDX-License-Identifier: GPL-3.0-or-later
"""Exercise both console targets offline with the pinned .nupkg."""

from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile

SCRIPT = Path(__file__).with_name("stage-conpty.py")


def run(*args, accepted=True):
    result = subprocess.run([sys.executable, "-I", SCRIPT, *args], capture_output=True, text=True)
    if result.returncode != (0 if accepted else 2):
        raise AssertionError(f"{args}: unexpected exit {result.returncode}\n{result.stderr}")


def check(root, package):
    run(root / "x64", "--package", package)
    run(root / "arm64", "--package", package, "--arch", "arm64")
    with zipfile.ZipFile(package) as archive:
        for arch, other in (("x64", "arm64"), ("arm64", "x64")):
            app = root / arch
            console = app / "conpty"
            dll = archive.read(f"runtimes/win-{arch}/native/conpty.dll")
            exe = archive.read(f"build/native/runtimes/{arch}/OpenConsole.exe")
            if (console / "conpty.dll").read_bytes() != dll or (console / "OpenConsole.exe").read_bytes() != exe:
                raise AssertionError(f"wrong console files for {arch}")
            # Use the package's two real PE images as fixtures for the header checks.
            (app / "MokeTerminal.exe").write_bytes(exe)
            run(app, "--check", "--arch", arch, accepted=False)
            (app / "moke_win.dll").write_bytes(dll)
            run(app, "--check", "--arch", arch)
            run(app, "--arch", other, "--package", package, accepted=False)
            run(app, "--check", "--arch", arch)
            (console / "OpenConsole.exe").write_bytes(
                archive.read(f"build/native/runtimes/{other}/OpenConsole.exe"))
            run(app, "--check", "--arch", arch, accepted=False)
            (console / "OpenConsole.exe").write_bytes(exe[:-1])
            run(app, "--check", "--arch", arch, accepted=False)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("usage: test-stage-conpty.py PACKAGE.nupkg")
    with tempfile.TemporaryDirectory() as tmp:
        check(Path(tmp), Path(sys.argv[1]))
