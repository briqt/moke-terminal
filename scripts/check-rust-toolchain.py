#!/usr/bin/env python3
"""check-rust-toolchain.py TARGET: compare the installed Rust components with the pinned release.

rustup authenticates its downloads against the manifest that it gets from the server. This compares the digests
in it with those of the manifest pinned here. Update the digest together with core/rust-toolchain.toml.
"""
import hashlib
import subprocess
import sys
import tomllib
import urllib.request
from pathlib import Path

DIGEST = "5b7037aed7436905b9c8ebc5af92554df9e045408a294a8f08f216ff7687d273"
target = sys.argv[1]
toolchain = Path(__file__).resolve().parents[1] / "core/rust-toolchain.toml"
channel = tomllib.loads(toolchain.read_text(encoding="utf-8"))["toolchain"]["channel"]
with urllib.request.urlopen(f"https://static.rust-lang.org/dist/channel-rust-{channel}.toml", timeout=300) as response:
    pinned = response.read()
if hashlib.sha256(pinned).hexdigest() != DIGEST:
    sys.exit(f"Unexpected manifest of Rust {channel}")
# Not `rustup which`, which installs a toolchain that is missing.
home = subprocess.check_output(["rustup", "show", "home"], encoding="utf-8").strip()
installed = Path(home) / f"toolchains/{channel}-{target}/lib/rustlib/multirust-channel-manifest.toml"
want, got = (tomllib.loads(text) for text in (pinned.decode(), installed.read_text(encoding="utf-8")))
for name in ("cargo", "rustc", "rust-std", "rust-docs", "clippy-preview"):
    expected, found = (manifest["pkg"][name]["target"][target] for manifest in (want, got))
    if any(expected[key] != found[key] for key in ("hash", "xz_hash")):
        sys.exit(f"Unexpected Rust component: {name}")
print(f"Rust {channel} for {target} matches the pinned release")
