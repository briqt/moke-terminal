#!/usr/bin/env python3
"""Check a release tag against the app version and print its notes.

The notes are kept per language and, within a version, per platform:

    ## [1.2.3]
    ### Android
    - One to three highlights
    #### Fixed
    - Every change

By default this prints the release page. With --json it prints the same notes
for the apps, which show only their own platform and language.
"""
import json
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

DOWNLOADS = "https://github.com/briqt/moke-terminal/releases/download"
LANGUAGES = {"en": "CHANGELOG.md", "zh": "CHANGELOG.zh-CN.md"}
PLATFORMS = {
    "Android": ("Android 11 or later / Android 11 及以上", "Download APK / 下载 APK", ".apk"),
    "Windows": ("Windows 10 2004 or later, x64 / Windows 10 2004 及以上，x64",
                "Download installer / 下载安装程序", "-windows-x64-setup.exe"),
}


def section(changelog, version, name):
    lines = changelog.splitlines()
    headings = {}
    for index, line in enumerate(lines):
        match = re.fullmatch(r" {0,3}##(?:[ \t]+(.*))?", line)
        if match:
            headings[index] = (match[1] or "").strip(" \t")
    target = f"[{version}]"
    matches = [index for index, title in headings.items() if title.startswith(target)]
    if len(matches) != 1 or headings[matches[0]] != target:
        sys.exit(f"Expected exactly one heading ## {target} in {name}")
    start = matches[0] + 1
    end = next((index for index in headings if index >= start), len(lines))
    body = "\n".join(lines[start:end]).strip()
    if not body:
        sys.exit(f"Empty release notes for {version} in {name}")
    return body


def parse(body, name):
    """Return the notes by platform. Anything out of place is an error."""
    notes, platform, group = {}, None, None
    for line in body.splitlines():
        if not line.strip():
            continue
        if match := re.fullmatch(r"### (\S.*)", line):
            platform = match[1].strip()
            if platform not in PLATFORMS or platform in notes:
                sys.exit(f"Unexpected platform in {name}: {line!r}")
            group = None
            notes[platform] = {"highlights": [], "sections": []}
        elif platform and (match := re.fullmatch(r"#### (\S.*)", line)):
            group = {"title": match[1].strip(), "items": []}
            notes[platform]["sections"].append(group)
        elif platform and (match := re.fullmatch(r"- (?![- \t]*$)(\S.*)", line)):
            (group["items"] if group else notes[platform]["highlights"]).append(match[1].strip())
        else:
            sys.exit(f"Only platforms, groups and one-line '- ' items may appear in {name}, found: {line!r}")
    for platform, part in notes.items():
        if not 1 <= len(part["highlights"]) <= 3:
            sys.exit(f"Expected one to three highlights for {platform} in {name}, found {len(part['highlights'])}")
        if any(not entry["items"] for entry in part["sections"]):
            sys.exit(f"Empty group for {platform} in {name}")
    if "Android" not in notes:
        sys.exit(f"No Android notes in {name}")
    return notes


def shape(notes):
    return [(platform, len(part["highlights"]), [len(entry["items"]) for entry in part["sections"]])
            for platform, part in notes.items()]


def release_page(tag, notes, bodies):
    # Apps up to 0.3.1-rc.3 show the first three items of this page whatever
    # their language, so each carries both and Android comes first.
    order = sorted(notes["en"], key=list(PLATFORMS).index)
    lines = [f"- {'' if platform == 'Android' else platform + ': '}{en} / {zh}"
             for platform in order
             for en, zh in zip(notes["en"][platform]["highlights"], notes["zh"][platform]["highlights"])]
    lines += ["", "| Platform / 平台 | Download / 下载 |", "|---|---|"]
    for platform in order:
        system, label, suffix = PLATFORMS[platform]
        lines.append(f"| {system} | [{label}]({DOWNLOADS}/{tag}/moke-terminal-{tag}{suffix}) |")
    # GitHub renders Markdown inside <details> only after a blank line.
    for title, language in (("Full release notes", "en"), ("完整更新说明", "zh")):
        lines += ["", f"<details><summary>{title}</summary>", "", bodies[language], "", "</details>"]
    return "\n".join(lines)


def load(tag):
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z]+(?:\.[0-9A-Za-z]+)*)?", tag):
        sys.exit("Invalid release tag")
    version = tag[1:]
    gradle = Path("app/build.gradle.kts").read_text(encoding="utf-8")
    # Reject ambiguous or computed versions instead of selecting one literal.
    candidates = [line for line in gradle.splitlines() if re.search(r"\bversionName\b", line)]
    assignment = rf'[ \t]*versionName[ \t]*=[ \t]*"{re.escape(version)}"[ \t]*'
    if len(candidates) != 1 or not re.fullmatch(assignment, candidates[0]):
        sys.exit("Expected a single literal versionName matching the release tag")
    project = ET.parse("windows/app/MokeTerminal.csproj")
    if [node.text for node in project.findall("PropertyGroup/Version")] != [version]:
        sys.exit("Expected a single Windows Version matching the release tag")
    bodies = {language: section(Path(name).read_text(encoding="utf-8"), version, name)
              for language, name in LANGUAGES.items()}
    notes = {language: parse(bodies[language], name) for language, name in LANGUAGES.items()}
    if shape(notes["en"]) != shape(notes["zh"]):
        sys.exit(f"The notes for {version} differ between languages: {shape(notes['en'])} and {shape(notes['zh'])}")
    return version, notes, bodies


if __name__ == "__main__":
    arguments = sys.argv[1:]
    as_json = arguments[:1] == ["--json"]
    if len(arguments) != 1 + as_json:
        sys.exit("Usage: release-metadata.py [--json] TAG")
    version, notes, bodies = load(arguments[-1])
    if as_json:
        platforms = {platform.lower(): {language: notes[language][platform] for language in notes}
                     for platform in notes["en"]}
        print(json.dumps({"version": version, "platforms": platforms}, ensure_ascii=False, indent=2))
    else:
        print(release_page(arguments[-1], notes, bodies))
