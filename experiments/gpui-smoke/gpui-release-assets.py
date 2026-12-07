#!/usr/bin/env python3
"""Seal an already built GPUI Windows executable in an offline signing environment."""
import argparse
from datetime import date
import hashlib
from io import BytesIO
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from check_windows_gui import GUI_SUBSYSTEM, windows_subsystem

ASSET = "MPEI-Lite-Win.exe"
MAX_EXE = 64 * 1024 * 1024
ED25519_SPKI = bytes.fromhex("302a300506032b6570032100")


def seal(args):
    match = re.fullmatch(r"([0-9]{4})\.([0-9]{2})\.([0-9]{2})\.([1-9][0-9]{0,18})", args.version)
    if not match:
        raise ValueError("expected a Moscow release version")
    date(*map(int, match.groups()[:3]))
    if not re.fullmatch(r"[a-f0-9]{40}", args.commit):
        raise ValueError("expected a full lowercase release commit")
    if not re.fullmatch(r"[a-f0-9]{64}", args.public_key):
        raise ValueError("expected a lowercase Ed25519 public key")
    if args.output.exists() or args.output.is_symlink():
        raise ValueError("release directory already exists")
    with args.executable.open("rb") as file:
        image = file.read(MAX_EXE + 1)
    identity = f"MPEI-GPUI-RELEASE:{args.version}:{args.commit}:{args.public_key}:END".encode()
    if (len(image) > MAX_EXE or identity not in image or
            windows_subsystem(BytesIO(image)) != GUI_SUBSYSTEM):
        raise ValueError("executable is not the expected GPUI Windows GUI x64 build")
    with tempfile.TemporaryDirectory(prefix="mpei-sign-") as work:
        work = Path(work)
        manifest = work / "update.json"
        signature = work / "update.json.sig"
        public = work / "public.der"
        public.write_bytes(ED25519_SPKI + bytes.fromhex(args.public_key))
        manifest.write_bytes(json.dumps({
            "schema": 1, "version": args.version, "commit": args.commit,
            "asset": ASSET, "platform": "windows-x64",
            "size": len(image), "sha256": hashlib.sha256(image).hexdigest(),
        }, separators=(",", ":")).encode())
        subprocess.run([args.openssl, "pkeyutl", "-sign", "-rawin", "-inkey", args.key_file,
                        "-in", manifest, "-out", signature], check=True)
        if signature.stat().st_size != 64:
            raise ValueError("invalid Ed25519 signature length")
        subprocess.run([args.openssl, "pkeyutl", "-verify", "-rawin", "-pubin",
                        "-keyform", "DER", "-inkey", public, "-in", manifest,
                        "-sigfile", signature], check=True, stdout=subprocess.DEVNULL)
        args.output.mkdir(mode=0o700)
        try:
            (args.output / ASSET).write_bytes(image)
            for path in (manifest, signature):
                shutil.copyfile(path, args.output / path.name)
        except OSError:
            shutil.rmtree(args.output)
            raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--public-key", required=True)
    parser.add_argument("--key-file", type=Path, required=True)
    parser.add_argument("--executable", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--openssl", default="openssl")
    args = parser.parse_args()
    try:
        seal(args)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"Could not seal release: {error}\n")


if __name__ == "__main__":
    main()
