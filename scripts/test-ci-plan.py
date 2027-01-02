#!/usr/bin/env python3
"""Exercise selection and the release gate without a token or network access."""
from contextlib import chdir, redirect_stderr, redirect_stdout
from copy import deepcopy
import importlib.util
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

SPEC = importlib.util.spec_from_file_location("ci_plan", Path(__file__).with_name("ci-plan.py"))
ci = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(ci)

REPO = {"full_name": "test/repository", "id": 42}
MERGE = "1" * 40
DIST = "2" * 64
PARENT_DIGEST = "3" * 64
SUCCESS = {"status": "completed", "conclusion": "success"}
KOTLIN = "app/src/main/Test.kt"
WINDOW = "windows/app/Window.cs"
SHARED = "core/crates/moke-kernel/src/lib.rs"


def page(key, items):
    return {"total_count": len(items), key: items}


class Saved(ci.Evidence):
    """Use the same workflow, job, commit and artifact responses as CI."""
    def __init__(self, base, head, selected):
        super().__init__(REPO["full_name"], REPO["id"])
        self.responses = {f"git/commits/{MERGE}": {
            "sha": MERGE, "parents": [{"sha": base}, {"sha": head}], "tree": {"sha": ci.oid(f"{head}^{{tree}}")}}}
        self.merge = self.responses[f"git/commits/{MERGE}"]
        self.pr, self.jobs, self.pr_artifacts = self.add(7, "pull_request", head, selected)
        self.main_run, self.parent_jobs, self.parent_artifacts = self.add(6, "push", base, ci.MAIN)

    def add(self, number, event, sha, selected):
        is_pr = event == "pull_request"
        run = dict(SUCCESS, event=event, id=number, run_attempt=1, run_number=number, head_sha=sha,
                   repository=REPO.copy(), head_repository=REPO.copy(), path=ci.WORKFLOW,
                   head_branch="feature" if is_pr else "main")
        path = f"actions/workflows/ci.yml/runs?event={event}&head_sha={sha}&per_page=100"
        self.responses[path if is_pr else path + "&branch=main"] = page("workflow_runs", [run])
        validation = "Check CI selection and release tools" if selected else "Check release notes and versions"
        steps = [dict(SUCCESS, name=name) for name in ["Plan checks", f"Verified merge {MERGE}", validation]]
        jobs = [dict(SUCCESS, name="plan", steps=steps, run_id=number, run_attempt=1, head_sha=sha)]
        for name in sorted(ci.MAIN):
            jobs.append(dict(SUCCESS, run_id=number, run_attempt=1, head_sha=sha, name=name,
                             conclusion="success" if name in selected else "skipped"))
        self.responses[f"actions/runs/{number}/attempts/1/jobs?per_page=100"] = page("jobs", jobs)
        owner = dict(id=number, head_sha=sha, repository_id=42, head_repository_id=42)
        artifacts = [dict(workflow_run=owner, expired=False, size_in_bytes=12, id=i, name=name) for i, name in
                     enumerate([f"distribution-1-{DIST if is_pr else PARENT_DIGEST}", "macos-arm64"], 8)]
        self.responses[f"actions/runs/{number}/artifacts?per_page=100"] = page("artifacts", artifacts)
        return run, jobs, artifacts

    def api(self, path):
        return self.responses[path]


class PlanTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        directory = tempfile.TemporaryDirectory()
        cls.addClassCleanup(directory.cleanup)
        cls.enterClassContext(chdir(directory.name))
        ci.git("init", "-q", "-b", "main")
        cls.files = {
            ci.WORKFLOW: "name: CI\n",
            "scripts/version.py": "# Resolve a tag\n",
            "scripts/vt/native.py": "# Engine builder\n",
            KOTLIN: "class Test\n", WINDOW: "class Window {}\n", SHARED: "fn test() {}\n",
            ci.GRADLE: '        versionCode = 1\n        versionName = "1.0.0"\n',
            ci.PROJECT: '    <Version>1.0.0</Version>\n',
            "CHANGELOG.md": "# Release notes\n", "CHANGELOG.zh-CN.md": "# 更新日志\n",
        }
        cls.base = cls.commit(cls.files)
        cls.notes = {"CHANGELOG.md": "# New\n", "CHANGELOG.zh-CN.md": "# 更新\n"}

    @staticmethod
    def commit(changes):
        for name, data in changes.items():
            path = Path(name)
            if data is None:
                path.unlink()
            else:
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(data, encoding="utf-8")
        ci.git("add", "-A")
        ci.git("-c", "user.name=Test", "-c", "user.email=test@example.org", "-c", "commit.gpgsign=false",
               "commit", "-qm", "Test")
        return ci.oid("HEAD")

    def revision(self, changes, expected):
        ci.git("reset", "--hard", self.base)
        self.head = self.commit(changes)
        self.assertEqual(ci.selected(self.base, self.head), expected)
        self.saved = Saved(self.base, self.head, expected or set())

    def push(self, saved=None):
        with redirect_stderr(io.StringIO()):
            return ci.plan("push", self.base, self.head, saved or self.saved)

    def test_platforms_and_shared_crates(self):
        for path, group in [
                (KOTLIN, ci.ANDROID), ("terminal-view/src/View.kt", ci.ANDROID),
                ("app/src/main/assets/viewer/viewer.css", ci.ANDROID | ci.MAC),
                (WINDOW, ci.WINDOWS), ("macos/Sources/App.swift", ci.MAC), ("linux/src/app.rs", ci.LINUX),
                (SHARED, ci.PR),
                *[(f"core/crates/moke-{name}/src/lib.rs", ci.DESKTOP) for name in ("desktop", "pty", "app")],
                *[(f"core/crates/moke-{name}/src/lib.rs", ci.ANDROID) for name in ("ffi", "bindgen")]]:
            with self.subTest(path=path):
                selected = group | ci.COMMON
                self.revision({path: "changed"}, selected)
                self.assertEqual(set(ci.plan("pull_request", self.base, self.head, None)["skip"]), ci.PR - selected)
                result = self.push()
                work = ({"macos-15"} if group & ci.MAC else set()) | ({"reproducible"} if group & ci.ANDROID else set())
                self.assertEqual(result["sources"].keys(), ci.MAIN - work)
                for name, source in result["sources"].items():
                    self.assertEqual(source, self.saved.link(self.saved.pr if name in selected else self.saved.main_run))
                self.assertEqual(result["expected"], DIST if group & ci.ANDROID else PARENT_DIGEST)
                if group & ci.MAC:
                    self.assertEqual((result["package"], result["pr"]), (9, 7))

    def test_changelogs(self):
        for changes in [self.notes, {"CHANGELOG.md": "# New\n"}]:
            with self.subTest(files=changes.keys()):
                self.revision(changes, set())
                self.assertEqual(set(ci.plan("pull_request", self.base, self.head, None)["skip"]), ci.PR)
                result = self.push()
                self.assertTrue(result["notes"])
                self.assertEqual(result["sources"], dict.fromkeys(ci.MAIN, self.saved.link(self.saved.main_run)))
                self.assertEqual(result["expected"], PARENT_DIGEST)

    def test_documentation_is_ignored_in_the_build_diff(self):
        docs = {name: "text" for name in (
            "README.md", "CONTRIBUTING.zh-CN.md", "SECURITY.md", "docs/images/app.png",
            "core/crates/moke-domain/tests/fixtures/README.md", "windows/README.en.md",
            "linux/CONTRIBUTING.md", "terminal-view/SECURITY.md", "macos/docs/setup.md")}
        self.revision(docs, set())
        self.assertEqual(set(ci.plan("pull_request", self.base, self.head, None)["skip"]), ci.PR)
        self.assertEqual(self.push()["sources"], dict.fromkeys(ci.MAIN, self.saved.link(self.saved.main_run)))
        self.revision({**docs, **self.notes}, set())
        self.revision({**docs, WINDOW: "changed"}, ci.WINDOWS | ci.COMMON)
        for path in ["LICENSE", "LICENSE.txt", "COPYRIGHT.md", "CHANGELOG.extra.md",
                     "docs/COPYRIGHT.md", "docs/Cargo.lock", "docs-old/help.md", "SECURITY.zh.md"]:
            with self.subTest(path=path):
                self.revision({**docs, path: "other"}, None)

    def test_move_into_or_out_of_docs_keeps_the_code_side(self):
        self.revision({WINDOW: None, "docs/Window.cs": self.files[WINDOW]}, ci.WINDOWS | ci.COMMON)
        before = self.head
        after = self.commit({"docs/Window.cs": None, "app/src/Window.cs": self.files[WINDOW]})
        self.assertEqual(ci.selected(before, after), ci.ANDROID | ci.COMMON)

    def test_build_file_changes_and_deleted_changelogs_need_full_checks(self):
        for path, value in [(ci.GRADLE, '        versionCode = 2\n        versionName = "1.0.1"\n'),
                            (ci.PROJECT, '    <Version>1.0.1</Version>\n'),
                            ("CHANGELOG.md", None)]:
            with self.subTest(path=path):
                self.revision({path: value}, None)
                self.assertEqual(ci.plan("pull_request", self.base, self.head, None), {})

    def test_shared_inputs_and_unknown_paths_run_everything(self):
        for path in ["app/src/main/res/font/font.ttf", "app/src/main/assets/notices/app.txt",
                     "app/src/test/resources/storage/sample.json", "core/Cargo.lock", "linux/Cargo.lock",
                     "windows/app/packages.lock.json", "windows/native/Cargo.lock", "app/gradle.lockfile",
                     "core/crates/unknown/src/lib.rs", ci.WORKFLOW, "scripts/build.sh", "CHANGELOG.bak"]:
            with self.subTest(path=path):
                self.revision({KOTLIN: "changed", path: "changed"}, None)
                self.assertEqual(ci.plan("pull_request", self.base, self.head, None), {})
                self.assertEqual(self.push(), {})

    def test_rename_includes_both_ends(self):
        self.revision({WINDOW: None, "linux/file.cs": self.files[WINDOW]}, ci.WINDOWS | ci.LINUX | ci.COMMON)

    def test_fast_forward_uses_the_entire_range(self):
        self.revision({KOTLIN: "first"}, ci.ANDROID | ci.COMMON)
        first = self.head
        self.commit({ci.WORKFLOW: "name: Temporary\n"})
        self.head = self.commit({ci.WORKFLOW: self.files[ci.WORKFLOW], WINDOW: "last"})
        selected = ci.ANDROID | ci.WINDOWS | ci.COMMON
        self.saved = Saved(self.base, self.head, selected)
        self.assertEqual(ci.selected(self.base, self.head), selected)
        self.assertEqual(self.push()["sources"].keys(), ci.MAIN - {"reproducible"})
        self.saved.merge["parents"][0]["sha"] = first
        self.assertEqual(self.push(), {})

    def test_divergent_history_cannot_be_reused(self):
        self.revision({WINDOW: "base branch"}, ci.WINDOWS | ci.COMMON)
        other = self.head
        self.revision({WINDOW: "other branch"}, ci.WINDOWS | ci.COMMON)
        self.saved = Saved(other, self.head, ci.WINDOWS | ci.COMMON)
        with redirect_stderr(io.StringIO()):
            self.assertEqual(ci.plan("push", other, self.head, self.saved), {})

    def test_release_uses_the_tag_for_code_and_the_main_tip_for_notes(self):
        self.revision(self.notes, set())
        ref = "refs/tags/v1.2.3"
        ci.git("update-ref", "refs/remotes/origin/main", self.head)
        ci.git("update-ref", ref, self.base)
        self.assertEqual(ci.release(self.saved, self.base, ref), f"digest={PARENT_DIGEST}\nsource={self.head}")
        with self.assertRaises(ValueError):
            ci.release(self.saved, self.head, ref)
        # Even complete CI evidence cannot authorize a commit removed from main.
        ci.git("update-ref", ref, self.head)
        ci.git("update-ref", "refs/remotes/origin/main", self.base)
        saved = Saved(self.head, self.base, set())
        with self.assertRaises(SystemExit):
            ci.release(saved, self.head, ref)

    def test_release_rejects_an_intermediate_commit_and_suggests_a_verified_tip(self):
        self.revision({WINDOW: "first"}, ci.WINDOWS | ci.COMMON)
        tip = self.commit({WINDOW: "last"})
        saved = Saved(tip, self.head, ci.WINDOWS | ci.COMMON)
        ref = "refs/tags/v1.2.3"
        ci.git("update-ref", ref, self.head)
        ci.git("update-ref", "refs/remotes/origin/main", tip)
        recent = "actions/workflows/ci.yml/runs?branch=main&event=push&status=success&per_page=100"
        saved.responses[recent] = page("workflow_runs", [saved.main_run])
        query = next(k for k in saved.responses if "event=push" in k and tip in k)
        for response in [page("workflow_runs", []), saved.responses[query]]:
            # An empty result or a server that ignores the SHA filter must fail.
            saved.responses[query.replace(tip, self.head)] = response
            with self.assertRaisesRegex(SystemExit, f"Latest verified main commit: {tip}"):
                ci.release(saved, self.head, ref)
        saved.parent_artifacts[0]["expired"] = True
        with self.assertRaisesRegex(SystemExit, "No recent release"):
            ci.release(saved, self.head, ref)

    def test_failed_or_incomplete_pr_never_grants_partial_credit(self):
        self.revision({SHARED: "changed"}, ci.PR)
        for change in [
            lambda s: s.pr.update(event="push"), lambda s: s.pr.update(path="ci.yml"),
            lambda s: s.pr.update(head_sha=self.base), lambda s: s.pr.update(conclusion="failure"),
            lambda s: s.pr["head_repository"].update(id=777), lambda s: s.pr["repository"].update(full_name="fork/repo"),
            lambda s: s.merge["parents"][0].update(sha=MERGE), lambda s: s.merge["parents"][1].update(sha=MERGE),
            lambda s: s.merge["tree"].update(sha=MERGE), lambda s: s.jobs[0]["steps"].pop(),
            lambda s: s.jobs[0]["steps"][1].update(conclusion="skipped"),
            lambda s: s.jobs[1].update(run_id=8), lambda s: s.jobs[1].update(run_attempt=2),
            lambda s: s.jobs[1].update(head_sha=self.base), lambda s: s.jobs[1].update(conclusion="failure"),
            lambda s: s.jobs[1].update(conclusion="skipped"), lambda s: s.jobs[1].update(name="other"),
            lambda s: s.jobs[1].update(name="core"), lambda s: s.jobs.pop(),
            lambda s: s.pr_artifacts[0].update(name="distribution-1-bad"), lambda s: s.pr_artifacts[1].update(expired=True),
            lambda s: s.pr_artifacts[0]["workflow_run"].update(head_repository_id=2), lambda s: s.responses.clear(),
        ]:
            with self.subTest(line=change.__code__.co_firstlineno):
                saved = deepcopy(self.saved)
                change(saved)
                self.assertEqual(self.push(saved), {})

    def test_parent_and_release_require_successful_main_and_digest(self):
        self.revision(self.notes, set())
        for change in [lambda s: s.main_run.update(head_branch="feature"),
                       lambda s: s.parent_jobs[-1].update(name="unrelated"),
                       lambda s: s.main_run.update(event="pull_request"), lambda s: s.main_run.update(status="queued"),
                       lambda s: s.parent_artifacts[0].update(expired=True), lambda s: s.parent_jobs.pop(),
                       *[lambda s, name=name: next(j for j in s.parent_jobs if j["name"] == name)
                         .update(conclusion="skipped") for name in ci.MAIN]]:
            saved = deepcopy(self.saved)
            change(saved)
            self.assertEqual(self.push(saved), {"notes": True})
            with self.assertRaises(ValueError):
                saved.main(self.base)

    def test_run_identity_must_match_even_when_its_artifacts_do(self):
        self.revision(self.notes, set())
        self.saved.main_run["head_sha"] = self.head
        for item in self.saved.parent_artifacts:
            item["workflow_run"]["head_sha"] = self.head
        with self.assertRaises(ValueError):
            self.saved.main(self.base)

    def test_later_failed_run_shadows_success(self):
        self.revision({KOTLIN: "changed"}, ci.ANDROID | ci.COMMON)
        query = next(k for k in self.saved.responses if "event=pull_request" in k)
        later = dict(self.saved.pr, run_number=8, conclusion="failure")
        self.saved.responses[query] = page("workflow_runs", [later, self.saved.pr])
        self.assertEqual(self.push(), {})

    def test_partial_rerun_uses_the_digest_left_by_the_successful_build(self):
        # Main run 53134319310, reduced to the fields used by the gate.
        # Only windows-x64 ran again. The API reports attempt 2 for all 15 jobs.
        sha = "492f1dacb2648bd02511b4ece6422f58f26b42db"
        digest = "96e90287ccaf0feb68486ee0b8bf39dd3ce9c1d59f31e4b32d0cbf1d3a42d746"
        saved = Saved(sha, self.base, set())
        run, jobs, artifacts = saved.add(53134319310, "push", sha, ci.MAIN)
        run.update(run_number=1413, run_attempt=2)
        for job in jobs:
            job["run_attempt"] = 2
        saved.responses["actions/runs/53134319310/attempts/2/jobs?per_page=100"] = page("jobs", jobs)
        artifacts[0].update(name=f"distribution-1-{digest}", size_in_bytes=200)
        self.assertEqual(saved.main(sha), (run, digest))
        # A failed job in the current attempt cannot be excused by the old digest.
        next(j for j in jobs if j["name"] == "windows-x64")["conclusion"] = "failure"
        with self.assertRaises(ValueError):
            saved.main(sha)

    def test_all_eligible_distribution_digests_must_agree(self):
        saved = Saved(self.base, self.base, set())
        run, artifact = saved.main_run, saved.parent_artifacts[0]
        run["run_attempt"] = 2

        def digest(*names):
            saved.responses["actions/runs/6/artifacts?per_page=100"] = page("artifacts", [
                dict(artifact, id=i, name=f"distribution-{name}") for i, name in enumerate(names, 1)])
            return saved.digest(run)

        old, current = f"1-{DIST}", f"2-{DIST}"
        self.assertEqual(digest(old, current), DIST)
        self.assertEqual(digest(current, f"3-{PARENT_DIGEST}"), DIST)
        # A conflicting digest from a failed attempt must block even a successful rebuild.
        for names in [(old, f"2-{PARENT_DIGEST}"), (f"3-{DIST}",), (f"0-{DIST}",), (f"-1-{DIST}",),
                      (f"01-{DIST}",), (f"x-{DIST}",), (old, "2-bad")]:
            with self.subTest(names=names), self.assertRaises(ValueError):
                digest(*names)

    def test_pull_request_uses_the_checked_out_merge_parents(self):
        # Run 53134352627: the event still named the previous main tip.
        base = "492f1dacb2648bd02511b4ece6422f58f26b42db"
        head = "ad679fb8a5ef73ea4d1a2bf985e2c4283b13f063"
        merge = "db3a2a1beb45c1c0cbbe0a3072aaaabeae05d52a"
        pr = {"base": {"ref": "main", "sha": "76008bc8615f7708fba36f5e14ad87ed3bf90091"},
              "head": {"sha": head}}
        with tempfile.TemporaryDirectory() as directory:
            event, output = (Path(directory) / name for name in ("event", "output"))
            env = dict(GITHUB_EVENT_NAME="pull_request", GITHUB_SHA=merge, GITHUB_WORKFLOW_SHA=merge,
                       GITHUB_REPOSITORY=REPO["full_name"], GITHUB_REPOSITORY_ID="42",
                       GITHUB_EVENT_PATH=str(event), GITHUB_OUTPUT=str(output))

            def selection(parents):
                event.write_text(json.dumps({"pull_request": pr}))
                output.write_text("")
                with (
                    patch.dict(ci.os.environ, env),
                    patch.object(ci.sys, "argv", ["ci-plan.py"]),
                    patch.object(ci, "oid", return_value=merge),
                    patch.object(ci, "git", return_value=" ".join(parents).encode()),
                    patch.object(ci, "selected", return_value=set()) as selected,
                    redirect_stderr(io.StringIO()), redirect_stdout(io.StringIO()),
                ):
                    ci.main()
                if output.read_text().strip():
                    selected.assert_called_once_with(base, merge)
                return output.read_text().splitlines()

            self.assertIn("skip=" + json.dumps(sorted(ci.PR)), selection([base, head]))
            self.assertEqual(selection([base, MERGE]), [""])
            self.assertEqual(selection([base, head, MERGE]), [""])
            pr["base"]["ref"] = "feature"
            self.assertEqual(selection([base, head]), [""])

    def test_windows_engine_requires_an_exact_successful_main_artifact(self):
        self.revision({WINDOW: "changed"}, ci.WINDOWS | ci.COMMON)
        name = ci.engine_outputs(self.saved, "x64", "push").removeprefix("name=")
        query = f"actions/artifacts?name={name}&per_page=100"
        engine = dict(self.saved.parent_artifacts[0], name=name, digest=f"sha256:{DIST}")
        engine["workflow_run"]["head_branch"] = "main"
        self.saved.responses[query] = page("artifacts", [engine])
        self.assertEqual(ci.engine_outputs(self.saved, "x64", "pull_request"), "run=6\nartifact=8")
        self.assertEqual(ci.engine_outputs(self.saved, "x64", "push"), f"name={name}")
        with redirect_stderr(io.StringIO()):
            for change in [
                lambda a, r: a.update(name=name + "-other"),
                lambda a, r: a.update(expired=True),
                lambda a, r: a.update(digest=None),
                lambda a, r: a["workflow_run"].update(head_branch="feature"),
                lambda a, r: a["workflow_run"].update(head_repository_id=123),
                lambda a, r: a["workflow_run"].update(id=8),
                lambda a, r: r.update(event="pull_request"),
                lambda a, r: r.update(path=".github/workflows/other.yml"),
                lambda a, r: r.update(conclusion="failure"),
            ]:
                saved = deepcopy(self.saved)
                change(saved.responses[query]["artifacts"][0], saved.main_run)
                self.assertEqual(ci.engine_outputs(saved, "x64", "pull_request"), f"name={name}")
            self.assertNotIn("artifact=", ci.engine_outputs(self.saved, "arm64", "pull_request"))
            self.commit({"scripts/vt/native.py": "# New builder\n"})
            self.assertNotIn("artifact=", ci.engine_outputs(self.saved, "x64", "pull_request"))

    def test_fallback_keeps_release_validation(self):
        self.revision(self.notes, set())
        self.saved.pr.update(conclusion="failure")
        self.assertEqual(self.push(), {"notes": True})


if __name__ == "__main__":
    unittest.main()
