"""Check published advisories against the reviewed native input set."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import xml.etree.ElementTree as ET

# Pass the API credential on stdin only for the advisory endpoint.
TOKEN = os.environ.pop("GITHUB_TOKEN", "")
HERE = Path(__file__).resolve().parent
lock = (HERE / "vt/inputs.lock.json").read_bytes()
review = json.loads((HERE / "vt-advisories.json").read_text())
if hashlib.sha256(lock).hexdigest() != review["lock_sha256"]:
    sys.exit("Review native input changes and refresh vt-advisories.json")

inputs = json.loads(lock)
# Check the source version compiled on every target, including local overrides.
packages = {p["name"]: p.get("override", p) for p in inputs["packages"]}
if tuple(map(int, packages["simdutf"]["version"].split("."))) < (9, 2, 1):
    sys.exit("simdutf must include the fixes for GHSA-pw55-7mm7-cvhh and GHSA-2hcf-vh97-g9vq")
packages.update({name: inputs[name] for name in ("vt", "minisign", "zig")})
if packages.keys() != review["repositories"].keys():
    sys.exit("Native advisory coverage differs from inputs.lock.json")


def get(url):
    args = ["curl", "-q", "--proto", "=https", "-fsS", "--retry", "3", "--retry-all-errors", "--retry-delay", "4", "--max-time", "60"]
    if TOKEN and url.startswith("https://api.github.com/"):
        return subprocess.check_output([*args, "--header", "@-", url],
                                       input=f"Authorization: Bearer {TOKEN}\n".encode())
    return subprocess.check_output([*args, "-L", url])


def git(*args):
    # As for curl above: HTTPS only, no credentials, and a pause before another try.
    env = {**os.environ, "GIT_ALLOW_PROTOCOL": "https", "GIT_TERMINAL_PROMPT": "0"}
    for last in (False, False, True):
        try:
            return subprocess.run(["git", "-c", "credential.helper=", *args], stdout=subprocess.PIPE, env=env,
                                  timeout=60, check=True).stdout.decode("utf-8", "replace")
        except (subprocess.CalledProcessError, subprocess.TimeoutExpired):
            if last:
                raise
            time.sleep(4)


def tags(url):
    """Names and messages of all tags, read over git: the API of the site is closed to programs."""
    if not git("ls-remote", "--tags", url):
        return []  # A fetch of no tags at all would fail.
    with tempfile.TemporaryDirectory() as folder:
        git("init", "-q", "--bare", folder)
        git("-C", folder, "fetch", "-q", "--depth=1", "--filter=tree:0", url, "refs/tags/*:refs/tags/*")
        rows = git("-C", folder, "for-each-ref", "--format=%(refname:lstrip=2)%00%(contents)%00", "refs/tags")
    fields = rows.split("\0")[:-1]
    return [(name.strip(), message) for name, message in zip(fields[::2], fields[1::2], strict=True)]


pending = []
for name, repo in review["repositories"].items():
    package = packages[name]
    print(name, package["version"], package["commit"] or "vendored", repo, flush=True)
    page = 1
    while True:
        records = json.loads(get(f"https://api.github.com/repos/{repo}/security-advisories"
                                 f"?per_page=100&page={page}"))
        if not isinstance(records, list):
            sys.exit(f"Unexpected advisory response for {repo}")
        for record in records:
            key = record["ghsa_id"]
            if review["updated"].get(key) != record["updated_at"]:
                pending.append(record["html_url"])
            elif key in review["notes"]:
                print(key, review["notes"][key])
        if len(records) < 100:
            break
        page += 1

# Zig migrated from GitHub. Check its current news and package announcements too.
news = ET.fromstring(get("https://ziglang.org/news/index.xml")).findall("./channel/item")
if not news:
    sys.exit("Empty Zig news feed")
for item in news:
    if item.findtext("link") == review["zig_news"]:
        break
    pending.append(item.findtext("link"))

for repo in ("arocc", "translate-c"):
    for name, message in tags(f"https://codeberg.org/ziglang/{repo}"):
        if any(word in message.lower() for word in ("security", "vulnerability", "cve-", "ghsa-")):
            pending.append(f"https://codeberg.org/ziglang/{repo}/src/tag/{name}")

if pending:
    sys.exit("Native advisory review required\n" + "\n".join(pending))
print("No unreviewed upstream advisories in the monitored feeds.")
