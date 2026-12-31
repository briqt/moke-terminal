#!/usr/bin/env python3
"""Check a release tag against the app version and print its notes.

The notes are kept per language and, within a version, per platform:

    ## [1.2.3] - 2027-01-10
    ### Android
    - One to three lines that sum up the version
    #### Fixed
    - Every change

    [1.2.3]: https://github.com/briqt/moke-terminal/releases/tag/v1.2.3

By default this prints the release page. With --json it prints the same notes
by platform and language, with the installers of each platform. With --newer-than
it compares the version code with that of app/build.gradle.kts in an earlier release.

An item may have `code`, **bold** and [links](https://...). Anything else is text.
"""
import datetime
import json
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

REPOSITORY = "https://github.com/briqt/moke-terminal"
LANGUAGES = {"en": "CHANGELOG.md", "zh": "CHANGELOG.zh-CN.md"}
ARCHES = ("x64", "arm64")
# System requirement in each language, then the packages by name.
PLATFORMS = {
    "Android": ({"en": "Android 11 or later", "zh": "Android 11 及以上"}, {"APK": {"arm64": ".apk"}}),
    "Windows": ({"en": "Windows 10 2004 or later", "zh": "Windows 10 2004 及以上"},
                {"EXE": {arch: f"-windows-{arch}-setup.exe" for arch in ARCHES}}),
    "macOS": ({"en": "macOS 15 or later", "zh": "macOS 15 及以上"}, {"DMG": {"arm64": "-macos-arm64.dmg"}}),
    "Linux": ({"en": "GTK 4.14 and libadwaita 1.5 or later", "zh": "GTK 4.14、libadwaita 1.5 及以上"},
              {kind.upper(): {arch: f"-linux-{arch}.{kind}" for arch in ARCHES} for kind in ("deb", "rpm")}),
}
PAGE = {
    "en": ("What's new", "Download", ("Platform", "Requirements"), "Changelog"),
    "zh": ("更新内容", "下载", ("平台", "系统要求"), "更新日志"),
}
# The kinds of changes, in the order they are listed.
TYPES = {
    "added": {"en": "Added", "zh": "新增"},
    "changed": {"en": "Changed", "zh": "变更"},
    "deprecated": {"en": "Deprecated", "zh": "弃用"},
    "removed": {"en": "Removed", "zh": "移除"},
    "fixed": {"en": "Fixed", "zh": "修复"},
    "security": {"en": "Security", "zh": "安全"},
    "known": {"en": "Known issues", "zh": "已知问题"},
}
# The apps show no notes beyond these limits, see moke-domain/src/update/notes.rs.
LIMIT = 128 * 1024
MAX_SUMMARY = 3
MAX_ITEMS = 200
MAX_CHARS = 1000
MARK = re.compile(r"`([^`]+)`"
                  r"|\[((?:`[^`]+`|[^]`])+)]\((https://(?:[^()\s]|\([^()\s]*\))+)\)"
                  r"|\*\*(?=\S)((?:`[^`]+`|[^`])+?)(?<=\S)\*\*")
# Control characters, line separators and what changes the direction of the text.
NOT_PLAIN = re.compile("[\0-\x1f\x7f-\x9f\u061c\u200e\u200f\u2028-\u202e\u2066-\u2069]")


def section(changelog, version, name):
    """Return the release date and the notes of one version."""
    lines = changelog.splitlines()
    headings = {}
    for index, line in enumerate(lines):
        if re.match(r" {0,3}##(?!#)", line):
            if not re.fullmatch(r"## \[[0-9]+\.[0-9]+\.[0-9]+(-rc\.[0-9]+)?](?: - .*)?", line):
                sys.exit(f"Only a version may have a heading like {line!r} ({name}:{index + 1})")
            headings[index] = line[3:]
    target = f"[{version}]"
    matches = [index for index, title in headings.items() if title.startswith(target)]
    if len(matches) != 1:
        sys.exit(f"Expected exactly one heading ## {target} in {name}")
    date = headings[matches[0]].removeprefix(f"{target} - ")
    try:
        valid = datetime.date.fromisoformat(date).isoformat() == date
    except ValueError:
        valid = False
    if not valid:
        sys.exit(f"Expected a release date in {name}: ## {target} - YYYY-MM-DD")
    links = [line for line in lines if line.startswith(f"{target}:")]
    if links != [f"{target}: {REPOSITORY}/releases/tag/v{version}"]:
        sys.exit(f"Expected a link from {target} to its release page in {name}")
    start = matches[0] + 1
    end = next((index for index in headings if index >= start), len(lines))
    body = "\n".join(line for line in lines[start:end] if not re.match(r"\[[^]]+]: ", line)).strip()
    if not body:
        sys.exit(f"Empty release notes for {version} in {name}")
    return date, body


def parse(body, language):
    """Return the notes by platform. Anything out of place is an error."""
    name, types = LANGUAGES[language], {titles[language]: kind for kind, titles in TYPES.items()}
    notes, part, group = {}, None, None
    for line in body.splitlines():
        if not line.strip():
            continue
        if match := re.fullmatch(r"### (\S.*)", line):
            platform = match[1].strip()
            if platform not in PLATFORMS or platform in notes:
                sys.exit(f"Unexpected platform in {name}: {line!r}")
            part, group = {"summary": [], "changes": []}, None
            notes[platform] = part
        elif part and (match := re.fullmatch(r"#### (\S.*)", line)):
            title = match[1].strip()
            if title not in types:
                sys.exit(f"Unknown type of change in {name}: {title!r}")
            group = {"type": types[title], "items": []}
            part["changes"].append(group)
        elif part and (match := re.fullmatch(r"- (?![- \t]*$)(\S.*)", line)):
            (group["items"] if group else part["summary"]).append(match[1].strip())
        else:
            sys.exit(f"Only platforms, groups and one-line '- ' items may appear in {name}, found: {line!r}")
    for platform, part in notes.items():
        if not 1 <= len(part["summary"]) <= MAX_SUMMARY:
            found = len(part["summary"])
            sys.exit(f"Expected a summary of one to three items for {platform} in {name}, found {found}")
        if not part["changes"]:
            sys.exit(f"Empty changelog for {platform} in {name}")
        if any(not entry["items"] for entry in part["changes"]):
            sys.exit(f"Empty group for {platform} in {name}")
        order = [list(TYPES).index(entry["type"]) for entry in part["changes"]]
        if order != sorted(set(order)):
            sys.exit(f"List each type of change once and in order for {platform} in {name}")
        items = [item for entry in part["changes"] for item in entry["items"]]
        if len(items) > MAX_ITEMS:
            sys.exit(f"More than {MAX_ITEMS} changes for {platform} in {name}")
        for item in part["summary"] + items:
            text = render(item, page=False)
            wrong = "Not plain text" if NOT_PLAIN.search(item) else "Only links to https:// may appear" if not text \
                else "Empty text" if not text.strip() else "Too long" if len(text) > MAX_CHARS else None
            if wrong:
                sys.exit(f"{wrong} for {platform} in {name}: {item[:60]!r}")
    return notes


def render(item, page):
    """An item for the page, or without its marks for the apps, which show it as it is.

    Nothing, if it has a link that is not allowed.
    """
    parts, end = [], 0
    for match in [*MARK.finditer(item), None]:
        text = item[end:match.start() if match else None]
        if "](" in text:
            return ""
        # What is no mark must not become one on the page, nor HTML.
        parts.append(re.sub(r"^[#+]|[\\`*_~\[\]<>&]", r"\\\g<0>", text) if page else text)
        if match:
            code, label, target, bold = match.groups()
            inner = code or render(label or bold, page)
            if not inner:
                return ""
            marks = ("`", "`") if code else ("[", f"]({target})") if label else ("**", "**")
            parts.append(f"{marks[0]}{inner}{marks[1]}" if page else inner)
            end = match.end()
    return "".join(parts)


def content(part):
    def plain(item):
        return render(item, page=False)
    return {"summary": [plain(item) for item in part["summary"]],
            "changes": [{**entry, "items": [plain(item) for item in entry["items"]]} for entry in part["changes"]]}


def shape(notes):
    return [(platform, len(part["summary"]), [(entry["type"], len(entry["items"])) for entry in part["changes"]])
            for platform, part in notes.items()]


def files(tag, platform):
    """Every package of a platform, by architecture and kind."""
    return [{"arch": arch, "kind": kind.lower(), "name": f"moke-terminal-{tag}{suffixes[arch]}"}
            for kind, suffixes in PLATFORMS[platform][1].items() for arch in ARCHES if arch in suffixes]


def release_page(tag, notes):
    """One complete part per language: the summary, the downloads, then the folded changelog."""
    order = [platform for platform in PLATFORMS if platform in notes["en"]]
    parts = []
    for language, (news, download, columns, changelog) in PAGE.items():
        lines = [f"## {news}", ""]
        for platform in order:
            lines += [f"### {platform}", "",
                      *(f"- {render(item, page=True)}" for item in notes[language][platform]["summary"]), ""]
        lines += [f"## {download}", "", f"| {' | '.join(columns + ARCHES)} |", "|---|---|---|---|"]
        for platform, (systems, _) in PLATFORMS.items():
            cells = [" · ".join(f"[{file['kind'].upper()}]({REPOSITORY}/releases/download/{tag}/{file['name']})"
                                for file in files(tag, platform) if file["arch"] == arch) or "—" for arch in ARCHES]
            lines.append(f"| {platform} | {systems[language]} | {' | '.join(cells)} |")
        lines += ["", "<details>", f"<summary>{changelog}</summary>", ""]
        for platform in order:
            lines += [f"### {platform}", ""]
            for entry in notes[language][platform]["changes"]:
                lines += [f"#### {TYPES[entry['type']][language]}", "",
                          *(f"- {render(item, page=True)}" for item in entry["items"]), ""]
        parts.append("\n".join([*lines, "</details>"]))
    return "\n\n---\n\n".join(parts)


def load(tag):
    number = "(?:0|[1-9][0-9]*)"
    if not re.fullmatch(rf"v{number}\.{number}\.{number}(?:-rc\.[1-9][0-9]*)?", tag):
        sys.exit("Expected a tag like v1.2.3 or v1.2.3-rc.1")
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
    sections = {language: section(Path(name).read_text(encoding="utf-8"), version, name)
                for language, name in LANGUAGES.items()}
    dates = {date for date, _ in sections.values()}
    notes = {language: parse(body, language) for language, (_, body) in sections.items()}
    if len(dates) != 1:
        sys.exit(f"The release date of {version} differs between languages")
    if shape(notes["en"]) != shape(notes["zh"]):
        sys.exit(f"The notes for {version} differ between languages: {shape(notes['en'])} and {shape(notes['zh'])}")
    return version, dates.pop(), notes


def version_code(path):
    """Return the literal version code. A computed or repeated one is an error."""
    codes = re.findall(r"^[ \t]*versionCode\b(.*)$", Path(path).read_text(encoding="utf-8"), re.MULTILINE)
    if len(codes) != 1 or not (match := re.fullmatch(r"[ \t]*=[ \t]*([1-9][0-9]*)[ \t]*", codes[0])):
        sys.exit(f"Expected a single literal versionCode in {path}")
    return int(match[1])


if __name__ == "__main__":
    arguments = sys.argv[1:]
    if len(arguments) == 2 and arguments[0] == "--newer-than":
        code, earlier = version_code("app/build.gradle.kts"), version_code(arguments[1])
        if code <= earlier:
            sys.exit(f"The version code {code} has to be above {earlier}, which is already released")
        sys.exit()
    options = arguments[:-1]
    if not arguments or options not in ([], ["--json"]):
        sys.exit("Usage: release-metadata.py [--json] TAG | --newer-than FILE")
    tag = arguments[-1]
    version, date, notes = load(tag)
    if options:
        platforms = {platform.lower(): {
            "files": files(tag, platform),
            **{language: content(notes[language][platform]) for language in notes if platform in notes[language]},
        } for platform in PLATFORMS}
        output = json.dumps({"version": version, "date": date, "platforms": platforms}, ensure_ascii=False, indent=2)
        # The apps bound the entire attachment, including the other platforms.
        if len((output + "\n").encode("utf-8")) > LIMIT:
            sys.exit("release-notes.json exceeds the 128 KiB client limit")
        print(output)
    else:
        print(release_page(tag, notes))
