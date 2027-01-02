#!/usr/bin/env python3
"""Select CI checks from Git objects and read-only workflow run metadata."""
import json
import os
from pathlib import Path
import re
import subprocess
import sys

WORKFLOW = ".github/workflows/ci.yml"
GRADLE = "app/build.gradle.kts"
PROJECT = "windows/app/MokeTerminal.csproj"
NOTES = {"CHANGELOG.md", "CHANGELOG.zh-CN.md"}
ANDROID = {"go", "viewer", "core", "android"}
WINDOWS = {"windows-x64", "windows-arm64", "windows-tests-x64", "windows-tests-arm64"}
MAC = {"macos-arm64"}
LINUX = {"linux-x64", "linux-arm64"}
DESKTOP = WINDOWS | MAC | LINUX
COMMON = {"core-check"}
PR = ANDROID | DESKTOP | COMMON
MAIN = PR | {"reproducible", "macos-15"}
SHA = r"[0-9a-f]{40}"
BUILD_FILES = {GRADLE, PROJECT}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def git(*args):
    return subprocess.check_output(["git", *args], timeout=30)


def oid(ref):
    return git("rev-parse", "--verify", ref).decode().strip()


def documentation(path):
    *folders, name = path.split("/")
    if name.startswith(("LICENSE", "CHANGELOG")) or name == "COPYRIGHT.md":
        return False
    return ("docs" in folders or name == "SECURITY.md"
            or re.fullmatch(r"(README|CONTRIBUTING).*\.md", name) is not None)


def selected(base, head):
    """Return None for unclassified changes. Include both ends of moves."""
    raw = git("diff", "--raw", "-z", "--no-renames", "--no-abbrev", base, head, "--")
    records = raw.decode().split("\0")
    require(records.pop() == "" and records and len(records) % 2 == 0, "Missing diff")
    paths = set()
    for info, path in zip(records[::2], records[1::2]):
        old, new, _, _, status = info[1:].split()
        if (old not in {"000000", "100644", "100755"} or new not in {"000000", "100644", "100755"}
                or (status == "M" and old != new) or status not in {"A", "M", "D"}):
            return None
        if path in NOTES and status != "M":
            return None
        name = path.rsplit("/", 1)[-1].lower()
        if (re.search(r"(^|[.-])lock(b|file)?([.-]|$)", name) or name.endswith(".sum")
                or name in {"package.resolved", "cargo.toml", "build.rs"}):
            return None
        if not documentation(path):
            paths.add(path)
    if paths <= NOTES:
        return set()

    jobs = COMMON.copy()
    for path in paths:
        if path.startswith(("app/src/main/res/font/", "app/src/main/assets/notices/",
                            "app/src/test/resources/", ".github/")) or path in BUILD_FILES:
            return None
        if path.startswith("app/src/main/assets/viewer/"):
            jobs |= ANDROID | MAC
        elif path.startswith(("app/", "terminal-view/", "core/crates/moke-ffi/", "core/crates/moke-bindgen/")):
            jobs |= ANDROID
        elif path.startswith("windows/"):
            jobs |= WINDOWS
        elif path.startswith("linux/"):
            jobs |= LINUX
        elif path.startswith("macos/"):
            jobs |= MAC
        elif path.startswith(("core/crates/moke-app/", "core/crates/moke-desktop/", "core/crates/moke-pty/")):
            jobs |= DESKTOP
        elif re.match(r"core/crates/moke-(domain|glyph|kernel|mosh|ssh|sync|telnet|text|vt)/", path):
            jobs |= PR
        else:
            return None
    return jobs


def success(item):
    return item["status"] == "completed" and item["conclusion"] == "success"


def collection(response, key):
    items = response[key]
    require(0 < len(items) == response["total_count"], f"Incomplete {key}")
    return items


class Evidence:
    def __init__(self, repo, repo_id):
        self.repo = repo
        self.repo_id = int(repo_id)

    def api(self, path):
        return json.loads(subprocess.check_output(
            ["gh", "api", f"repos/{self.repo}/{path}"], timeout=20))

    def run(self, event, sha, expected):
        query = f"event={event}&head_sha={sha}&per_page=100"
        if event == "push":
            query += "&branch=main"
        runs = self.api(f"actions/workflows/ci.yml/runs?{query}")
        # Only the latest run and its current attempt can certify jobs.
        run = max(collection(runs, "workflow_runs"), key=lambda r: int(r["run_number"]))
        require(run["event"] == event and run["path"] == WORKFLOW and run["head_sha"] == sha
                and (event != "push" or run["head_branch"] == "main") and success(run)
                and all(run[key]["full_name"] == self.repo and run[key]["id"] == self.repo_id
                        for key in ("repository", "head_repository")), "Unverified CI run")
        number, attempt = int(run["id"]), int(run["run_attempt"])
        require(number > 0 and attempt > 0, "Invalid attempt")
        jobs = self.api(f"actions/runs/{number}/attempts/{attempt}/jobs?per_page=100")
        passed = {}
        for job in collection(jobs, "jobs"):
            require(job["run_id"] == number and job["run_attempt"] == attempt
                    and job["head_sha"] == sha and job["status"] == "completed", "Wrong job identity")
            if event == "pull_request" and job["conclusion"] == "skipped" and job["name"] not in expected:
                continue
            require(success(job) and job["name"] not in passed, "Failed or duplicate job")
            passed[job["name"]] = job
        require(passed.keys() == expected | {"plan"}, "Unexpected or missing CI jobs")
        return run, passed

    def pull_request(self, base, head, expected):
        run, jobs = self.run("pull_request", head, expected)
        # The PR association can disappear on branch deletion. Resolve the
        # checkout recorded at execution time, never today's pull request ref.
        done = [step["name"] for step in jobs["plan"]["steps"] if success(step)]
        check = "Check CI selection and release tools" if expected else "Check release notes and versions"
        require("Plan checks" in done and check in done, "Missing planning or validation step")
        merge, = [name.removeprefix("Verified merge ") for name in done if name.startswith("Verified merge ")]
        require(re.fullmatch(SHA, merge), "Missing PR merge SHA")
        commit = self.api(f"git/commits/{merge}")
        require(commit["sha"] == merge and [p["sha"] for p in commit["parents"]] == [base, head]
                and commit["tree"]["sha"] == oid(f"{head}^{{tree}}"), "Different PR baseline or tree")
        return run

    def artifacts(self, run):
        items = self.api(f"actions/runs/{run['id']}/artifacts?per_page=100")
        for item in collection(items, "artifacts"):
            owner = item["workflow_run"]
            require(owner["id"] == run["id"] and owner["head_sha"] == run["head_sha"]
                    and owner["repository_id"] == owner["head_repository_id"] == self.repo_id,
                    "Wrong artifact origin")
            if item["expired"] is False and item["size_in_bytes"] > 0:
                yield item

    def digest(self, run):
        # A partial rerun keeps artifacts of jobs that did not run again.
        # Even a failed attempt can leave one. Never choose between conflicting builds.
        digests = set()
        for item in self.artifacts(run):
            if not item["name"].startswith("distribution-"):
                continue
            match = re.fullmatch(r"distribution-([1-9][0-9]*)-([0-9a-f]{64})", item["name"])
            require(match, "Invalid distribution artifact")
            if int(match[1]) <= run["run_attempt"]:
                digests.add(match[2])
        require(len(digests) == 1, "Missing or conflicting distribution digests")
        return digests.pop()

    def main(self, sha):
        run, _ = self.run("push", sha, MAIN)
        return run, self.digest(run)

    def latest_checked(self, source):
        """Suggest a verified alternative, never use its evidence for this release."""
        runs = self.api("actions/workflows/ci.yml/runs?branch=main&event=push&status=success&per_page=100")
        for run in runs["workflow_runs"]:
            sha = run["head_sha"]
            if not re.fullmatch(SHA, sha):
                continue
            try:
                git("merge-base", "--is-ancestor", sha, source)
                if not git("ls-tree", sha, "--", "scripts/version.py"):
                    continue
                self.main(sha)
                return sha
            except (ValueError, subprocess.CalledProcessError):
                continue
        return None

    def link(self, run):
        return f"https://github.com/{self.repo}/actions/runs/{run['id']}/attempts/{run['run_attempt']}"

    def windows_engine(self, name):
        # A PR can populate its own Actions cache. Only accept an immutable
        # artifact from a successful main build, never a branch cache hit.
        page = self.api(f"actions/artifacts?name={name}&per_page=100")
        for item in page["artifacts"]:
            owner = item["workflow_run"]
            if (item["name"] != name or item["expired"] is not False or item["size_in_bytes"] <= 0
                    or not re.fullmatch(r"sha256:[0-9a-f]{64}", item["digest"])
                    or owner["head_branch"] != "main" or owner["repository_id"] != self.repo_id
                    or owner["head_repository_id"] != self.repo_id or not re.fullmatch(SHA, owner["head_sha"])):
                continue
            run, _ = self.run("push", owner["head_sha"], MAIN)
            require(run["id"] == owner["id"] and run["run_attempt"] == 1 and int(item["id"]) > 0,
                    "Unverified engine artifact")
            return int(run["id"]), int(item["id"])
        return None


def engine_outputs(evidence, arch, event):
    require(arch in {"x64", "arm64"}, "Unexpected Windows architecture")
    name = f"windows-vt-v1-{arch}-{oid('HEAD:scripts/vt')}"
    if event == "pull_request":
        try:
            source = evidence.windows_engine(name)
            if source:
                run, artifact = source
                return f"run={run}\nartifact={artifact}"
        except Exception as error:
            print(f"Building the engine from source ({type(error).__name__})", file=sys.stderr)
    return f"name={name}"


def plan(event, base, head, evidence):
    """This boundary is also used to replay real revisions with saved API responses."""
    jobs = None
    try:
        require(re.fullmatch(SHA, base) and re.fullmatch(SHA, head), "Invalid revision")
        require(event in {"push", "pull_request"}, "Unexpected event")
        jobs = selected(base, head)
        if jobs is None:
            return {}
        result = {"notes": not jobs}
        if event == "pull_request":
            return {**result, "skip": sorted(PR - jobs), "merge": head}
        # Only the two endpoint trees are built. A reverted edit in an
        # intermediate commit cannot change either workflow or its inputs.
        git("merge-base", "--is-ancestor", base, head)
        require(oid(f"{base}:{WORKFLOW}") == oid(f"{head}:{WORKFLOW}"), "Workflow changed")
        pr = evidence.pull_request(base, head, jobs)
        work = set()
        if jobs & ANDROID:
            work.add("reproducible")
            result["expected"] = evidence.digest(pr)
        if jobs & MAC:
            work.add("macos-15")
            # Artifact names are scoped to a run, not an attempt.
            require(pr["run_attempt"] == 1, "Ambiguous package attempt")
            package, = [a for a in evidence.artifacts(pr) if a["name"] == "macos-arm64"]
            result["package"] = int(package["id"])
            require(result["package"] > 0, "Missing macOS package")
            result["pr"] = pr["id"]
        sources = {job: evidence.link(pr) for job in jobs}
        unchanged = MAIN - jobs - work
        if unchanged:
            parent, digest = evidence.main(base)
            sources.update({job: evidence.link(parent) for job in unchanged})
            if "reproducible" in unchanged:
                result["expected"] = digest
        return {**result, "sources": sources}
    except Exception as error:
        # No partial decisions or untrusted API response data in workflow commands.
        print(f"Full CI required ({type(error).__name__})", file=sys.stderr)
        return {"notes": True} if jobs == set() else {}


def release(evidence, head, ref):
    source = oid("refs/remotes/origin/main")
    require(ref.startswith("refs/tags/v") and oid(f"{ref}^{{commit}}") == head,
            "The tag no longer names the checked-out commit")
    try:
        git("merge-base", "--is-ancestor", head, source)
        run, digest = evidence.main(head)
    except Exception as error:
        try:
            latest = evidence.latest_checked(source)
        except Exception:
            latest = None
        hint = f"Latest verified main commit: {latest}" if latest else "No recent release commit could be verified"
        sys.exit(f"Cannot verify complete main CI for {head} ({type(error).__name__}). {hint}")
    print(f"Main CI passed at {evidence.link(run)}. Reading changelogs at {source}.")
    return f"digest={digest}\nsource={source}"


def main():
    env = os.environ
    evidence = Evidence(env["GITHUB_REPOSITORY"], env["GITHUB_REPOSITORY_ID"])
    head = oid("HEAD")
    if sys.argv[1:] == ["windows-engine"]:
        output = engine_outputs(evidence, env["ARCH"], env["GITHUB_EVENT_NAME"])
    elif sys.argv[1:] == ["release"]:
        output = release(evidence, head, env["GITHUB_REF"])
    else:
        try:
            event = env["GITHUB_EVENT_NAME"]
            payload = json.loads(Path(env["GITHUB_EVENT_PATH"]).read_text())
            require(head == env["GITHUB_SHA"] == env["GITHUB_WORKFLOW_SHA"], "Unexpected checkout")
            if event == "pull_request":
                pr = payload["pull_request"]
                # Main can advance between the event and creation of the tested merge.
                base, tip = git("show", "-s", "--format=%P", head).decode().split()
                require(pr["base"]["ref"] == "main" and tip == pr["head"]["sha"], "Unexpected merge parents")
            else:
                require(env["GITHUB_REF"] == "refs/heads/main" and payload["after"] == head
                        and payload["forced"] is False, "Unexpected push")
                base = payload["before"]
            decision = plan(event, base, head, evidence)
        except Exception as error:
            print(f"Full CI required ({type(error).__name__})", file=sys.stderr)
            decision = {}
        output = "\n".join(f"{name}={value if isinstance(value, str) else json.dumps(value, sort_keys=True)}"
                           for name, value in decision.items())
        print(output)
    with open(env["GITHUB_OUTPUT"], "a", encoding="utf-8") as stream:
        print(output, file=stream)


if __name__ == "__main__":
    main()
