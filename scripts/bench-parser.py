#!/usr/bin/env python3
# Copyright (C) 2026 郑州墨客智能科技有限公司
# SPDX-License-Identifier: GPL-3.0-or-later
"""Measure how fast the core parses terminal output, without drawing it.

Builds the replay example of moke-vt and feeds it 1 MiB each of generated output: plain text,
colored text, Chinese text and full-screen redraws. Prints the median of three rounds in MB/s.
Needs what a build of the core needs, see CONTRIBUTING.md.
"""
import json
import random
import statistics
import subprocess
import sys
import tempfile
from pathlib import Path

CORE = Path(__file__).resolve().parents[1] / "core"
WORDS = "build test error warning src main server compile finished running passed module kernel session".split()
HAN = "终端连接会话内核网络编译测试通过失败文件目录服务器程序输出"
SIZE = 1 << 20


def plain(rng):
    return " ".join(rng.choices(WORDS, k=12)) + "\r\n"


def colored(rng):
    return "".join(f"\x1b[38;5;{rng.randrange(256)}m{rng.choice(WORDS)}\x1b[0m " for _ in range(10)) + "\r\n"


def chinese(rng):
    return "".join(rng.choices(HAN, k=50)) + "\r\n"


def redraw(rng):
    return "\x1b[H" + "".join(f"\x1b[{row};1H\x1b[K\x1b[1;3{row % 8}m" + " ".join(rng.choices(WORDS, k=10))
                              for row in range(1, 40))


def trace(path, line):
    rng, data = random.Random(7), bytearray()
    while len(data) < SIZE:
        data += line(rng).encode()
    steps = [f"data {bytes(data[at:at + 4096]).hex()}" for at in range(0, len(data), 4096)]
    path.write_text("\n".join(["size 120 40", *steps]) + "\n", encoding="ascii")


def main():
    build = subprocess.run(
        ["cargo", "build", "--release", "--locked", "-p", "moke-vt", "--example", "replay",
         "--features", "replay", "--message-format=json-render-diagnostics"],
        cwd=CORE, check=True, stdout=subprocess.PIPE, encoding="utf-8",
    )
    replay, = (item["executable"] for item in map(json.loads, build.stdout.splitlines())
               if item["reason"] == "compiler-artifact" and item["target"]["name"] == "replay"
               and "example" in item["target"]["kind"] and item.get("executable"))
    with tempfile.TemporaryDirectory() as folder:
        palette = Path(folder) / "palette"
        palette.write_bytes(bytes(i * k % 256 for i in range(259) for k in (1, 3, 7)))
        for kind in (plain, colored, chinese, redraw):
            path = Path(folder) / kind.__name__
            trace(path, kind)
            rates = []
            for _ in range(3):
                run = subprocess.run([replay, "time", palette, path], capture_output=True, text=True, check=True)
                size, nanoseconds = map(int, run.stdout.split()[:2])
                rates.append(size * 1000 / nanoseconds)
            print(f"{kind.__name__:8} {statistics.median(rates):5.0f} MB/s")


if __name__ == "__main__":
    sys.exit(main())
