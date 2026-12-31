#!/usr/bin/env python3
# Copyright (C) 2026 郑州墨客智能科技有限公司
# SPDX-License-Identifier: GPL-3.0-or-later
"""Stage the pinned console runtime or check a Windows application directory."""

import argparse
import hashlib
import io
from pathlib import Path
import struct
import urllib.request
import zipfile

PACKAGE = "microsoft.windows.console.conpty"
VERSION = "1.25.261218001"
URL = f"https://api.nuget.org/v3-flatcontainer/{PACKAGE}/{VERSION}/{PACKAGE}.{VERSION}.nupkg"
SHA256 = "86e2d70f26646b6d717471d31d3c66651de9c2d96fd3e893a798e1682c9054ed"

MACHINES = {"x64": 0x8664, "arm64": 0xAA64}
APPLICATION = ("MokeTerminal.exe", "moke_win.dll")
CONSOLE = ("conpty/conpty.dll", "conpty/OpenConsole.exe")

NOTICE = f"""Microsoft.Windows.Console.ConPTY {VERSION}
MIT License

Copyright (c) Microsoft Corporation.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
"""


def check_pe(name, data, arch):
    def require(condition, reason):
        if not condition:
            raise ValueError(f"{name}: {reason}")

    require(len(data) >= 64 and data[:2] == b"MZ", "missing DOS header")
    offset = struct.unpack_from("<I", data, 60)[0]
    require(64 <= offset <= len(data) - 24 and data[offset:offset + 4] == b"PE\0\0",
            "invalid PE header")
    machine, sections, size, flags = struct.unpack_from("<HH12xHH", data, offset + 4)
    require(machine == MACHINES[arch], f"expected {arch}, found machine {machine:#06x}")
    require(flags & 2 and bool(flags & 0x2000) == name.lower().endswith(".dll"),
            "wrong executable type")
    optional = offset + 24
    table = optional + size
    require(size >= 112 and sections and table + 40 * sections <= len(data),
            "incomplete PE headers")
    require(data[optional:optional + 2] == b"\x0b\x02", "expected PE32+")
    for index in range(sections):
        length, start = struct.unpack_from("<II", data, table + 40 * index + 16)
        require(not length or start + length <= len(data), "truncated PE section")
    # The certificate table uses a file offset and can follow the final section.
    directories = struct.unpack_from("<I", data, optional + 108)[0]
    require(112 + 8 * directories <= size, "truncated PE data directories")
    if directories > 4:
        start, length = struct.unpack_from("<II", data, optional + 112 + 4 * 8)
        require(not length or start + length <= len(data), "truncated certificate table")


def check_application(directory, arch, *, complete):
    names = APPLICATION + CONSOLE if complete else APPLICATION
    for name in names:
        path = directory / name
        if complete or path.exists():
            check_pe(name, path.read_bytes(), arch)


def stage(app_dir, arch, package):
    check_application(app_dir, arch, complete=False)
    if package:
        data = package.read_bytes()
    else:
        with urllib.request.urlopen(URL, timeout=60) as response:
            data = response.read()
    if hashlib.sha256(data).hexdigest() != SHA256:
        raise SystemExit("ConPTY package checksum mismatch")
    members = (f"runtimes/win-{arch}/native/conpty.dll",
               f"build/native/runtimes/{arch}/OpenConsole.exe")
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        files = {Path(name).name: archive.read(name) for name in members}
    for name, content in files.items():
        check_pe(name, content, arch)
    dest = app_dir / "conpty"
    dest.mkdir(parents=True, exist_ok=True)
    (dest / "LICENSE.txt").write_text(NOTICE, encoding="utf-8")
    for name, content in files.items():
        (dest / name).write_bytes(content)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app_dir", type=Path)
    parser.add_argument("--arch", choices=MACHINES, default="x64")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--package", type=Path, help="use an offline .nupkg")
    mode.add_argument("--check", action="store_true",
                      help="check the four PE files without staging or downloading")
    args = parser.parse_args()
    try:
        if args.check:
            check_application(args.app_dir, args.arch, complete=True)
            print(f"Application and console PE files match {args.arch}")
        else:
            stage(args.app_dir, args.arch, args.package)
    except (KeyError, OSError, ValueError, zipfile.BadZipFile) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
