#!/usr/bin/env python3
"""Run release-metadata.py against small sample projects."""
import json
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from version import DEVELOPMENT, ROOT, build, check_build_files, newer, release_code

SCRIPT = Path(__file__).resolve().with_name("release-metadata.py")
EN = "### Android\n\n- First\n- Second\n\n#### Fixed\n- Detail\n\n### Windows\n\n- Preview\n\n#### Added\n- Shell"
ZH = "### Android\n\n- 第一\n- 第二\n\n#### 修复\n- 细节\n\n### Windows\n\n- 预览\n\n#### 新增\n- 终端"
REPOSITORY = (ROOT / "core/crates/moke-domain/src/update/repository.txt").read_text().strip()
# What the apps do with the notes, and the sample that its tests read.
KERNEL = SCRIPT.parents[1] / "core/crates/moke-domain"
SAMPLE = KERNEL / "tests/fixtures/update"


def run(en=EN, zh=ZH, version="1.2.3", options=(), date=" - 2027-01-10", link=None, files=None):
    files = files or {name: (
        f"# Changelog\n\n## [{version}]{date}\n\n{body}\n\n## [1.0.0]\n\n- Older\n\n"
        f"[{version}]: {link or f'{REPOSITORY}/releases/tag/v{version}'}\n")
        for name, body in (("CHANGELOG.md", en), ("CHANGELOG.zh-CN.md", zh))}
    with tempfile.TemporaryDirectory() as directory:
        for name, text in files.items():
            path = Path(directory) / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8")
        return subprocess.run([sys.executable, "-I", str(SCRIPT), *options, f"v{version}"], cwd=directory,
                              capture_output=True, encoding="utf-8")


def fixture(name):
    text = (SAMPLE / name).read_text(encoding="utf-8")
    return re.sub(r"https://github.com/[^/]+/[^/]+/releases/tag/", REPOSITORY + "/releases/tag/", text)


class ReleaseNotesTest(unittest.TestCase):
    def output(self, *args, **kwargs):
        result = run(*args, **kwargs)
        self.assertEqual(result.returncode, 0, result.stderr)
        return result.stdout

    def rejected(self, *args, **kwargs):
        result = run(*args, **kwargs)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(result.stdout, "")
        return result.stderr

    def test_page_layout(self):
        base = f"{REPOSITORY}/releases/download/v1.2.3/moke-terminal-v1.2.3"
        def table(columns, *systems):
            return (f"| {columns} | x64 | arm64 |\n|---|---|---|---|\n"
                    f"| Android | {systems[0]} | — | [APK]({base}.apk) |\n"
                    f"| Windows | {systems[1]} | [EXE]({base}-windows-x64-setup.exe) | "
                    f"[EXE]({base}-windows-arm64-setup.exe) |\n"
                    f"| macOS | {systems[2]} | — | [DMG]({base}-macos-arm64.dmg) |\n"
                    f"| Linux | {systems[3]} | [DEB]({base}-linux-x64.deb) · [RPM]({base}-linux-x64.rpm) | "
                    f"[DEB]({base}-linux-arm64.deb) · [RPM]({base}-linux-arm64.rpm) |\n\n")
        self.assertEqual(self.output(), (
            "## What's new\n\n### Android\n\n- First\n- Second\n\n### Windows\n\n- Preview\n\n## Download\n\n"
            + table("Platform | Requirements", "Android 11 or later", "Windows 10 2004 or later", "macOS 15 or later",
                    "GTK 4.14 and libadwaita 1.5 or later")
            + "<details>\n<summary>Changelog</summary>\n\n### Android\n\n#### Fixed\n\n- Detail\n\n"
            "### Windows\n\n#### Added\n\n- Shell\n\n</details>\n\n---\n\n"
            "## 更新内容\n\n### Android\n\n- 第一\n- 第二\n\n### Windows\n\n- 预览\n\n## 下载\n\n"
            + table("平台 | 系统要求", "Android 11 及以上", "Windows 10 2004 及以上", "macOS 15 及以上",
                    "GTK 4.14、libadwaita 1.5 及以上")
            + "<details>\n<summary>更新日志</summary>\n\n### Android\n\n#### 修复\n\n- 细节\n\n"
            "### Windows\n\n#### 新增\n\n- 终端\n\n</details>\n"))

    def test_json_is_split_by_platform_and_language(self):
        data = json.loads(self.output(options=["--json"]))
        platforms = data.pop("platforms")
        self.assertEqual(data, {"version": "1.2.3", "date": "2027-01-10"})
        self.assertEqual(platforms["android"], {
            "files": [{"arch": "arm64", "kind": "apk", "name": "moke-terminal-v1.2.3.apk"}],
            "en": {"summary": ["First", "Second"], "changes": [{"type": "fixed", "items": ["Detail"]}]},
            "zh": {"summary": ["第一", "第二"], "changes": [{"type": "fixed", "items": ["细节"]}]}})
        self.assertEqual([(file["arch"], file["kind"]) for file in platforms["linux"]["files"]],
                         [("x64", "deb"), ("arm64", "deb"), ("x64", "rpm"), ("arm64", "rpm")])

    def test_the_kernel_reads_what_this_writes(self):
        logs = {name: fixture(name) for name in ("CHANGELOG.md", "CHANGELOG.zh-CN.md")}
        self.assertEqual(self.output(version="1.2.0-rc.2", options=["--json"], files=logs),
                         (SAMPLE / "release-notes.json").read_text(encoding="utf-8"))

    def test_the_limits_are_those_of_the_kernel(self):
        def limits(text, assigned):
            return {name: eval(value) for name, value in re.findall(assigned, text, re.MULTILINE)
                    if re.fullmatch(r"[0-9 *_]+", value)}
        kernel = limits((KERNEL / "src/update/notes.rs").read_text(encoding="utf-8"),
                        r"^(?:pub\(super\) )?const ([A-Z_]+): usize = (.*);$")
        own = limits(SCRIPT.read_text(encoding="utf-8"), r"^([A-Z_]+) = (.*)$")
        self.assertGreaterEqual(kernel.pop("MAX_GROUPS"), 7)
        self.assertEqual(own, kernel)

    def test_only_the_page_has_marks(self):
        item = "**Bold `code`** and `a **b** [c](d)`, see [the docs](https://example.org/x_(y)) or 2 ** 3"
        plain = "Bold code and a **b** [c](d), see the docs or 2 ** 3"
        page = item.replace("2 ** 3", r"2 \*\* 3")
        notes = [f"### Android\n- {item}\n#### {title}\n- {item}" for title in ("Fixed", "修复")]
        self.assertEqual(self.output(*notes).count(page), 4)
        android = json.loads(self.output(*notes, options=["--json"]))["platforms"]["android"]
        for language in ("en", "zh"):
            self.assertEqual(android[language], {
                "summary": [plain], "changes": [{"type": "fixed", "items": [plain]}]})

    def test_what_is_no_mark_is_text(self):
        def notes(item):
            return [f"### Android\n- A\n#### {title}\n- {item}" for title in ("Fixed", "修复")]
        for item, page in (("</details><!-- a -->", r"\</details\>\<!-- a --\>"),
                           ("a_b & *c* &lt;", r"a\_b \& \*c\* \&lt;"),
                           ("# 1", r"\# 1"), ("`<br>` [x] \\", r"`<br>` \[x\] " + "\\" * 2)):
            with self.subTest(item=item):
                self.assertEqual(self.output(*notes(item)).count(f"\n- {page}\n"), 2)
                android = json.loads(self.output(*notes(item), options=["--json"]))["platforms"]["android"]
                self.assertEqual(android["en"]["changes"][0]["items"], [item.replace("`", "")])
        for item in ("[a](http://example.org)", "**[a](javascript:b)**", "![a](b)", "[a](https://example.org b)"):
            with self.subTest(item=item):
                self.assertIn("Only links", self.rejected(*notes(item)))
        for item in ("` `", "[ ](https://example.org)", "[` `](https://example.org)"):
            with self.subTest(item=item):
                self.assertIn("Empty text", self.rejected(*notes(item)))

    def test_a_platform_without_changes_keeps_its_files(self):
        notes = "### Windows\n- A\n#### Fixed\n- B", "### Windows\n- 甲\n#### 修复\n- 乙"
        page = self.output(*notes, "1.2.3-rc.4")
        self.assertNotIn("### Android", page)
        self.assertIn("/download/v1.2.3-rc.4/moke-terminal-v1.2.3-rc.4.apk)", page)
        platforms = json.loads(self.output(*notes, options=["--json"]))["platforms"]
        self.assertEqual(list(platforms), ["android", "windows", "macos", "linux"])
        self.assertEqual(list(platforms["android"]), ["files"])

    def test_shared_notes_are_written_once_and_reach_every_platform(self):
        notes = [f"### {both}\n- S1\n#### {fixed}\n- A\n### {desktop}\n- S2\n#### {added}\n- B\n#### {fixed}\n- C\n"
                 f"### macOS\n#### {fixed}\n- D\n### Linux\n- S3\n"
                 for both, desktop, added, fixed in (("All platforms", "Desktop", "Added", "Fixed"),
                                                     ("全平台", "桌面版", "新增", "修复"))]
        page = self.output(*notes)
        for item in ("S1", "S2", "S3", "A", "B", "C", "D"):
            self.assertEqual(page.count(f"\n- {item}\n"), 2, item)
        self.assertEqual(re.findall("^#+ .*$", page.split("\n---\n")[1], re.MULTILINE), [
            "## 更新内容", "### 全平台", "### 桌面版", "### Linux", "## 下载",
            "### 全平台", "#### 修复", "### 桌面版", "#### 新增", "#### 修复", "### macOS", "#### 修复"])
        platforms = json.loads(self.output(*notes, options=["--json"]))["platforms"]
        added = {"type": "added", "items": ["B"]}
        for platform, summary, changes in (
                ("android", ["S1"], [{"type": "fixed", "items": ["A"]}]),
                ("windows", ["S1", "S2"], [added, {"type": "fixed", "items": ["A", "C"]}]),
                ("macos", ["S1", "S2"], [added, {"type": "fixed", "items": ["A", "C", "D"]}]),
                ("linux", ["S1", "S2", "S3"], [added, {"type": "fixed", "items": ["A", "C"]}])):
            self.assertEqual(platforms[platform]["zh"], {"summary": summary, "changes": changes}, platform)

    def test_shared_notes_count_for_every_platform(self):
        shared = "### All platforms\n- A\n- B\n#### Fixed\n- C\n"
        self.assertIn("Linux in CHANGELOG.md, found 4", self.rejected(shared + "### Linux\n- D\n- E"))
        for again, wider in ((f"{shared}### Linux\n#### Fixed\n- **C**", "All platforms"),
                             (f"{shared}### Desktop\n#### Fixed\n- C", "All platforms"),
                             (f"{shared}### Desktop\n#### Fixed\n- D\n### Linux\n#### Added\n- D", "Desktop")):
            self.assertIn(f"Already under {wider}, so not again", self.rejected(again))
        for empty in ("Desktop", "Linux"):
            self.assertIn(f"Nothing under {empty}", self.rejected(f"{shared}### {empty}"))
        self.assertIn("Unexpected platform", self.rejected(shared + shared))
        self.assertIn("Android in CHANGELOG.md, found 0", self.rejected(
            "### All platforms\n#### Fixed\n- A\n### Desktop\n- B"))

    def test_every_installer_is_linked_and_listed(self):
        tag = "v1.2.3-rc.5"
        page = self.output(version=tag[1:])
        data = json.loads(self.output(version=tag[1:], options=["--json"]))
        listed = [file["name"] for platform in data["platforms"].values() for file in platform["files"]]
        expected = [f"moke-terminal-{tag}{name}" for name in (
            ".apk", "-windows-x64-setup.exe", "-windows-arm64-setup.exe", "-macos-arm64.dmg",
            "-linux-x64.deb", "-linux-arm64.deb", "-linux-x64.rpm", "-linux-arm64.rpm")]
        self.assertEqual(sorted(listed), sorted(expected))
        for name in expected:
            self.assertEqual(page.count(f"]({REPOSITORY}/releases/download/{tag}/{name})"), 2, name)

    def test_notes_fit_the_client_download_limit(self):
        body = "\n### Linux\n- A\n#### {}" + ("\n- " + "字" * 500) * 45
        notes = EN + body.format("Added"), ZH + body.format("新增")
        self.assertIn("128 KiB", self.rejected(*notes, options=["--json"]))

    def test_the_version_is_dated_and_linked(self):
        for date in ("", " - 2027-1-10", " - 2027-02-30", " - soon"):
            with self.subTest(date=date):
                self.assertIn("release date", self.rejected(date=date))
        self.assertIn("link", self.rejected(link=f"{REPOSITORY}/releases/tag/v1.2.2"))

    def test_types_are_known_and_in_order(self):
        def notes(*types):
            return "### Android\n- A" + "".join(f"\n#### {title}\n- B" for title in types)
        order = ("Added", "Changed", "Deprecated", "Removed", "Fixed", "Security", "Known issues")
        self.output(notes(*order), notes("新增", "变更", "弃用", "移除", "修复", "安全", "已知问题"))
        self.assertIn("'Supported'", self.rejected(notes("Supported"), notes("新增")))
        self.assertIn("'Fixed'", self.rejected(notes("Added"), notes("Fixed")))
        self.assertIn("order", self.rejected(notes("Fixed", "Added"), notes("修复", "新增")))
        self.assertIn("order", self.rejected(notes("Fixed", "Fixed"), notes("修复", "修复")))
        self.assertIn("differ between languages", self.rejected(notes("Added"), notes("修复")))

    def test_the_changelog_is_complete(self):
        self.assertIn("Empty changelog", self.rejected("### Android\n- A", "### Android\n- 甲"))
        self.assertIn("Empty group", self.rejected("### Android\n- A\n#### Fixed", "### Android\n- 甲\n#### 修复"))

    def test_logs_are_read_only_from_the_requested_commit(self):
        with tempfile.TemporaryDirectory() as directory:
            def git(*args):
                return subprocess.check_output(["git", *args], cwd=directory, encoding="utf-8").strip()

            def metadata(*args):
                return subprocess.run([sys.executable, "-I", str(SCRIPT), *args], cwd=directory,
                                      capture_output=True, encoding="utf-8")

            git("init", "-q")
            for name, content in [("CHANGELOG.md", "Unreleased"), ("CHANGELOG.zh-CN.md", "未发布")]:
                text = fixture(name)
                (Path(directory) / name).write_text(f"## {content}\n\n" + text, encoding="utf-8")
            git("add", ".")
            git("-c", "user.name=Test", "-c", "user.email=test@example.org", "-c", "commit.gpgsign=false",
                "commit", "-qm", "Notes")
            source = git("rev-parse", "HEAD")
            tag = "v1.2.0-rc.2"
            page = metadata(tag)
            self.assertEqual(page.returncode, 0, page.stderr)
            self.assertEqual(metadata("--latest").stdout, page.stdout)
            (Path(directory) / "CHANGELOG.md").write_text("## Unreleased\n")
            self.assertNotEqual(metadata(tag).returncode, 0)
            self.assertNotEqual(metadata("--latest").returncode, 0)
            self.assertEqual(metadata("--source", source, tag).stdout, page.stdout)
            self.assertEqual(metadata("--source", source, "--json", tag).stdout,
                             (SAMPLE / "release-notes.json").read_text(encoding="utf-8"))
            self.assertNotEqual(metadata("--source", source, "v1.2.0").returncode, 0)
            self.assertNotEqual(metadata("--source", "HEAD", tag).returncode, 0)

    def test_languages_must_match(self):
        self.assertIn("differ between languages", self.rejected(zh=ZH + "\n- 多一条"))
        self.assertIn("differ between languages", self.rejected(zh=ZH.replace("- 细节", "- 细节\n- 多一条")))

    def test_the_summary_is_limited(self):
        self.assertIn("found 0", self.rejected("### Android\n#### Fixed\n- A"))
        self.assertIn("found 4", self.rejected("### Android\n- A\n- B\n- C\n- D\n#### Fixed\n- E"))

    def test_the_apps_can_show_every_item(self):
        def notes(items, item="B"):
            return [f"### Android\n- A\n#### {title}" + f"\n- {item}" * items for title in ("Fixed", "修复")]
        self.output(*notes(200))
        self.assertIn("More than 200", self.rejected(*notes(201)))
        # Marks do not count, as the apps do not get them.
        self.output(*notes(1, f"**{'字' * 1000}**"))
        self.assertIn("Too long", self.rejected(*notes(1, "字" * 1001)))
        self.output(*notes(1, "“a” 中文 \U0001f469\u200d\U0001f4bb →"))
        for mark in "\t\x1b\x7f\u061c\u200e\u202e\u2066":
            with self.subTest(mark=mark):
                self.assertIn("Not plain text", self.rejected(*notes(1, f"a{mark}b")))

    def test_no_other_heading_ends_the_notes(self):
        notes = [f"{body}\n## Linux\n- A\n#### {title}\n- B" for body, title in ((EN, "Added"), (ZH, "新增"))]
        self.assertIn("'## Linux' (CHANGELOG.md:19)", self.rejected(*notes))
        for line in ("  ## [1.1.0]", "##[1.1.0]", "## [1.1]", "## 1.1.0", "## [1.1.0] (2026-01-01)"):
            with self.subTest(line=line):
                self.assertIn(repr(line), self.rejected(f"{EN}\n{line}", f"{ZH}\n{line}"))

    def test_only_versions_that_every_platform_can_package(self):
        for version in ("1.2.3", "0.10.0", "1.2.3-rc.1", "1.2.3-rc.12"):
            self.output(version=version)
        for version in ("1.2", "01.2.3", "1.2.3-beta.1", "1.2.3-rc", "1.2.3-rc.0", "1.2.3-rc.01", "1.2.3-rc.1.2"):
            with self.subTest(version=version):
                self.assertIn("Expected a tag", self.rejected(version=version))

    def test_the_version_code_grows_across_release_boundaries(self):
        self.assertEqual(build(None), ("0.0.0-dev", 1))
        self.assertEqual(build("v" + DEVELOPMENT), build(None))
        cases = {"v0.3.1-rc.7": 30107, "v0.3.1-rc.8": 30108, "v0.3.1-rc.98": 30198, "v0.3.1": 30199,
                 "v0.3.2-rc.1": 30201, "v0.3.99": 39999, "v0.4.0-rc.1": 40001, "v0.99.99": 999999,
                 "v1.0.0-rc.1": 1000001, "v2099.99.99": 2099999999}
        previous = ["v0.3.0"]
        for tag, code in cases.items():
            self.assertEqual(build(tag), (tag[1:], code))
            self.assertEqual(newer(tag, previous), code)
            previous.append(tag)
        for tag in ("v0.0.0-dev", "v1.2.3-rc.99", "v1.2.3-rc.100", "v2100.0.0-rc.1", "v0.100.0", "v1.2.100"):
            with self.subTest(tag=tag), self.assertRaises(SystemExit):
                release_code(tag)
        for tag, published in [("v0.0.1-rc.1", ["v0.0.0"]), ("v1.0.0", []), ("v1.0.0", ["bad"]),
                               ("v1.0.0", ["v1.0.0"]), ("v1.0.0-rc.2", ["v1.0.0", "v1.0.0-rc.1"])]:
            with self.subTest(tag=tag), self.assertRaises(SystemExit):
                newer(tag, published)

    def test_a_later_preview_does_not_block_a_stable_release_or_its_next_preview(self):
        published = ["v0.3.1-rc.8", "v0.3.2-rc.1", "v0.3.0"]
        self.assertEqual(newer("v0.3.1", published), 30199)
        self.assertEqual(newer("v0.3.1-rc.9", published), 30109)
        for tag in ("v0.3.1-rc.8", "v0.3.1-rc.7", "v0.3.0-rc.9"):
            with self.subTest(tag=tag), self.assertRaises(SystemExit):
                newer(tag, published)
        published.append("v0.3.1")
        for tag in ("v0.3.1-rc.9", "v0.3.1", "v0.3.0", "v0.2.99"):
            with self.subTest(tag=tag), self.assertRaises(SystemExit):
                newer(tag, published)

    def test_build_files_cannot_pin_a_release(self):
        check_build_files(ROOT)
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            gradle, project = Path("app/build.gradle.kts"), Path("windows/app/MokeTerminal.csproj")
            for name in (gradle, project):
                (root / name).parent.mkdir(parents=True)
                (root / name).write_bytes((ROOT / name).read_bytes())
            for name, pattern, replacement in [(gradle, "versionCode = .*", "versionCode = 100"),
                                               (gradle, "versionName = .*", 'versionName = "1.0.0"'),
                                               (project, "<Version>.*</Version>", "<Version>1.0.0</Version>"),
                                               (project, "</Version>", "</Version><Version>1.0.0</Version>")]:
                original = (root / name).read_text()
                (root / name).write_text(re.sub(pattern, replacement, original))
                with self.subTest(field=pattern), self.assertRaises(SystemExit):
                    check_build_files(root)
                (root / name).write_text(original)

    def test_nothing_out_of_place(self):
        for line in ("Summary.", "- - -", "* B", "  continued", "### Other", "- "):
            with self.subTest(line=line):
                self.assertIn(repr(line), self.rejected(f"### Android\n- A\n{line}\n#### Fixed\n- B"))


if __name__ == "__main__":
    unittest.main()
