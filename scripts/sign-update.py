#!/usr/bin/env python3
# Copyright (C) 2026 郑州墨客智能科技有限公司
# SPDX-License-Identifier: GPL-3.0-or-later
"""Sign one published release locally. Never replace an asset or modify a release.

Pass the expected tag, full commit ID, encrypted Ed25519 key, passphrase file and
corresponding public key. Requires OpenSSL 3 and GH_TOKEN with contents write access.
"""
import argparse
import hashlib
import json
import os
import re
import runpy
import subprocess
import tempfile
import urllib.request
from pathlib import Path

MANIFEST = "update.json"
SIGNATURE = MANIFEST + ".sig"
METADATA = runpy.run_path(str(Path(__file__).with_name("release-metadata.py")))
REPO = METADATA["REPOSITORY"].removeprefix("https://github.com/")


def trusted_keys():
    source = Path(__file__).resolve().parents[1] / "core/crates/moke-domain/src/update/public-keys.txt"
    keys = {bytes.fromhex(line) for line in source.read_text(encoding="ascii").splitlines()}
    if len(keys) != 2 or any(len(key) != 32 for key in keys):
        raise ValueError("Invalid embedded update keys")
    return keys


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def api(path, *, content=None):
    host = "api.github.com" if content is None else "uploads.github.com"
    headers = {"Accept": "application/vnd.github+json", "User-Agent": "release-signing",
               "X-GitHub-Api-Version": "2022-11-28", "Authorization": "Bearer " + os.environ["GH_TOKEN"]}
    if content is not None:
        headers["Content-Type"] = "application/octet-stream"
    request = urllib.request.Request(f"https://{host}/repos/{REPO}/{path}", data=content, headers=headers)
    with urllib.request.build_opener(NoRedirect()).open(request, timeout=30) as response:
        return json.load(response)


def fetch(tag):
    # No credentials go to the download server.
    url = f"https://github.com/{REPO}/releases/download/{tag}/{MANIFEST}"
    with urllib.request.urlopen(url, timeout=30) as response:
        return response.read(32769)


def checked(tag, commit, body, request):
    release = request(f"releases/tags/{tag}")
    if release["tag_name"] != tag or release["draft"] is not False or type(release["id"]) is not int:
        raise ValueError("Expected the published release")
    assets = release["assets"]
    if any(a["name"] == SIGNATURE for a in assets):
        raise ValueError("Signature already exists")
    expected = {item["name"] for platform in METADATA["PLATFORMS"] for item in METADATA["files"](tag, platform)}
    expected.update(("release-notes.json", "SHA256SUMS.txt"))
    if not 0 < len(body) <= 32768:
        raise ValueError("Invalid manifest size")
    manifest = json.loads(body)
    if body != (json.dumps(manifest, indent=2) + "\n").encode():
        raise ValueError("Expected the release manifest as generated")
    if set(manifest) != {"version", "files"} or manifest["version"] != tag[1:]:
        raise ValueError("Unexpected manifest version")
    entries = manifest["files"]
    if len(entries) != len(expected) or {item["name"] for item in entries} != expected:
        raise ValueError("Unexpected release files")
    for item in entries:
        if set(item) != {"name", "size", "sha256"} or type(item["size"]) is not int or not 0 < item["size"] <= 512 * 1024**2 \
                or not re.fullmatch("[a-f0-9]{64}", item["sha256"]):
            raise ValueError("Invalid manifest entry")
    listed = [(f["name"], f["size"], "sha256:" + f["sha256"]) for f in entries]
    listed.append((MANIFEST, len(body), "sha256:" + hashlib.sha256(body).hexdigest()))
    if any(a["state"] != "uploaded" for a in assets) or sorted(listed) != sorted(
            (a["name"], a["size"], a["digest"]) for a in assets):
        raise ValueError("Published assets differ from the manifest")
    target = request(f"git/ref/tags/{tag}")["object"]
    for _ in range(8):
        if target["type"] != "tag" or not re.fullmatch("[0-9a-f]{40}", target["sha"]):
            break
        target = request(f"git/tags/{target['sha']}")["object"]
    if target["type"] != "commit" or target["sha"] != commit:
        raise ValueError("Tag does not point at the expected commit")
    return release["id"]


def sign(body, options):
    def openssl(*args):
        # stdin=DEVNULL is the equivalent of </dev/null, also when reading a passphrase file.
        return subprocess.run([options.openssl, *args], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                              check=True, timeout=30, env={k: v for k, v in os.environ.items() if k != "GH_TOKEN"}).stdout

    # Ed25519 SubjectPublicKeyInfo has a fixed algorithm identifier and a 32-byte BIT STRING.
    public = openssl("pkey", "-pubin", "-in", options.public, "-outform", "DER")
    if public not in {bytes.fromhex("302a300506032b6570032100") + key for key in trusted_keys()}:
        raise ValueError("Public key is not an embedded update key")

    with tempfile.TemporaryDirectory() as directory:
        source = Path(directory) / MANIFEST
        signature = Path(directory) / SIGNATURE
        source.write_bytes(body)
        raw = openssl("pkeyutl", "-sign", "-rawin", "-inkey", options.key, "-passin",
                      "file:" + str(options.passfile), "-in", source)
        if len(raw) != 64:
            raise ValueError("Expected an Ed25519 signature")
        signature.write_bytes(raw)
        openssl("pkeyutl", "-verify", "-rawin", "-pubin", "-inkey", options.public,
                "-in", source, "-sigfile", signature)
        return raw.hex().encode("ascii")


def publish(tag, commit, signer, request=api, download=fetch):
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+(?:-rc\.[1-9][0-9]*)?", tag) or not re.fullmatch("[0-9a-f]{40}", commit):
        raise ValueError("Expected a version tag and full commit ID")
    body = download(tag)
    number = checked(tag, commit, body, request)
    signature = signer(body)
    if checked(tag, commit, body, request) != number:
        raise ValueError("The release changed while signing")
    # A duplicate name is an error. Never retry an ambiguous upload.
    result = request(f"releases/{number}/assets?name={SIGNATURE}", content=signature)
    if (result["name"], result["state"], result["digest"]) != (
            SIGNATURE, "uploaded", "sha256:" + hashlib.sha256(signature).hexdigest()):
        raise ValueError("Check the uploaded signature")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tag")
    parser.add_argument("commit")
    parser.add_argument("--key", type=Path, required=True)
    parser.add_argument("--public", type=Path, required=True)
    parser.add_argument("--passfile", type=Path, required=True)
    parser.add_argument("--openssl", default="openssl")
    options = parser.parse_args()
    publish(options.tag, options.commit, lambda data: sign(data, options))
    print("Uploaded", SIGNATURE)
