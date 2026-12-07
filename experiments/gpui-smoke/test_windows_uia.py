import unittest

from report_windows_uia import report


def reading(pid, tabs=7, edits=1, descendants=12):
    return {"pid": pid, "native_window_pid": pid, "uia_root_pid": pid,
            "tabs_mask": tabs, "editable_controls": edits, "descendants": descendants}


class WindowsUiaTest(unittest.TestCase):
    def test_empty_gpui_tree_is_a_valid_negative_with_working_control(self):
        outcome = report({"gpui": reading(100, 0, 0, 0), "baseline": reading(200)})
        self.assertEqual(outcome["gpui"]["named_service_tabs"], [])
        self.assertEqual(outcome["gpui"]["editable_controls"], 0)
        self.assertEqual(outcome["baseline"]["named_service_tabs"],
                         ["Расписание", "БАРС", "Почта"])

    def test_invalid_comparison_is_not_a_valid_negative(self):
        for fault in ({"tabs_mask": 3}, {"uia_root_pid": 9}, {"descendants": -1},
                      {"native_window_pid": 9}, {"editable_controls": 30}):
            with self.subTest(fault=fault):
                with self.assertRaises(ValueError):
                    report({"gpui": reading(100, 0, 0, 0),
                            "baseline": reading(200) | fault})
