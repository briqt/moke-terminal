#!/usr/bin/env python3
"""Collect linked crate and standard library notices from Cargo metadata and a target tree."""
import html, json, re, sys
from pathlib import Path

scripts = Path(__file__).resolve().parent
meta, tree, libdir, output = map(Path, sys.argv[1:])
from notices import collect, write

crates = {(p["name"], "v" + p["version"]): p for p in json.loads(meta.read_text())["packages"]}

def root(crate):
    return Path(crate["manifest_path"]).parent

# These crates are published without a license file.
terms = {
    "Apache-2.0": root(next(c for (name, _), c in crates.items() if name == "russh-sftp")) / "LICENSE",
    "MPL-2.0": scripts / "fixtures/licenses/MPL-2.0.txt",
}
absent = {
    **dict.fromkeys(["russh", "russh-cryptovec", "russh-util"], "Apache-2.0"),
    **dict.fromkeys(["uniffi", "uniffi_core", "uniffi_pipeline"], "MPL-2.0"),
}
schemes = scripts.parent / "core/crates/moke-domain/src/colors/NOTICE.txt"
entries = [
    ("Terminal color schemes", schemes.read_text(encoding="utf-8")),
    ("Tokyo Night", terms["Apache-2.0"].read_text(encoding="utf-8")),
]
for name, version in sorted({tuple(line.split()[:2]) for line in tree.read_text().splitlines()}):
    crate = crates[name, version]
    if crate["source"] is None:
        continue
    # The published Windows agent crate has no license file or copyright line.
    if (name, version, crate["license"]) == ("pageant", "v0.2.5", "Apache-2.0"):
        entries.append(("pageant 0.2.5", terms["Apache-2.0"].read_text(encoding="utf-8")))
        continue
    fallback = []
    if absent.get(name) == crate["license"]:
        fallback = [terms[crate["license"]].read_text(encoding="utf-8")]
        if crate["license"] == "MPL-2.0":
            fallback = [f"The source code is available from {crate['repository']}\n\n{fallback[0]}"]
    # A crate can carry the sources of another project below its own root.
    folders = [root(crate), *sorted(p for p in root(crate).rglob("*") if p.is_dir())]
    entries += collect(f"{name} {version[1:]}", folders, fallback)

# The toolchain documents the standard library, its own sources first.
docs = libdir.parents[3] / "share/doc/rust"
library, everything = ((docs / name).read_text(encoding="utf-8") for name in ("COPYRIGHT-library.html", "COPYRIGHT.html"))
plain = lambda part: html.unescape(re.sub(r"<[^>]+>", "", part))
own = plain(library[library.index('<h2 id="in-tree-files"'):library.index('<h2 id="out-of-tree-dependencies"')])
own = "\n".join(line.strip() for line in own.splitlines() if line.strip())
own = "\n\n".join([own, *((docs / f"licenses/{name}.txt").read_text(encoding="utf-8")
                          for name in ("Apache-2.0", "LLVM-exception", "Unicode-3.0"))])
entries.append(("Rust standard library", own))
# Members of the library itself, then what only its test and macro support use.
members = set("alloc compiler_builtins core panic_abort panic_unwind proc_macro profiler_builtins rustc_std_workspace_alloc "
              "rustc_std_workspace_core rustc_std_workspace_std std std_detect sysroot test unwind "
              "getopts rustc_literal_escaper".split())
for name in sorted({p.name[3:].rsplit("-", 1)[0] for p in libdir.glob("lib*.rlib")} - members):
    heading = rf"<h3>📦 {name.replace('_', '[-_]')}-\d[^<]*</h3>(.*?)(?=<h3>|\Z)"
    found = next(filter(None, (re.findall(heading, page, re.S) for page in (library, everything))), [])
    found = [html.unescape(text) for part in found for text in re.findall(r"<pre>(.*?)</pre>", part, re.S)]
    if not found:
        sys.exit(f"No license text for {name} in the Rust standard library")
    entries += [(f"{name} (Rust standard library)", text) for text in found]
write(output, entries)
