#!/usr/bin/env python3
"""Verify the standalone Schedule executable is a Windows x64 GUI image."""

import argparse
import hashlib
import json
from pathlib import Path
import struct
import sys

GUI_SUBSYSTEM = 2


def windows_subsystem(file):
    dos = file.read(64)
    if len(dos) != 64 or dos[:2] != b"MZ":
        raise ValueError("not a Windows executable")
    pe_offset = struct.unpack_from("<I", dos, 60)[0]
    if pe_offset < 64:
        raise ValueError("invalid PE offset")
    file.seek(pe_offset)
    coff = file.read(24)
    if len(coff) != 24 or coff[:4] != b"PE\0\0":
        raise ValueError("missing PE header")
    machine = struct.unpack_from("<H", coff, 4)[0]
    optional_size = struct.unpack_from("<H", coff, 20)[0]
    optional = file.read(optional_size)
    if machine != 0x8664 or len(optional) < 70 or len(optional) != optional_size:
        raise ValueError("not a complete Windows x64 optional header")
    if struct.unpack_from("<H", optional, 0)[0] != 0x20B:
        raise ValueError("expected a PE32+ optional header")
    return struct.unpack_from("<H", optional, 68)[0]


def report(executable):
    with executable.open("rb") as file:
        subsystem = windows_subsystem(file)
        if subsystem != GUI_SUBSYSTEM:
            raise ValueError(f"expected Windows GUI subsystem 2, found {subsystem}")
        file.seek(0)
        digest = hashlib.sha256()
        for block in iter(lambda: file.read(1024 * 1024), b""):
            digest.update(block)
    return dict(binary=executable.name, machine="x86_64", subsystem=subsystem,
                sha256=digest.hexdigest())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    try:
        data = json.dumps(report(args.executable), indent=2) + "\n"
        if args.output:
            args.output.parent.mkdir(exist_ok=True, parents=True)
            args.output.write_text(data, encoding="utf-8", newline="\n")
        sys.stdout.write(data)
    except (OSError, ValueError) as error:
        parser.exit(1, f"GUI executable check: {error}\n")


if __name__ == "__main__":
    main()
