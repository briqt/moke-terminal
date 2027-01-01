#!/usr/bin/env python3
"""Run release-assets.py on made-up packages, with the release notes that the kernel tests read and a made-up API."""
import argparse
import hashlib
import json
import os
import re
import runpy
import subprocess
import sys
import tempfile
import threading
import unittest
from unittest.mock import patch
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

SCRIPT = Path(__file__).resolve().with_name("release-assets.py")
SAMPLE = SCRIPT.parents[1] / "core/crates/moke-domain/tests/fixtures/update/release-notes.json"
TAG = "v1.2.0-rc.2"
COMMIT, OTHER = "a" * 40, "b" * 40
# As the release page links them.
PACKAGES = [f"moke-terminal-{TAG}{suffix}" for suffix in (
    ".apk", "-windows-x64-setup.exe", "-windows-arm64-setup.exe", "-macos-arm64.dmg",
    "-linux-x64.deb", "-linux-arm64.deb", "-linux-x64.rpm", "-linux-arm64.rpm")]


class Api(HTTPServer):
    """As much of the releases API as a release needs. It keeps every request that changes something."""

    def __init__(self):
        super().__init__(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.server_port}"
        self.releases, self.tags, self.changes, self.broken = {}, {TAG: ("commit", COMMIT)}, [], None

    def add(self, number, tag=TAG, draft=True, assets=()):
        self.releases[number] = {
            "id": number, "tag_name": tag, "draft": draft, "prerelease": True, "name": "", "body": "",
            "assets": list(assets), "upload_url": f"{self.url}/upload/{number}/assets{{?name,label}}"}

    def answer(self, method, path, query, body, kind):
        if self.broken and re.search(self.broken, path):
            return 502, {}
        if method != "GET":
            self.changes.append((method, path))
        if path == "/repos/o/r/releases" and method == "GET":
            return 200, list(self.releases.values()) if query["page"] == ["1"] else []
        if path == "/repos/o/r/releases":
            number = 100 + len(self.releases)
            self.add(number)
            self.releases[number] |= json.loads(body)
            return 201, self.releases[number]
        if match := re.fullmatch(r"/repos/o/r/git/ref/tags/(.+)", path):
            kind, sha = self.tags.get(match[1], (None, None))
            return (200, {"object": {"type": kind, "sha": sha}}) if kind else (404, {})
        if path == f"/repos/o/r/git/tags/{'c' * 40}":
            return 200, {"object": {"type": "commit", "sha": COMMIT}}
        if match := re.fullmatch(r"/repos/o/r/releases/assets/(\d+)", path):
            for release in self.releases.values():
                release["assets"] = [asset for asset in release["assets"] if asset["id"] != int(match[1])]
            return 204, None
        if match := re.fullmatch(r"/upload/(\d+)/assets", path):
            self.releases[int(match[1])]["assets"].append(asset(query["name"][0], body) | {"content_type": kind})
            return 201, {}
        if (match := re.fullmatch(r"/repos/o/r/releases/(\d+)", path)) and int(match[1]) in self.releases:
            release = self.releases[int(match[1])]
            if method == "PATCH":
                release |= json.loads(body)
            return 200, release
        return 404, {}


class Handler(BaseHTTPRequestHandler):
    def handle_request(self):
        url = urlsplit(self.path)
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        kind = self.headers.get("Content-Type")
        status, result = self.server.answer(self.command, url.path, parse_qs(url.query), body, kind)
        content = b"" if result is None else json.dumps(result).encode()
        self.send_response(status)
        self.send_header("Content-Length", str(len(content)))
        self.end_headers()
        self.wfile.write(content)

    do_GET = do_POST = do_PATCH = do_DELETE = handle_request

    def log_message(self, *_):
        pass


def asset(name, content, state="uploaded"):
    asset.last += 1
    return {"id": asset.last, "name": name, "state": state, "digest": f"sha256:{hashlib.sha256(content).hexdigest()}"}


asset.last = 0


class ReleaseAssetsTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        (self.root / "notes").mkdir()
        (self.root / "notes/release-notes.json").write_bytes(SAMPLE.read_bytes())
        (self.root / "page.md").write_text("## What's new\n\n更新\n", encoding="utf-8")
        for name in PACKAGES:
            # An artifact has the packages of one job.
            job = name.removeprefix(f"moke-terminal-{TAG}").split(".")[0].removesuffix("-setup").strip("-")
            job = self.root / "packages" / (job or "android")
            job.mkdir(parents=True, exist_ok=True)
            (job / name).write_text(f"content of {name}")
        self.dist = self.root / "dist"
        self.api = Api()
        self.addCleanup(self.api.server_close)
        self.addCleanup(self.api.shutdown)
        threading.Thread(target=self.api.serve_forever, args=(0.01,), daemon=True).start()

    def run_script(self, *arguments):
        environment = {"PATH": os.environ["PATH"], "GITHUB_API_URL": self.api.url, "GITHUB_REPOSITORY": "o/r",
                       "GH_TOKEN": "token", "NO_PROXY": "*"}
        return subprocess.run([sys.executable, "-I", str(SCRIPT), *map(str, arguments)],
                              cwd=self.root, capture_output=True, encoding="utf-8", env=environment)

    def collect(self, tag=TAG):
        return self.run_script("collect", "packages", "notes", "dist", tag)

    def upload(self):
        return self.run_script("upload", "dist", "page.md", TAG, COMMIT)

    def publish(self, number):
        return self.run_script("publish", number, "dist", "page.md", TAG, COMMIT)

    def uploaded(self):
        """Collect, upload, and return the ID of the draft."""
        self.assertEqual(self.collect().returncode, 0)
        result = self.upload()
        self.assertEqual(result.returncode, 0, result.stderr)
        return int(result.stdout)

    def package(self, name):
        return next(self.root.glob(f"packages/*/{name}"))

    def test_the_release_has_every_package_the_notes_and_the_sums(self):
        result = self.collect()
        self.assertEqual(result.returncode, 0, result.stderr)
        files = {path.name: path.read_bytes() for path in self.dist.iterdir()}
        self.assertEqual(sorted(files), sorted([*PACKAGES, "release-notes.json", "SHA256SUMS.txt", "update.json"]))
        self.assertEqual(files[PACKAGES[0]], f"content of {PACKAGES[0]}".encode())
        manifest = json.loads(files.pop("update.json"))
        self.assertEqual(manifest["version"], TAG[1:])
        self.assertEqual(sorted((f["name"], f["size"], f["sha256"]) for f in manifest["files"]),
                         sorted((name, len(body), hashlib.sha256(body).hexdigest()) for name, body in files.items()))
        sums = files.pop("SHA256SUMS.txt").decode()
        self.assertEqual(sorted(sums.splitlines()), sorted(
            f"{hashlib.sha256(content).hexdigest()}  {name}" for name, content in files.items()))

    def test_dist_must_still_match_the_manifest_before_upload(self):
        self.assertEqual(self.collect().returncode, 0)
        (self.dist / PACKAGES[0]).write_bytes(b"changed")
        self.assertIn("differ from the update manifest", self.upload().stderr)
        self.assertFalse(self.api.changes)

    def test_nothing_is_collected_unless_it_is_exactly_what_was_announced(self):
        name = PACKAGES[3]
        content = self.package(name).read_bytes()

        def link(path):
            target = self.package(PACKAGES[0])
            path.unlink()
            path.symlink_to(target)
        for change in (
            Path.unlink,
            lambda path: path.write_bytes(b""),
            link,
            lambda path: path.rename(path.with_name(name.replace("rc.2", "rc.1"))),
            lambda path: (path.parent / "other.dmg").write_bytes(b"more"),
            lambda path: (self.root / "packages" / name).write_bytes(content),
        ):
            path = self.package(name)
            before = {item: item.read_bytes() for item in self.root.glob("packages/**/*") if item.is_file()}
            change(path)
            self.assertNotEqual(self.collect().returncode, 0)
            self.assertFalse(self.dist.exists())
            for item in self.root.glob("packages/**/*"):
                if item.is_symlink() or item.is_file():
                    item.unlink()
            for item, saved in before.items():
                item.write_bytes(saved)
        self.assertEqual(self.collect().returncode, 0)

    def test_the_announcement_itself_is_complete(self):
        self.assertNotEqual(self.collect("v1.2.0").returncode, 0)
        notes = self.root / "notes/release-notes.json"
        whole = json.loads(notes.read_text(encoding="utf-8"))
        linux = whole["platforms"]["linux"]["files"]
        for files in (linux[:3], [*linux[:3], linux[0]], [*linux[:3], {**linux[3], "name": "moke-terminal.rpm"}]):
            notes.write_text(json.dumps(whole | {"platforms": whole["platforms"] | {"linux": {"files": files}}}))
            self.assertIn("Expected 8 packages", self.collect().stderr)
        self.assertFalse(self.dist.exists())

    def test_a_release_is_drafted_and_then_published_by_its_id(self):
        self.api.add(7, tag="v1.1.0", draft=False)
        self.api.tags[TAG] = ("tag", "c" * 40)
        number = self.uploaded()
        release = self.api.releases[number]
        self.assertTrue(release["draft"])
        self.assertEqual(release["target_commitish"], COMMIT)
        self.assertEqual(len(release["assets"]), 11)
        types = {Path(item["name"]).suffix: item["content_type"] for item in release["assets"]}
        generic = "application/octet-stream"
        self.assertEqual(types, {
            ".apk": "application/vnd.android.package-archive", ".json": "application/json", ".txt": "text/plain",
            ".exe": generic, ".dmg": generic, ".deb": generic, ".rpm": generic})
        result = self.publish(number)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((release["draft"], release["prerelease"], release["make_latest"]), (False, True, "false"))
        self.assertEqual(release["body"], "## What's new\n\n更新\n")
        self.assertEqual(self.api.changes[-1], ("PATCH", f"/repos/o/r/releases/{number}"))

    def test_a_stable_release_becomes_latest_after_a_higher_preview(self):
        stable = "v0.3.1"
        self.api.add(7, tag="v0.3.2-rc.1", draft=False)
        self.api.tags[stable] = ("commit", COMMIT)
        notes = self.root / "notes/release-notes.json"
        notes.write_text(notes.read_text().replace(TAG[1:], stable[1:]))
        for name in PACKAGES:
            path = self.package(name)
            path.rename(path.with_name(name.replace(TAG, stable)))
        self.assertEqual(self.collect(stable).returncode, 0)
        upload = self.run_script("upload", "dist", "page.md", stable, COMMIT)
        self.assertEqual(upload.returncode, 0, upload.stderr)
        number = int(upload.stdout)
        result = self.run_script("publish", number, "dist", "page.md", stable, COMMIT)
        self.assertEqual(result.returncode, 0, result.stderr)
        release = self.api.releases[number]
        self.assertEqual((release["draft"], release["prerelease"], release["make_latest"]), (False, False, "true"))

    def test_nothing_is_written_unless_the_state_is_known(self):
        self.assertEqual(self.collect().returncode, 0)

        def set_up(releases=(), tag=("commit", COMMIT), broken=None):
            self.api.releases = {}
            for number, options in enumerate(releases, 1):
                self.api.add(number, **options)
            self.api.tags = {TAG: tag} if tag else {}
            self.api.broken = broken
        for state, reason in (
            ({"releases": [{"draft": False}]}, "already published"),
            ({"releases": [{}, {"draft": False}]}, "already published"),
            ({"releases": [{"draft": None}]}, "already published"),
            ({"releases": [{}, {}]}, "More than one draft"),
            ({"releases": [{"assets": [asset("other.zip", b"x")]}]}, "Unexpected files"),
            ({"broken": "/releases$"}, "502"),
            ({"broken": "/git/"}, "502"),
            ({"tag": ("commit", OTHER)}, "no longer names"),
            ({"tag": ("tree", COMMIT)}, "no longer names"),
            ({"tag": None}, "404"),
        ):
            with self.subTest(state=state):
                set_up(**state)
                result = self.upload()
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(reason, result.stderr)
                self.assertEqual(self.api.changes, [])

    def test_a_run_that_stopped_half_way_goes_on_with_its_draft(self):
        self.assertEqual(self.collect().returncode, 0)
        good, broken, old = PACKAGES[:3]
        kept = asset(good, f"content of {good}".encode())
        self.api.add(5, assets=[kept, asset(broken, b"half", "starter"), asset(old, b"of another build")])
        self.assertEqual(self.uploaded_again(), 5)
        release = self.api.releases[5]
        self.assertIn(kept, release["assets"])
        self.assertEqual(sorted(item["name"] for item in release["assets"]),
                         sorted(path.name for path in self.dist.iterdir()))
        self.assertEqual(self.publish(5).returncode, 0)
        self.assertEqual(list(self.api.releases), [5])

    def uploaded_again(self):
        result = self.upload()
        self.assertEqual(result.returncode, 0, result.stderr)
        return int(result.stdout)

    def test_only_the_draft_that_was_compared_is_published(self):
        number = self.uploaded()
        draft = self.api.releases.pop(number)
        first, *others = draft["assets"]
        wrong = [{**draft, "assets": files} for files in (
            others, [*draft["assets"], first], [{**first, "name": "other"}, *others],
            [{**first, "state": "starter"}, *others], [{**first, "digest": f"sha256:{'0' * 64}"}, *others],
            [{**first, "digest": None}, *others])]
        wrong += [{**draft, "body": "Other"}, {**draft, "prerelease": False}, {**draft, "draft": False}]
        cases = [({number: release}, ("commit", COMMIT)) for release in wrong] + [
            ({}, ("commit", COMMIT)),
            ({number + 1: {**draft, "id": number + 1}}, ("commit", COMMIT)),
            ({number: draft, number + 1: {**draft, "id": number + 1}}, ("commit", COMMIT)),
            ({number: draft}, ("commit", OTHER)),
            ({number: draft}, None),
        ]
        for releases, tag in cases:
            with self.subTest(releases=list(releases), tag=tag):
                self.api.releases, self.api.tags, self.api.changes = dict(releases), {TAG: tag} if tag else {}, []
                self.assertNotEqual(self.publish(number).returncode, 0)
                self.assertEqual(self.api.changes, [])
        self.api.releases, self.api.tags = {number: draft}, {TAG: ("commit", COMMIT)}
        (self.dist / PACKAGES[0]).unlink()
        self.assertNotEqual(self.publish(number).returncode, 0)
        self.assertEqual(self.api.changes, [])

    def test_sign_only_a_complete_published_release_without_a_signature(self):
        signing = runpy.run_path(str(SCRIPT.with_name("sign-update.py")))
        self.assertEqual(self.collect().returncode, 0)
        manifest = (self.dist / "update.json").read_bytes()
        original = [{**asset(file.name, file.read_bytes()), "size": file.stat().st_size}
                    for file in self.dist.iterdir()]
        original_release = {"tag_name": TAG, "id": 7, "draft": False, "assets": original}
        writes, calls = [], []

        def request(path, *, content=None):
            if content is not None:
                writes.append((path, content))
                return asset("update.json.sig", content)
            if path == f"releases/tags/{TAG}":
                return release
            if path == f"git/ref/tags/{TAG}":
                return {"object": {"type": "commit", "sha": target}}
            self.fail(path)

        def publish(signer):
            signing["publish"](TAG, COMMIT, signer, request, lambda tag: manifest)

        target = COMMIT
        first, *others = original
        duplicate = asset("update.json.sig", b"other")
        for release in [{**original_release, "draft": True}, {**original_release, "tag_name": "v1.0.0"}] + [
            {**original_release, "assets": files} for files in [
                others, [*original, duplicate], [*original, first], [{**first, "size": 0}, *others],
                [{**first, "digest": "sha256:" + "0"*64}, *others], [{**first, "state": "starter"}, *others]]]:
            with self.assertRaises(ValueError):
                publish(calls.append)
        release = original_release.copy()
        with self.assertRaises(ValueError):
            signing["publish"](TAG, COMMIT, calls.append, request, lambda tag: manifest + b" ")
        target = OTHER
        with self.assertRaises(ValueError):
            publish(calls.append)
        self.assertFalse(calls)
        target = COMMIT

        def race(body):
            release["assets"] = [*original, duplicate]
            return b"0" * 128

        with self.assertRaises(ValueError):
            publish(race)
        self.assertFalse(writes)

        release = original_release
        options = argparse.Namespace(key=self.root / "test-key", public=self.root / "test-public",
                                     passfile=self.root / "test-pass", openssl="openssl")
        options.passfile.write_bytes(os.urandom(32).hex().encode())
        subprocess.run(["openssl", "genpkey", "-algorithm", "ED25519", "-aes-256-cbc",
                        "-pass", "file:" + str(options.passfile), "-out", options.key],
                       stdin=subprocess.DEVNULL, check=True, timeout=30)
        subprocess.run(["openssl", "pkey", "-in", options.key, "-passin", "file:" + str(options.passfile),
                        "-pubout", "-out", options.public], stdin=subprocess.DEVNULL, check=True, timeout=30)
        with self.assertRaisesRegex(ValueError, "not an embedded"):
            publish(lambda data: signing["sign"](data, options))
        self.assertFalse(writes)
        public = subprocess.check_output(["openssl", "pkey", "-pubin", "-in", options.public, "-outform", "DER"],
                                         stdin=subprocess.DEVNULL, timeout=30)
        with patch.dict(signing["sign"].__globals__, trusted_keys=lambda: {public[-32:]}):
            publish(lambda data: signing["sign"](data, options))
        self.assertEqual(len(writes), 1)
        self.assertEqual(writes[0][0], "releases/7/assets?name=update.json.sig")
        self.assertRegex(writes[0][1], b"^[0-9a-f]{128}$")


if __name__ == "__main__":
    unittest.main()
