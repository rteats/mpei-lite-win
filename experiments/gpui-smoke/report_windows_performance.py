#!/usr/bin/env python3
"""Summarize paired Windows startup/idle measurements without pass/fail targets."""

import argparse
import json
import math
from pathlib import Path
import re
import statistics

COMMON = ("startup_to_visible_window_ms", "working_set_bytes", "private_working_set_bytes")
RENDER = "startup_to_render_trace_ms"
CPU = "idle_cpu_one_core_percent"


def finite(value, *, positive=False):
    if (type(value) not in (int, float) or not math.isfinite(value)
            or value < 0 or (positive and value == 0)):
        raise ValueError("measurement must be finite and in range")
    return value


def settled_cpu(row, processors):
    try:
        warmup = finite(row["settled_warmup_ms"])
        wall = finite(row["settled_wall_ms"])
        cpu = finite(row["settled_cpu_ms"])
    except KeyError as error:
        raise ValueError("settled sample is incomplete") from error
    # Allow Windows timer granularity without accepting an incomplete wait.
    if warmup < 7900 or wall < 9900 or cpu > (wall + 25) * processors:
        raise ValueError("invalid settled duration or process CPU counter")
    return 100 * cpu / wall


def summarize(evidence, *, require_settled=False):
    if evidence.get("comparison") != "schedule-first-run-paired":
        raise ValueError("expected first-run Schedule pair evidence")
    gpui, win32 = evidence["gpui"], evidence["baseline"]
    count = len(gpui)
    if not 5 <= count <= 25 or len(win32) != count:
        raise ValueError("expected 5–25 complete pairs")
    expected = ["gpui-first" if i % 2 == 0 else "baseline-first" for i in range(count)]
    if evidence.get("launch_order") != expected:
        raise ValueError("launch order was not alternated")

    platform = evidence["platform"]
    if not platform.get("os") or not platform.get("build"):
        raise ValueError("platform identity is missing")
    result = {
        "pairs": count, "platform": platform,
        "workload": "Hosted first-run visible window with isolated empty state, normal OS caching",
        "warning": "Not cold cached-timetable startup, physical hardware performance, or GPU memory.",
    }
    if require_settled:
        processors = evidence.get("logical_processors")
        if type(processors) is not int or processors <= 0:
            raise ValueError("settled evidence requires the runner's logical processor count")
        result["settled_window"] = (
            "10 seconds of process CPU after an 8 second wait following the launch-adjacent sample"
        )
        result["logical_processors"] = processors
    for i, (new, old) in enumerate(zip(gpui, win32), start=1):
        for row in (new, old):
            if row["trial"] != i or len(row["monitor_work_area_px"]) != 2:
                raise ValueError("missing trial number or measured display")
            for number in [row["dpi"], *row["monitor_work_area_px"]]:
                finite(number, positive=True)
        for key in ("dpi", "monitor_work_area_px"):
            if new[key] != old[key]:
                raise ValueError("display changed within a pair")

    for name in ("gpui", "baseline"):
        sha = evidence[f"{name}_sha256"]
        if not isinstance(sha, str) or not re.fullmatch(r"[a-fA-F0-9]{64}", sha):
            raise ValueError("missing executable digest")
        rows = evidence[name]
        output = {"executable_bytes": finite(evidence[f"{name}_release_exe_bytes"], positive=True),
                  "sha256": sha.lower()}
        for key in COMMON + ((RENDER,) if name == "gpui" else ()):
            values = [finite(row[key]) for row in rows]
            output[key] = {"median": statistics.median(values), "max": max(values)}
        values = [100 * finite(row["idle_cpu_ms"]) / finite(row["idle_wall_ms"], positive=True)
                  for row in rows]
        output[CPU] = {"median": round(statistics.median(values), 3), "max": round(max(values), 3)}
        if require_settled:
            settled = [settled_cpu(row, processors) for row in rows]
            output["settled_cpu_one_core_percent"] = {
                "median": round(statistics.median(settled), 3),
                "max": round(max(settled), 3),
            }
        result[name] = output
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("metrics", type=Path)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--require-settled", action="store_true")
    args = parser.parse_args()
    try:
        evidence = json.loads(args.metrics.read_text(encoding="utf-8-sig"))
        data = json.dumps(summarize(evidence, require_settled=args.require_settled),
                          indent=2, allow_nan=False) + "\n"
        args.output.write_text(data, encoding="utf-8", newline="\n")
        print(data, end="")
    except (OSError, KeyError, TypeError, ValueError) as error:
        parser.exit(1, f"Windows performance evidence: {error}\n")


if __name__ == "__main__":
    main()
