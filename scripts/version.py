#!/usr/bin/env python3
"""Resolve an application version from a release tag, or use the development build."""
import argparse
from pathlib import Path
import re
import sys
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[1]
DEVELOPMENT = (ROOT / "core/crates/moke-domain/src/update/development.txt").read_text().strip()
TAG = re.compile(r"v(0|[1-9][0-9]{0,3})\.(0|[1-9][0-9]?)\.(0|[1-9][0-9]?)(?:-rc\.([1-9][0-9]?))?")


def release_code(tag):
    match = TAG.fullmatch(tag)
    if not match:
        sys.exit("Expected a tag like v1.2.3 or v1.2.3-rc.1 (minor and patch at most 99)")
    major, minor, patch, rc = match.groups()
    if int(major) > 2099 or rc == "99":
        sys.exit("Expected major 0–2099 and release candidate 1–98")
    return int(major) * 1_000_000 + int(minor) * 10_000 + int(patch) * 100 + int(rc or 99)


def build(tag):
    if tag is None or tag == "v" + DEVELOPMENT:
        return DEVELOPMENT, 1
    return tag[1:], release_code(tag)


def newer(tag, previous):
    code = release_code(tag)
    # The last APK with a manually assigned version code used 101.
    if code <= 101 or not previous:
        sys.exit("Expected published releases and a version code above 101")
    for published in previous:
        earlier = release_code(published)
        if tag == published:
            sys.exit(f"{tag} is already published")
        if "-rc." not in published and code <= earlier:
            sys.exit(f"{tag} must be newer than the stable release {published}")
        if tag.partition("-")[0] == published.partition("-")[0] and code < earlier:
            sys.exit(f"Release candidates for the same version must advance beyond {published}")
    return code


def check_build_files(root):
    """Require the actual version assignments to use the shared inputs."""
    gradle = (root / "app/build.gradle.kts").read_text(encoding="utf-8")
    assignments = re.findall(r"^[ \t]*(versionName|versionCode)[ \t]*=[ \t]*(.+?)[ \t]*$", gradle, re.MULTILINE)
    if sorted(assignments) != [("versionCode", "appCode.toInt()"), ("versionName", "appVersion")]:
        sys.exit("The Android version must come from the build tag")
    project = ET.parse(root / "windows/app/MokeTerminal.csproj")
    values = [v.text for v in project.findall(".//PropertyGroup/Version")]
    if len(values) != 1 or not values[0] or not values[0].startswith("$(") or "development.txt" not in values[0]:
        sys.exit("The Windows project must default to the shared development version")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tag", nargs="?")
    parser.add_argument("--field", choices=("name", "code", "tag", "linux"))
    parser.add_argument("--check-build-files", action="store_true")
    parser.add_argument("--published", action="store_true", help="Read published release tags from stdin")
    args = parser.parse_args()
    if args.check_build_files:
        check_build_files(ROOT)
    elif args.published:
        if not args.tag:
            parser.error("A release tag is required")
        print(newer(args.tag, sys.stdin.read().splitlines()))
    else:
        name, code = build(args.tag)
        print({"name": name, "code": code, "tag": "v" + name, "linux": name.replace("-", "~"),
               None: f"{name} {code}"}[args.field])
