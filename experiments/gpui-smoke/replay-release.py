#!/usr/bin/env python3
"""Create temporary keys and assets for the offline release rehearsal only."""

import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--openssl", default="openssl")
    ops = parser.add_subparsers(dest="command", required=True)
    keygen = ops.add_parser("keygen")
    keygen.add_argument("key", type=Path)
    offer = ops.add_parser("offer")
    offer.add_argument("key", type=Path)
    offer.add_argument("candidate", type=Path)
    offer.add_argument("version")
    offer.add_argument("output", type=Path)
    args = parser.parse_args()
    if args.command == "keygen":
        if args.key.exists():
            parser.error("refusing to replace a fixture key")
        subprocess.run([args.openssl, "genpkey", "-algorithm", "Ed25519",
                        "-out", args.key], check=True)
        encoded = subprocess.check_output(
            [args.openssl, "pkey", "-in", args.key, "-pubout", "-outform", "DER"])
        if len(encoded) != 44 or encoded[:12] != bytes.fromhex("302a300506032b6570032100"):
            parser.error("unexpected Ed25519 public key encoding")
        print(encoded[12:].hex())
    else:
        args.output.mkdir(mode=0o700, parents=True, exist_ok=True)
        exe = args.output / "MPEI-Lite-Win.exe"
        shutil.copyfile(args.candidate, exe)
        with exe.open("rb") as file:
            digest = hashlib.file_digest(file, "sha256").hexdigest()
        manifest = args.output / "update.json"
        manifest.write_text(json.dumps({
            "schema": 1, "version": args.version, "commit": "7" * 40,
            "asset": exe.name, "platform": "windows-x64",
            "size": exe.stat().st_size, "sha256": digest,
        }), encoding="utf-8")
        subprocess.run([args.openssl, "pkeyutl", "-sign", "-rawin", "-inkey", args.key,
                        "-in", manifest, "-out", args.output / "update.json.sig"], check=True)


if __name__ == "__main__":
    main()
