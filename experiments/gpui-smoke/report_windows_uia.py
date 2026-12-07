#!/usr/bin/env python3
"""Compare native Windows UI Automation roles with a known working control."""

import argparse
import json
from pathlib import Path

TABS = ("Расписание", "БАРС", "Почта")


def report(readings):
    result = {}
    for kind in ("gpui", "baseline"):
        raw = readings[kind]
        pid, window_pid, uia_pid = (raw[name] for name in
                                    ("pid", "native_window_pid", "uia_root_pid"))
        mask, edits, nodes = (raw[name] for name in
                             ("tabs_mask", "editable_controls", "descendants"))
        if any(type(x) is not int for x in (pid, window_pid, uia_pid, mask, edits, nodes)):
            raise ValueError(f"{kind}: probe must supply integer counts and process identities")
        if pid <= 0 or pid != window_pid or pid != uia_pid:
            raise ValueError(f"{kind}: probe did not reach the expected process")
        if not (0 <= mask <= 7 and 0 <= edits <= nodes and edits + mask.bit_count() <= nodes):
            raise ValueError(f"{kind}: invalid tree inventory")
        if kind == "baseline" and mask != 7:
            raise ValueError("Win32 positive control did not find all three known tab labels")
        result[kind] = {"pid": pid, "descendants": nodes,
                        "named_service_tabs": [label for i, label in enumerate(TABS)
                                               if mask & (1 << i)],
                        "editable_controls": edits}
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    readings = {}
    try:
        for kind in ("gpui", "baseline"):
            path = args.directory / f"{kind}-1-uia.json"
            readings[kind] = json.loads(path.read_text(encoding="utf-8-sig"))
        summary = json.dumps(report(readings), indent=2, ensure_ascii=True) + "\n"
        (args.directory / "uia-comparison.json").write_text(summary, encoding="utf-8")
        print(summary, end="")
    except (OSError, KeyError, TypeError, ValueError) as error:
        parser.exit(1, f"Windows UI Automation evidence: {error}\n")


if __name__ == "__main__":
    main()
