#!/usr/bin/env python3
"""Assert the dependency direction between Rust workspace members.

Only declared dependencies are inspected (no dependency resolution, no network).
Pass --metadata FILE to check a saved `cargo metadata` document instead.
"""
import argparse
import json
import subprocess
import sys
from pathlib import Path

FOUNDATION = {"moke-glyph", "moke-vt", "moke-text", "moke-mosh", "moke-pty", "moke-ssh", "moke-telnet", "moke-sync"}
DOMAIN = {"moke-domain", "moke-kernel"}
APPLICATION = {"moke-app"}
DESKTOP = {"moke-desktop"}
EXPORT = {"moke-ffi"}
TOOLS = {"moke-bindgen"}
UNIFFI_OWNERS = {"moke-ffi", "moke-bindgen"}

# The application layer has no system bindings, even in its tests.
APP_EXTERNAL = {"getrandom", "serde_json", "sha2", "tokio", "zeroize"}
REQUIRED = {"moke-desktop": {"moke-app", "moke-kernel"}, "moke-app": {"moke-kernel"}}

# member -> workspace members it must not depend on
FORBIDDEN = {
    "moke-domain": {"moke-kernel", "moke-app", "moke-desktop", "moke-ffi", "moke-bindgen"},
    "moke-kernel": {"moke-app", "moke-desktop", "moke-ffi", "moke-bindgen"},
    "moke-desktop": {"moke-ffi", "moke-bindgen"},
    "moke-app": {"moke-desktop", "moke-ffi", "moke-bindgen", "moke-pty"},
    "moke-ffi": {"moke-app", "moke-desktop", "moke-bindgen"},
}


def check(metadata):
    members = {p["name"]: p for p in metadata["packages"] if p["id"] in set(metadata["workspace_members"])}
    errors = []
    classified = FOUNDATION | DOMAIN | APPLICATION | DESKTOP | EXPORT | TOOLS
    for name in sorted(members):
        if name not in classified:
            errors.append(f"{name}: workspace member is not classified; add it to a layer in scripts/verify-core-layering.py")
    for name in sorted(members):
        dependencies = members[name]["dependencies"]
        for required in REQUIRED.get(name, ()):
            if required not in members or not any(
                dep["name"] == required and dep.get("kind") is None
                and not dep.get("target") and not dep.get("optional")
                for dep in dependencies
            ):
                errors.append(f"{name}: must depend on {required} on every target")
        for dep in dependencies:
            dname, dev = dep["name"], dep.get("kind") == "dev"
            if name in DESKTOP and dname == "moke-pty" and dep.get("target") != 'cfg(any(windows, target_os = "linux", target_os = "macos"))':
                errors.append(f"{name} -> {dname}: local terminals must be limited to desktop targets")
            if name in DESKTOP and dname == "windows-sys" and dep.get("target") != "cfg(windows)":
                errors.append(f"{name} -> {dname}: the Windows backend must be gated by cfg(windows)")
            if dname.startswith("uniffi") and name not in UNIFFI_OWNERS:
                errors.append(f"{name} -> {dname}: uniffi packages are only allowed in moke-ffi and moke-bindgen")
            if name in APPLICATION and dname not in members and dname not in APP_EXTERNAL:
                errors.append(f"{name} -> {dname}: unexpected external application dependency")
            if dname in APPLICATION and name not in DESKTOP:
                errors.append(f"{name} -> {dname}: only the desktop layer may depend on the application")
            if dname not in members or (dev and name not in APPLICATION and dname not in DESKTOP):
                continue
            if dname in TOOLS:
                errors.append(f"{name} -> {dname}: no member may depend on the generator tool")
            if name in FOUNDATION and dname not in FOUNDATION:
                errors.append(f"{name} -> {dname}: foundation crates may only depend on foundation crates")
            if dname in FORBIDDEN.get(name, ()):
                errors.append(f"{name} -> {dname}: {name} must not depend on {dname}")
    return sorted(set(errors)), len(members)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--metadata", help="read saved cargo metadata JSON instead of running cargo")
    args = parser.parse_args()
    if args.metadata:
        metadata = json.loads(Path(args.metadata).read_text())
    else:
        manifest = Path(__file__).resolve().parents[1] / "core/Cargo.toml"
        out = subprocess.run(
            ["cargo", "metadata", "--no-deps", "--format-version", "1", "--locked", "--manifest-path", str(manifest)],
            # The project toolchain is selected by the working directory.
            check=True, capture_output=True, text=True, cwd=manifest.parent,
        ).stdout
        metadata = json.loads(out)
    errors, count = check(metadata)
    if errors:
        print("Core layering violations:", file=sys.stderr)
        for e in errors:
            print(f"  {e}", file=sys.stderr)
        sys.exit(1)
    print(f"Core layering OK: {count} workspace members")


if __name__ == "__main__":
    main()
