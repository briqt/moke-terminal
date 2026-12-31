#!/usr/bin/env python3
# Copyright (C) 2026 郑州墨客智能科技有限公司
# SPDX-License-Identifier: GPL-3.0-or-later
"""Print the license tag of the RPM: one SPDX expression for all that the executable and the fonts contain."""
import json, re, sys
from pathlib import Path

meta, tree = map(Path, sys.argv[1:])
crates = {(p["name"], "v" + p["version"]): p["license"] for p in json.loads(meta.read_text())["packages"]}
linked = sorted({tuple(line.split()[:2]) for line in tree.read_text().splitlines()})
engine = json.loads((Path(__file__).resolve().parents[1] / "scripts/vt/inputs.lock.json").read_text())

expressions = [crates[crate] for crate in linked]
expressions += [p["license"] for p in engine["packages"] if p["use"] == "linked"]
# What no lock file tells the license of.
expressions += [
    # Go runtime and the linked network packages
    "BSD-2-Clause AND BSD-3-Clause AND Apache-2.0 AND MIT AND ISC",
    # Rust standard library
    "(MIT OR Apache-2.0) AND Apache-2.0 WITH LLVM-exception AND Unicode-3.0",
    # libghostty-vt, the Zig runtime and the terminal color schemes
    "MIT AND Apache-2.0",
    # Symbol fonts with their icon sets
    "OFL-1.1 AND MIT AND Apache-2.0 AND CC-BY-4.0",
]

ID = r"[A-Za-z0-9.+-]+(?: WITH [A-Za-z0-9.-]+)?"
terms = set()
for expression in expressions:
    # Cargo still accepts a slash where the user can choose.
    for term in re.split(r" AND (?![^(]*\))", expression.replace("/", " OR ")):
        choices = re.sub(r"^\((.*)\)$", r"\1", term).split(" OR ")
        alone = len(choices) == 1 or term.startswith("(") or " AND " not in expression
        if not alone or not all(re.fullmatch(ID, choice) for choice in choices):
            sys.exit(f"Can't read the license expression {expression}")
        terms.add(tuple(sorted(set(choices))))
own = ("GPL-3.0-or-later",)
if own not in terms:
    sys.exit("The app itself is missing")
print(" AND ".join(" OR ".join(t) if len(t) == 1 else f"({' OR '.join(t)})" for t in [own, *sorted(terms - {own})]))
