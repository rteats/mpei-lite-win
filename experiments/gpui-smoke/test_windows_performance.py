import copy
import unittest

from report_windows_performance import summarize


def hardware_report():
    data = {
        "platform": {"os": "Windows Server", "build": "20348"},
        "comparison": "schedule-first-run-paired",
        "gpui_release_exe_bytes": 1000,
        "baseline_release_exe_bytes": 2000,
        "gpui_sha256": "1" * 64,
        "baseline_sha256": "2" * 64,
        "launch_order": ["gpui-first", "baseline-first", "gpui-first",
                         "baseline-first", "gpui-first"],
        "gpui": [],
        "baseline": [],
    }
    for i in range(1, 6):
        for kind in ("gpui", "baseline"):
            data[kind].append({
                "trial": i, "dpi": 96, "monitor_work_area_px": [1024, 728],
                "startup_to_visible_window_ms": i * 10,
                "startup_to_render_trace_ms": i * 11 if kind == "gpui" else None,
                "working_set_bytes": 100 + i, "private_working_set_bytes": 50 + i,
                "idle_cpu_ms": 10, "idle_wall_ms": 2000,
            })
    return data


class WindowsPerformanceTest(unittest.TestCase):
    def test_separates_startup_from_settled_process_cpu(self):
        plan = hardware_report()
        plan["logical_processors"] = 2
        for kind in ("gpui", "baseline"):
            for index, row in enumerate(plan[kind]):
                row.update(settled_warmup_ms=8000, settled_wall_ms=10000,
                           settled_cpu_ms=(50 * index if kind == "gpui" else 0))
        summary = summarize(plan, require_settled=True)
        self.assertEqual(summary["gpui"]["idle_cpu_one_core_percent"],
                         {"median": 0.5, "max": 0.5})
        self.assertEqual(summary["gpui"]["settled_cpu_one_core_percent"],
                         {"median": 1.0, "max": 2.0})
        self.assertEqual(summary["baseline"]["settled_cpu_one_core_percent"],
                         {"median": 0.0, "max": 0.0})

        for key, invalid in (("settled_cpu_ms", 100000), ("settled_cpu_ms", -1),
                             ("settled_warmup_ms", 0), ("settled_wall_ms", 1)):
            with self.subTest(key=key, invalid=invalid):
                partial = copy.deepcopy(plan)
                partial["baseline"][-1][key] = invalid
                with self.assertRaises(ValueError):
                    summarize(partial, require_settled=True)
        del plan["gpui"][-1]["settled_cpu_ms"]
        with self.assertRaises(ValueError):
            summarize(plan, require_settled=True)

    def test_refuses_legacy_artifact_as_settled_evidence(self):
        with self.assertRaises(ValueError):
            summarize(hardware_report(), require_settled=True)

    def test_summarizes_paired_window_idle_and_render_metrics(self):
        plan = hardware_report()
        summary = summarize(plan)
        self.assertEqual(summary["pairs"], 5)
        self.assertEqual(summary["gpui"]["startup_to_visible_window_ms"],
                         {"median": 30, "max": 50})
        self.assertEqual(summary["gpui"]["startup_to_render_trace_ms"],
                         {"median": 33, "max": 55})
        self.assertEqual(summary["baseline"]["idle_cpu_one_core_percent"],
                         {"median": 0.5, "max": 0.5})
        self.assertNotIn("startup_to_render_trace_ms", summary["baseline"])

    def test_rejects_missing_mismatched_under_sampled_or_nonfinite_trials(self):
        for case in range(5):
            plan = copy.deepcopy(hardware_report())
            if case == 0:
                plan["baseline"].pop()
            elif case == 1:
                plan["baseline"][0]["dpi"] = 120
            elif case == 2:
                plan["launch_order"][1] = "gpui-first"
            elif case == 3:
                plan["gpui"][0]["startup_to_visible_window_ms"] = float("nan")
            else:
                plan["gpui"].pop()
                plan["baseline"].pop()
                plan["launch_order"].pop()
            with self.subTest(case=case):
                with self.assertRaises(ValueError):
                    summarize(plan)


if __name__ == "__main__":
    unittest.main()
