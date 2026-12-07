#!/usr/bin/env python3
"""Inventory notice sources for the locked Windows GPUI package, not clearance."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
TARGET = "x86_64-pc-windows-msvc"
PACKAGE_ROW = re.compile(r"([A-Za-z0-9_-]+) v([0-9][A-Za-z0-9.+-]*)(?: \(.*\))*")
NOTICE = re.compile(r"(?:licen[cs]e|notice|copying|copyright|unlicense)(?:[.-].*)?", re.I)
DECLARATION = re.compile(r"[A-Za-z0-9 .()+/:\-]+")


def parse_tree(text):
    selected = set()
    for line in text.splitlines():
        if not line.strip():
            continue
        row = PACKAGE_ROW.fullmatch(line.strip())
        if row is None:
            raise ValueError("unrecognized package row in Cargo tree")
        selected.add(row.groups())
    return selected


def notice_paths(crate, declared):
    def notice_file(file):
        return file.resolve().is_relative_to(crate) and file.is_file()

    files = {f.name for f in crate.iterdir() if NOTICE.fullmatch(f.name) and notice_file(f)}
    valid = False
    if declared:
        item = crate / declared
        valid = not Path(declared).is_absolute() and notice_file(item)
        if valid:
            files.add(item.resolve().relative_to(crate).as_posix())
    return sorted(files), valid


def assemble(packages, target, all_inputs, repo):
    if not target <= all_inputs:
        raise ValueError("Cargo target candidates are missing from the full input tree")
    rows = {}
    for package in packages:
        key = package["name"], package["version"]
        if key not in all_inputs:
            continue
        if key in rows:
            raise ValueError(f"ambiguous Cargo package: {key[0]} {key[1]}")
        crate = Path(package["manifest_path"]).resolve().parent
        source = package["source"]
        if source is None and crate.is_relative_to(repo.resolve()):
            origin = "first-party"
        elif isinstance(source, str) and source.startswith(("registry+", "sparse+", "git+")):
            origin = "dependency"
        else:
            raise ValueError(f"unsupported package source: {key[0]} {key[1]}")
        license_text = (package["license"] or "").strip() or None
        if license_text is not None and not DECLARATION.fullmatch(license_text):
            raise ValueError(f"unsupported license declaration: {key[0]} {key[1]}")
        declared = package["license_file"]
        paths, valid = notice_paths(crate, declared)
        if declared and not valid:
            review = "missing-license-file"
        elif not license_text:
            review = "file-only" if valid else "missing-declaration"
        else:
            review = "declared-with-notice-sources" if paths else "declared-no-top-level-notice"
        rows[key] = dict(name=key[0], version=key[1], origin=origin, license=license_text,
                         notice_paths=paths, review=review)
    if rows.keys() != all_inputs:
        raise ValueError("Cargo tree selected a package absent from metadata")
    return {
        "target_candidates": [rows[key] for key in sorted(target)],
        "build_or_macro_only": [rows[key] for key in sorted(all_inputs - target)],
    }


def inventory(offline):
    common = ["--manifest-path", str(HERE / "Cargo.toml"), "--locked"]
    if offline:
        common.append("--offline")

    def cargo(*args):
        return subprocess.run(
            ["cargo", *args, *common],
            check=True, stdout=subprocess.PIPE, encoding="utf-8",
        ).stdout

    def tree(edges):
        return parse_tree(cargo(
            "tree", "--target", TARGET, "--edges", edges, "--prefix", "none",
            "--format", "{p}", "--color", "never",
        ))

    # Metadata alone can unify features across platforms. The two target trees
    # select the packages; metadata only supplies their declared license fields.
    metadata = json.loads(cargo("metadata", "--format-version", "1", "--filter-platform", TARGET))
    report = assemble(metadata["packages"], tree("normal,no-proc-macro"), tree("normal,build"), REPO)
    return {
        "schema": 1,
        "package": "mpei-gpui-smoke",
        "target": TARGET,
        "cargo_lock_sha256": hashlib.sha256((HERE / "Cargo.lock").read_bytes()).hexdigest(),
        **report,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--offline", action="store_true")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    data = json.dumps(inventory(args.offline), indent=2, ensure_ascii=False) + "\n"
    args.output.write_text(data, encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
