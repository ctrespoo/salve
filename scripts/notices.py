"""Refresh release notices after changing runtime dependencies.

Maintainer tool only. Run from a checkout with Rust, Python 3.10+ and the JS
bridge installed. Release and contributor builds use the checked-in outputs.
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[1]
LICENSES = ROOT / "licenses"
BRIDGE = ROOT / "crates/salve-calls/js"
# The unmodified license. A package's own copy would add its copyright to unrelated components.
APACHE = LICENSES / "upstream/apache-2.0.txt"
APPS = {
    "Windows": (("salve-desktop", "salve-setup"), "x86_64-pc-windows-msvc"),
    "Web": (("salve-web",), "wasm32-unknown-unknown"),
}
HEADER = """Salve · third-party notices
Generated with scripts/notices.py. See THIRD_PARTY.md in the source repository.
The inventory includes runtime dependencies of the selected targets. A linked
source archive contains that component's source at the version indicated.
Third-party terms apply to their respective components.
"""


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8-sig")


def text_files(directory: Path) -> list[str]:
    # Use only packaged, top-level notice files. Do not follow package symlinks.
    prefixes = ("LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "UNLICENSE", "NOTICE")
    return [read(p) for p in sorted(directory.iterdir(), key=lambda p: p.name.lower())
            if p.name.upper().startswith(prefixes) and p.is_file() and not p.is_symlink()]


def cargo(*args: str) -> str:
    return subprocess.check_output(
        ["cargo", *args, "--locked"], cwd=ROOT, encoding="utf-8",
    )


def rust_packages():
    packages = {}
    targets = {}
    for label, (apps, target) in APPS.items():
        selected = [arg for app in apps for arg in ("-p", app)]
        tree = cargo("tree", *selected, "--target", target, "--edges",
                     "normal,no-proc-macro", "--prefix", "none", "--format", "{p}")
        rows = {line.split(" (", 1)[0] for line in tree.splitlines() if line}
        meta = json.loads(cargo("metadata", "--format-version", "1", "--filter-platform", target))
        for pkg in meta["packages"]:
            ident = f"{pkg['name']} v{pkg['version']}"
            if ident not in rows:
                continue
            rows.remove(ident)
            if pkg["id"] in meta["workspace_members"]:
                continue
            packages[ident] = pkg
            targets.setdefault(ident, []).append(label)
        if rows:
            raise ValueError(f"Missing package metadata for {sorted(rows)}")
    apache = read(APACHE)
    mpl = read(Path(next(p["manifest_path"] for p in packages.values()
                         if p["name"] == "as_variant")).parent / "LICENSE")
    for ident, pkg in sorted(packages.items()):
        name = pkg["name"]
        if not re.fullmatch(r"[a-zA-Z0-9_-]+", name):
            raise ValueError(f"Unexpected Cargo package name {name!r}")
        version = pkg["version"]
        terms = pkg["license"] or "See package license"
        directory = Path(pkg["manifest_path"]).parent
        texts = text_files(directory)
        if not texts:
            group = name.split("-", 1)[0] if name.startswith(("ruma-", "pbjson-")) else name
            path = LICENSES / "upstream" / f"{group}.txt"
            if path.is_file():
                texts = [read(path)]
            elif "Apache-2.0" in terms:
                texts = [apache]
            elif terms.startswith("MPL-2.0"):
                texts = [mpl]
            elif name == "seahash" and terms == "MIT":
                # The published source lists authors and SPDX ID, with no separate file.
                texts = ["MIT License\n" + read(ROOT / "LICENSE").split("\n", 3)[3]]
        source = f"https://static.crates.io/crates/{name}/{name}-{version}.crate"
        if pkg["source"] is None:
            source = "https://github.com/ctrespoo/salve/tree/HEAD/vendor/" + name
        credits = ", ".join(re.sub(r"\s*<[^<>]+>", "", s) for s in pkg.get("authors", []))
        yield ident, ", ".join(targets[ident]), terms, source, credits, texts


def js_packages():
    # Read the package names from Bun's lock instead of walking unrelated files.
    raw = re.sub(r",\s*([}\]])", r"\1", read(BRIDGE / "bun.lock"))
    for name, entry in sorted(json.loads(raw)["packages"].items()):
        segment = r"[a-zA-Z0-9_~-][a-zA-Z0-9._~-]*"
        if not re.fullmatch(rf"(?:@{segment}/)?{segment}", name):
            raise ValueError(f"Unexpected npm package name {name!r}")
        directory = BRIDGE / "node_modules" / name
        package = json.loads(read(directory / "package.json"))
        version = package["version"]
        if package["name"] != name or f"{name}@{version}" != entry[0]:
            raise ValueError(f"Run bun install --frozen-lockfile in {BRIDGE}")
        texts = text_files(directory)
        if name == "@bufbuild/protobuf":
            varint = read(directory / "dist/esm/google/varint.js").split("/*", 1)[0]
            bsd = "\n".join(s.removeprefix("//").lstrip(" ") for s in varint.splitlines())
            if "Redistribution and use" not in bsd:
                raise ValueError("Review the bundled Protobuf BSD notice")
            texts = ["Copyright 2021-2024 Buf Technologies, Inc.\n\n"
                     + read(APACHE), bsd]
        source = f"https://www.npmjs.com/package/{name}/v/{version}"
        yield f"{name} v{version}", "Web", package["license"], source, "", texts


def render(packages) -> str:
    texts = {}
    output = [HEADER]
    for name, target, terms, source, authors, notices in packages:
        if not notices:
            raise ValueError(f"Review missing license text for {name}")
        indices = []
        for content in notices:
            text = "\n".join(s.rstrip() for s in content.strip().splitlines())
            if not text:
                raise ValueError(f"Blank notice for {name}")
            indices.append(str(texts.setdefault(text, len(texts) + 1)))
        entry = [f"{name} ({target})", f"License: {terms}", f"Source: {source}"]
        if authors:
            entry.append(f"Authors: {authors}")
        entry.append("Notices: " + ", ".join(indices))
        output.append("\n".join(entry))
    for text, index in texts.items():
        output.append(f"===== Notice {index} =====\n{text}")
    return "\n\n".join(output) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="Fail on differences without writing")
    parser.add_argument("--only", choices=["Rust", "JavaScript"], help="Select one ecosystem")
    args = parser.parse_args()
    for name, packages in [("Rust", rust_packages), ("JavaScript", js_packages)]:
        if args.only and args.only != name:
            continue
        path = LICENSES / f"{name}.txt"
        content = render(packages())
        if args.check:
            if content != read(path):
                raise SystemExit(f"Out of date: {path}. Run python scripts/notices.py")
        else:
            path.write_text(content, encoding="utf-8", newline="\n")
        print(f"{name} notices ready.")


if __name__ == "__main__":
    main()
