#!/usr/bin/env python3
"""Check that the published companion notices match the locked Windows release graph."""

import argparse
import hashlib
import json
import re
import subprocess
import tomllib
import zipfile

from license_inventory import HERE, REPO, TARGET, parse_tree

ZIP_PATH = "docs/gpui-windows-third-party-notices.zip"


def check(archive, lock, graph):
    # The published digest covers the LF Git blob, not Windows checkout line endings.
    lock_hash = hashlib.sha256(lock.replace(b"\r\n", b"\n")).hexdigest()
    sources = {
        (p["name"], p["version"]): p["checksum"]
        for p in tomllib.loads(lock.decode())["package"]
        if p.get("source") == "registry+https://github.com/rust-lang/crates.io-index"
    }
    # The only local packages in the release graph are the repo's own crates.
    first_party = {"mpei-core", "mpei-gpui-smoke", "mpei-update-verify-proof"}
    expected = {(n, v) for n, v in graph if n not in first_party}
    if not expected or not expected <= sources.keys():
        raise ValueError("unexpected source in Windows release graph")
    with zipfile.ZipFile(archive) as notices:
        listing = notices.namelist()
        names = set(listing)
        if len(names) != len(listing) or notices.testzip():
            raise ValueError("invalid or duplicate file in notice package")
        index = json.loads(notices.read("packages.json"))
        if index["cargo_lock_sha256"] != lock_hash:
            raise ValueError("notices were generated with a different Cargo.lock")
        notice_text = notices.read("NOTICE.txt").decode()
        seen = set()
        referenced = {"NOTICE.txt", "packages.json"}
        for row in index["packages"]:
            n, v = key = row["package"], row["version"]
            url = f"https://static.crates.io/crates/{n}/{n}-{v}.crate"
            if (key in seen or key not in expected or row["source"] != url or url not in notice_text
                    or row["source_sha256"] != sources[key] or not row["files"]):
                raise ValueError(f"invalid notice or corresponding source for {n} {v}")
            seen.add(key)
            for path in row["files"].values():
                match = re.fullmatch(r"text/([0-9a-f]{64})\.txt", path)
                if not match or path not in names or hashlib.sha256(notices.read(path)).hexdigest() != match[1]:
                    raise ValueError(f"missing or invalid notice text for {n} {v}")
                referenced.add(path)
        if seen != expected or referenced != names:
            raise ValueError("notice package does not cover the Windows release graph exactly")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--offline", action="store_true")
    args = parser.parse_args()
    command = [
        "cargo", "tree", "--manifest-path", str(HERE / "Cargo.toml"), "--locked",
        "--features", "public-schedule", "--target", TARGET, "--edges", "normal,no-proc-macro",
        "--prefix", "none", "--format", "{p}", "--color", "never",
    ]
    if args.offline:
        command.append("--offline")
    graph = parse_tree(subprocess.check_output(command, encoding="utf-8"))
    try:
        check(REPO / ZIP_PATH, (HERE / "Cargo.lock").read_bytes(), graph)
    except (ValueError, KeyError, zipfile.BadZipFile) as error:
        parser.exit(1, f"GPUI release notices rejected: {error}\n")
    print("Third-party notices match the locked Windows release graph.")


if __name__ == "__main__":
    main()
