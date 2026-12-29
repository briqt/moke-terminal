"""Check the pinned Go module graph and collect notices for linked packages."""
from pathlib import Path
import os
import re
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from notices import REQUIRED, collect, license_files, write

# This desktop module keeps its copyright line in the source file.
REQUIRED["golang.zx2c4.com/wintun"] = [("wintun.go", "WireGuard LLC")]

allowed = re.compile(
    r"Apache License,? (?:Version )?2\.0|Permission is hereby granted,? free of charge|"
    r"Redistribution and use in source and binary forms|Permission to use, copy, modify, and|"
    r"Mozilla Public License,? (?:Version |v\. )?2\.0|"
    r"This is free and unencumbered software released into the public domain|SPDX-License-Identifier: Unlicense\b", re.I)
mpl_title = re.compile(r"\bMozilla Public License,? (?:Version |v\. )?2\.0\b", re.I)
mpl_secondary = re.compile(
    r'1\.12\. ["“]Secondary License["”] means either the GNU General Public License, Version 2\.0, '
    r'the GNU Lesser General Public License, Version 2\.1, the GNU Affero General Public License, '
    r'Version 3\.0, or any later versions of those licenses\.', re.I)
copyleft = re.compile(
    r"\bGNU (?:Affero |Lesser |Library )?General Public License\b|"
    r"\b(?:AGPL|LGPL|GPL)(?:-[123]|\s*(?:v(?:ersion)?\s*)?[23])(?:\.\d+)?\b|\b(?:AGPL|LGPL)\b", re.I)
# A negative comparison in a permissive notice does not grant a second license.
negative_reference = re.compile(r"\b(?:not (?:licensed|distributed) under|unlike) (?:the )?(?:" + copyleft.pattern + r")", re.I)

def walk_error(error):
    raise error

stage, cache = Path(sys.argv[1]), Path(sys.argv[2]).resolve()
linked, tools = ({tuple(row.split("\t")) for row in (stage / name).read_text().splitlines() if row}
                 for name in ("linked.tsv", "tools.tsv"))
if not linked:
    sys.exit("Missing linked Go dependencies")
modules = sorted({row[:3] for row in linked | tools})
for module, version, directory in modules:
    root = Path(directory)
    if not version or not root.is_absolute() or not root.is_dir() or not root.resolve().is_relative_to(cache):
        sys.exit(f"Missing cached dependency: {module}@{version}")
    approved = False
    for parent, dirs, files in os.walk(root, onerror=walk_error):
        dirs.sort()
        parts = Path(parent).relative_to(root).parts
        collections = ("licenses", "licences")
        in_collection = any(part.lower() in collections for part in parts)
        for name in sorted(files):
            if not in_collection and not name.lower().startswith(("license", "licence", "copying", "unlicense")):
                continue
            path = Path(parent, name)
            content = " ".join(path.read_text(encoding="utf-8", errors="replace").split())
            if mpl_title.search(content):
                # MPL 2.0 defines these names without granting any secondary license here.
                content = mpl_secondary.sub("", content, count=1)
            if copyleft.search(negative_reference.sub("", content)):
                sys.exit(f"Disallowed license: {module}@{version} ({path.relative_to(root)})")
            module_license = not parts or parts[0].lower() in collections
            if module_license and path.suffix.lower() != ".go" and allowed.search(content):
                approved = True
    if not approved:
        sys.exit(f"Missing or unrecognized root license: {module}@{version}")
print(f"License check passed for {len(modules)} Go modules")

# Bundle the notices of the linked packages, from each package up to the root of its module.

# Some distributions keep the license next to the toolchain instead of in it.
goroot = Path(sys.argv[3])
toolchain = next((text for p in (goroot / "LICENSE", goroot.parent / "LICENSE") if p.is_file()
                  for text in [p.read_text(encoding="utf-8")] if "The Go Authors" in text), None)
if toolchain is None:
    sys.exit(f"No license file for Go in {goroot}")
entries = [("Go " + sys.argv[4].removeprefix("go"), toolchain)]
folders = {}
for module, version, directory, package in sorted(linked):
    root, folder = Path(directory), Path(package)
    known = folders.setdefault((module, version), [root])
    while folder != root and folder not in known:
        known.append(folder)
        folder = folder.parent
for (module, version), known in folders.items():
    if not license_files(known[0]):
        known += [d for d in sorted(known[0].iterdir()) if d.name.lower() in ("licenses", "licences")]
    entries += collect(f"{module} {version}", known)
write(stage / "go.txt", entries)
