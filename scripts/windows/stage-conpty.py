#!/usr/bin/env python3
# Copyright (C) 2026 briqt
# SPDX-License-Identifier: GPL-3.0-or-later
"""Stage the pinned x64 console runtime beside the application executable."""

import argparse
import hashlib
import io
from pathlib import Path
import urllib.request
import zipfile

PACKAGE = "microsoft.windows.console.conpty"
VERSION = "1.25.261218001"
URL = f"https://api.nuget.org/v3-flatcontainer/{PACKAGE}/{VERSION}/{PACKAGE}.{VERSION}.nupkg"
SHA256 = "86e2d70f26646b6d717471d31d3c66651de9c2d96fd3e893a798e1682c9054ed"
FILES = ("runtimes/win-x64/native/conpty.dll", "build/native/runtimes/x64/OpenConsole.exe")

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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app_dir", type=Path)
    parser.add_argument("--package", type=Path, help="use an offline .nupkg")
    args = parser.parse_args()
    if args.package:
        data = args.package.read_bytes()
    else:
        with urllib.request.urlopen(URL, timeout=60) as response:
            data = response.read()
    if hashlib.sha256(data).hexdigest() != SHA256:
        raise SystemExit("ConPTY package checksum mismatch")
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        files = {Path(name).name: archive.read(name) for name in FILES}
    dest = args.app_dir / "conpty"
    dest.mkdir(parents=True, exist_ok=True)
    (dest / "LICENSE.txt").write_text(NOTICE, encoding="utf-8")
    for name, content in files.items():
        (dest / name).write_bytes(content)


if __name__ == "__main__":
    main()
