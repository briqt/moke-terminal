#!/usr/bin/env python3
"""Collect the files of a release, put them into a draft, and publish it.

    release-assets.py collect PACKAGES NOTES DIST TAG
    release-assets.py upload DIST PAGE TAG COMMIT
    release-assets.py publish ID DIST PAGE TAG COMMIT

PACKAGES holds what the platforms have built. The packages in release-notes.json have to be there, each of them
once, and no others. DIST then has them with the notes, checksums and update manifest.

`upload` prints the ID of the draft. It never touches a release that is public. A run that stopped half-way
continues with its draft. `publish` changes that one release, after comparing it with DIST and PAGE. Both stop
unless the tag still names COMMIT, which is what the packages were built from.
"""
import hashlib
import json
import os
import re
import sys
import urllib.parse
import urllib.request
from pathlib import Path

NOTES = "release-notes.json"
SUMS = "SHA256SUMS.txt"
MANIFEST = "update.json"
PACKAGES = 8
# What a download is served as. Some phone browsers only take an APK for one by its type.
TYPES = {".apk": "application/vnd.android.package-archive", ".json": "application/json", ".txt": "text/plain"}


def digest(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def collect(packages, notes, dist, tag):
    data = json.loads((notes / NOTES).read_text(encoding="utf-8"))
    names = [file["name"] for platform in data["platforms"].values() for file in platform["files"]]
    named = re.compile(rf"moke-terminal-{re.escape(tag)}(?:-[a-z0-9-]+)?\.[a-z]+")
    if f"v{data['version']}" != tag or len(set(names)) != len(names) or len(names) != PACKAGES \
            or not all(map(named.fullmatch, names)):
        sys.exit(f"Expected {PACKAGES} packages of {tag} in {NOTES}, found {names}")
    built = [path for path in sorted(packages.rglob("*")) if path.is_symlink() or not path.is_dir()]
    if any(path.is_symlink() or not path.is_file() or not path.stat().st_size for path in built):
        sys.exit(f"Not every package is a file with content: {[str(path) for path in built]}")
    if sorted(path.name for path in built) != sorted(names):
        sys.exit(f"Expected {sorted(names)}, found {[str(path) for path in built]}")
    dist.mkdir()
    for path in [*built, notes / NOTES]:
        path.rename(dist / path.name)
    entries = []
    for name in [*names, NOTES, SUMS]:
        if name == SUMS:
            lines = [f"{item['sha256']}  {item['name']}\n" for item in entries]
            (dist / SUMS).write_bytes("".join(lines).encode())
        path = dist / name
        entries.append({"name": name, "size": path.stat().st_size, "sha256": digest(path)})
    # Sign these exact bytes after publication. The checksums cover the packages and notes,
    # and the manifest covers those same files plus the checksums themselves.
    manifest = {"version": data["version"], "files": entries}
    (dist / MANIFEST).write_bytes((json.dumps(manifest, indent=2) + "\n").encode())


def collected(dist, tag):
    files = {path.name: f"sha256:{digest(path)}" for path in dist.iterdir()}
    if len(files) != PACKAGES + 3 or not {NOTES, SUMS, MANIFEST} <= files.keys():
        sys.exit(f"Expected {PACKAGES} packages, {NOTES}, {SUMS} and {MANIFEST}, found {sorted(files)}")
    manifest = json.loads((dist / MANIFEST).read_bytes())
    if manifest["version"] != tag.removeprefix("v"):
        sys.exit("Unexpected update manifest version")
    entries = manifest["files"]
    expected = sorted((name, (dist / name).stat().st_size, value) for name, value in files.items() if name != MANIFEST)
    if sorted((item["name"], item["size"], "sha256:" + item["sha256"]) for item in entries) != expected:
        sys.exit("Files differ from the update manifest")
    return files


def call(method, path, body=None, kind="application/json"):
    """Ask the API. Anything but success raises, so that nothing goes on after it."""
    url = path if "://" in path else f"{os.environ['GITHUB_API_URL']}/repos/{os.environ['GITHUB_REPOSITORY']}/{path}"
    data = body if body is None or isinstance(body, bytes) else json.dumps(body).encode()
    request = urllib.request.Request(url, data, method=method, headers={
        "Authorization": f"Bearer {os.environ['GH_TOKEN']}", "Accept": "application/vnd.github+json",
        "X-GitHub-Api-Version": "2022-11-28", "User-Agent": "release-assets", "Content-Type": kind})
    with urllib.request.urlopen(request, timeout=600) as response:
        content = response.read()
    return json.loads(content) if content else None


def check_tag(tag, commit):
    target = call("GET", f"git/ref/tags/{tag}")["object"]
    while target["type"] == "tag":
        target = call("GET", f"git/tags/{target['sha']}")["object"]
    if target["type"] != "commit" or target["sha"] != commit:
        sys.exit(f"{tag} no longer names {commit}")


def find_draft(tag):
    """Return the only release for a tag, or nothing. It has to be a draft."""
    found, page = [], 1
    while releases := call("GET", f"releases?per_page=100&page={page}"):
        found += [release for release in releases if release["tag_name"] == tag]
        page += 1
    if any(release["draft"] is not True for release in found):
        sys.exit(f"{tag} is already published")
    if len(found) > 1:
        sys.exit(f"More than one draft for {tag}: {[release['id'] for release in found]}")
    return found[0] if found else None


def text(tag, page):
    return {"name": f"Moke Terminal {tag}", "body": page.read_text(encoding="utf-8"), "prerelease": "-" in tag}


def upload(dist, page, tag, commit):
    files = collected(dist, tag)
    check_tag(tag, commit)
    release = find_draft(tag)
    kept = {asset["name"]: asset for asset in release["assets"]} if release else {}
    if unknown := kept.keys() - files.keys():
        sys.exit(f"Unexpected files in the draft for {tag}: {sorted(unknown)}")
    if release:
        release = call("PATCH", f"releases/{release['id']}", {**text(tag, page), "draft": True})
    else:
        release = call("POST", "releases", {
            **text(tag, page), "tag_name": tag, "target_commitish": commit, "draft": True})
    if release["draft"] is not True or release["tag_name"] != tag:
        sys.exit(f"Expected a draft for {tag}")
    for name, content in files.items():
        if asset := kept.get(name):
            if (asset["state"], asset["digest"]) == ("uploaded", content):
                continue
            call("DELETE", f"releases/assets/{asset['id']}")
        target = release["upload_url"].split("{")[0]
        call("POST", f"{target}?name={urllib.parse.quote(name)}", (dist / name).read_bytes(),
             TYPES.get(Path(name).suffix, "application/octet-stream"))
    print(release["id"])


def publish(release_id, dist, page, tag, commit):
    files = collected(dist, tag)
    release = find_draft(tag)
    if not release or str(release["id"]) != release_id:
        sys.exit(f"The draft {release_id} for {tag} is gone")
    release = call("GET", f"releases/{release_id}")
    uploaded = sorted((asset["name"], asset["state"], asset["digest"] or "") for asset in release["assets"])
    if uploaded != sorted((name, "uploaded", content) for name, content in files.items()):
        sys.exit(f"The draft for {tag} differs from the collected files: {uploaded}")
    if release["draft"] is not True or release["tag_name"] != tag \
            or any(release[key] != value for key, value in text(tag, page).items()):
        sys.exit(f"The draft for {tag} differs from the release page")
    check_tag(tag, commit)
    stable = "-" not in tag
    release = call("PATCH", f"releases/{release_id}", {
        "draft": False, "prerelease": not stable, "make_latest": "true" if stable else "false"})
    if release["draft"] is not False or str(release["id"]) != release_id:
        sys.exit(f"{tag} is not published")
    print(f"Published {tag} with {len(files)} files")


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["collect", packages, notes, dist, tag]:
            collect(Path(packages), Path(notes), Path(dist), tag)
        case ["upload", dist, page, tag, commit]:
            upload(Path(dist), Path(page), tag, commit)
        case ["publish", release_id, dist, page, tag, commit]:
            publish(release_id, Path(dist), Path(page), tag, commit)
        case _:
            sys.exit(__doc__)
