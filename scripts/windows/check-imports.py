#!/usr/bin/env python3
# Copyright (C) 2026 郑州墨客智能科技有限公司
# SPDX-License-Identifier: GPL-3.0-or-later
"""Check normal and delay-load imports without searching the build machine's PATH."""

import argparse
import hashlib
from pathlib import Path
import struct

MACHINES = {"x64": 0x8664, "arm64": 0xAA64, "x86": 0x14C}
WINDOWING = {
    "x64": "6a1555727046f5b3b2507ebb3a5ce8b422bba0e72882fa2851b7c99ea0101970",
    "arm64": "7bb75634266085e4cc1310640c8ab6c5c8c9563566764c6ca2218c868ec03cff",
}


def system_imports():
    # API sets are contracts. Match the entire contract and major version,
    # allowing revisions through the one mapped by the target system.
    allowed = set()
    for row in Path(__file__).with_name("windows-10-2004.txt").read_text(encoding="utf-8").splitlines():
        if not row or row.startswith("#"):
            continue
        name, *host = row.split()
        if not host:
            allowed.add(name)
        else:
            if len(host) != 1 or host[0] not in allowed:
                raise ValueError(f"Unknown system host for {name}")
            prefix, revision = name.removesuffix(".dll").rsplit("-", 1)
            allowed.update(f"{prefix}-{n}.dll" for n in range(int(revision) + 1))
    return allowed


def imports(data, arch, *, resource=False):
    """Read PE data directories 1 and 13. The installer bootstrap is PE32."""
    def u32(at):
        return struct.unpack_from("<I", data, at)[0]

    pe = u32(60)
    if data[:2] != b"MZ" or data[pe:pe + 4] != b"PE\0\0":
        raise ValueError("invalid PE header")
    machine, count, size = struct.unpack_from("<HH12xH", data, pe + 4)
    optional = pe + 24
    magic = struct.unpack_from("<H", data, optional)[0]
    directories = {(0x8664, 0x20B): 112, (0xAA64, 0x20B): 112, (0x14C, 0x10B): 96}.get((machine, magic))
    if not directories or size < directories + 14 * 8 or u32(optional + directories - 4) < 14:
        raise ValueError("unsupported or incomplete PE image")
    if not count or optional + size + 40 * count > len(data):
        raise ValueError("missing section table")
    headers = [optional + size + 40 * index for index in range(count)]
    # Metadata and localized resources can use PE32 containers on either CPU.
    if resource:
        if u32(optional + 4) or u32(optional + 16) or any(u32(at + 36) & 0x20000000 for at in headers):
            raise ValueError("unexpected code in metadata or language resource")
    elif machine != MACHINES[arch]:
        raise ValueError(f"expected {arch}, found machine {machine:#06x}")
    sections = [struct.unpack_from("<III", data, at + 12) for at in headers]

    def offset(rva):
        for start, length, raw in sections:
            if start <= rva < start + length and raw + length <= len(data):
                return raw + rva - start
        raise ValueError(f"invalid RVA {rva:#x}")

    for index, stride, name_offset in ((1, 20, 12), (13, 32, 4)):
        rva, length = struct.unpack_from("<II", data, optional + directories + index * 8)
        if not rva and not length:
            continue
        for pos in range(0, length - stride + 1, stride):
            at = offset(rva + pos)
            if not any(data[at:at + stride]):
                break
            if index == 13 and u32(at) != 1:
                raise ValueError("expected RVA-based delay imports")
            start = offset(u32(at + name_offset))
            name = data[start:data.index(b"\0", start)].decode("ascii").lower()
            yield name, index == 13
        else:
            raise ValueError("unterminated import directory")


def check(app, installer, arch, *, installed=False):
    system = system_imports()
    files = sorted(p for p in app.rglob("*") if p.is_file() and p.suffix.lower() in
                   (".exe", ".dll", ".mui", ".winmd"))
    if not (app / "MokeTerminal.exe").is_file() or not (app / "moke_win.dll").is_file():
        raise ValueError("no application binaries")
    uninstaller = app / "unins000.exe"
    if uninstaller.is_file() != installed:
        raise ValueError("unexpected or missing generated uninstaller")
    bundled = {(p.parent, p.name.lower()) for p in files if p.suffix.lower() in (".exe", ".dll")}
    unresolved = []
    for path in [*files, installer]:
        data = path.read_bytes()
        if path.name.lower() == "vcruntime140.dll":
            raise ValueError(f"unexpected runtime: {path}")
        # Only the bootstrap and the installed uninstaller run under x86 emulation.
        expected = "x86" if path in (installer, uninstaller) else arch
        resource = path.suffix.lower() in (".mui", ".winmd")
        try:
            dependencies = list(imports(data, expected, resource=resource))
        except (ValueError, struct.error) as error:
            raise ValueError(f"{path}: {error}") from error
        if resource:
            if dependencies:
                raise ValueError(f"{path}: unexpected imports in resource")
            continue
        for name, delay in dependencies:
            if name == "vcruntime140.dll":
                raise ValueError(f"{path} imports {name}")
            if name in system or (path.parent, name) in bundled or (path != installer and (app, name) in bundled):
                continue
            # The pinned windowing component has one delay import
            # for newer systems. Never permit it at load time or on another build.
            if (delay and name == "ext-ms-win-windowing-internal-l1-1-0.dll"
                    and path.name.lower() == "microsoft.ui.windowing.core.dll"
                    and hashlib.sha256(data).hexdigest() == WINDOWING[arch]):
                print(f"::warning::{path.name} delay-loads {name}, absent on Windows 10 2004")
                continue
            unresolved.append(f"{path}: unresolved {'delay ' if delay else ''}import {name!r}")
        print(f"{path.name} ({expected}): {len(dependencies)} imports, {sum(delay for _, delay in dependencies)} delayed")
    if unresolved:
        raise ValueError("\n".join(unresolved))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    parser.add_argument("installer", type=Path)
    parser.add_argument("--arch", choices=WINDOWING, required=True)
    parser.add_argument("--installed", action="store_true")
    args = parser.parse_args()
    check(args.app, args.installer, args.arch, installed=args.installed)
