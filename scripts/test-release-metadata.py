#!/usr/bin/env python3
"""Run release-metadata.py against small sample projects."""
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().with_name("release-metadata.py")
EN = "### Android\n\n- First\n- Second\n\n#### Fixed\n- Detail\n\n### Windows\n\n- Preview"
ZH = "### Android\n\n- 第一\n- 第二\n\n#### 修复\n- 细节\n\n### Windows\n\n- 预览"


def run(en=EN, zh=ZH, version="1.2.3", options=(), windows_version=None):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        (root / "app").mkdir()
        (root / "app/build.gradle.kts").write_text(f'    versionName = "{version}"\n', encoding="utf-8")
        (root / "windows/app").mkdir(parents=True)
        (root / "windows/app/MokeTerminal.csproj").write_text(
            f"<Project><PropertyGroup><Version>{windows_version or version}</Version></PropertyGroup></Project>",
            encoding="utf-8")
        for name, body in (("CHANGELOG.md", en), ("CHANGELOG.zh-CN.md", zh)):
            (root / name).write_text(
                f"# Changelog\n\n## [{version}]\n\n{body}\n\n## [1.0.0]\n\n- Older\n", encoding="utf-8")
        return subprocess.run([sys.executable, "-I", str(SCRIPT), *options, f"v{version}"], cwd=root,
                              capture_output=True, encoding="utf-8")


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
        base = "https://github.com/briqt/moke-terminal/releases/download/v1.2.3/moke-terminal-v1.2.3"
        self.assertEqual(self.output(), (
            "- First / 第一\n- Second / 第二\n- Windows: Preview / 预览\n\n"
            "| Platform / 平台 | Download / 下载 |\n|---|---|\n"
            f"| Android 11 or later / Android 11 及以上 | [Download APK / 下载 APK]({base}.apk) |\n"
            "| Windows 10 2004 or later, x64 / Windows 10 2004 及以上，x64 | "
            f"[Download installer / 下载安装程序]({base}-windows-x64-setup.exe) |\n\n"
            f"<details><summary>Full release notes</summary>\n\n{EN}\n\n</details>\n\n"
            f"<details><summary>完整更新说明</summary>\n\n{ZH}\n\n</details>\n"))

    def test_json_is_split_by_platform_and_language(self):
        self.assertEqual(json.loads(self.output(options=["--json"])), {"version": "1.2.3", "platforms": {
            "android": {
                "en": {"highlights": ["First", "Second"], "sections": [{"title": "Fixed", "items": ["Detail"]}]},
                "zh": {"highlights": ["第一", "第二"], "sections": [{"title": "修复", "items": ["细节"]}]}},
            "windows": {"en": {"highlights": ["Preview"], "sections": []},
                        "zh": {"highlights": ["预览"], "sections": []}}}})

    def test_a_platform_without_changes_is_left_out(self):
        page = self.output("### Android\n- A", "### Android\n- 甲", "1.2.3-rc.4")
        self.assertNotIn("Windows", page)
        self.assertIn("/download/v1.2.3-rc.4/moke-terminal-v1.2.3-rc.4.apk)", page)

    def test_windows_version_includes_prerelease(self):
        for options in ((), ("--json",)):
            self.assertIn("Windows Version", self.rejected(
                version="1.2.3-rc.4", windows_version="1.2.3", options=options))

    def test_languages_must_match(self):
        self.assertIn("differ between languages", self.rejected(zh=ZH + "\n- 多一条"))
        self.assertIn("differ between languages", self.rejected(zh=ZH.replace("- 细节", "- 细节\n- 多一条")))

    def test_highlights_are_limited(self):
        self.assertIn("found 0", self.rejected("### Android\n#### Fixed\n- A"))
        self.assertIn("found 4", self.rejected("### Android\n- A\n- B\n- C\n- D"))

    def test_nothing_out_of_place(self):
        for line in ("Summary.", "- - -", "* B", "  continued", "### Linux", "- "):
            with self.subTest(line=line):
                self.assertIn(repr(line), self.rejected(f"### Android\n- A\n{line}\n#### Fixed\n- B"))


if __name__ == "__main__":
    unittest.main()
