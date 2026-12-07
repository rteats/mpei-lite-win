import json
from pathlib import Path
import tempfile
import unittest

from license_inventory import assemble, parse_tree


class InventoryTest(unittest.TestCase):
    def make_inputs(self, root):
        def package(name, version, license_text, source, license_file=None):
            path = root / ("registry" if source else "app") / name
            path.mkdir(parents=True, exist_ok=True)
            return dict(
                name=name, version=version, license=license_text,
                source=source, license_file=license_file,
                manifest_path=str(path / "Cargo.toml"),
            )

        remote = "registry+https://github.com/rust-lang/crates.io-index"
        return [
            package("mpei-gpui-smoke", "0.1.0", None, None),
            package("runtime", "1.2.3", "MIT AND ISC", remote),
            package("build-helper", "0.0.1", None, remote, "COPYING"),
            package("linux-only", "2.0.0", "MIT", remote),
        ]

    def test_inventory_deduplicates_sorts_and_never_emits_cache_paths(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            packages = self.make_inputs(root)
            crate = root / "registry" / "runtime"
            (crate / "LICENSE-ISC").touch()
            (crate / "NOTICE").touch()
            (crate / "license_inventory.py").touch()
            packages[0]["license"] = "   "
            (root / "registry" / "build-helper" / "COPYING").touch()
            runtime = parse_tree(
                f"runtime v1.2.3 (*)\nmpei-gpui-smoke v0.1.0 ({root}/app/mpei-gpui-smoke)\n"
                "runtime v1.2.3"
            )
            full = runtime | parse_tree("build-helper v0.0.1 (proc-macro)")
            report = assemble(packages, runtime, full, root / "app")
            self.assertEqual(report, assemble(packages[::-1], runtime, full, root / "app"))
            normal = report["target_candidates"]
            self.assertEqual([x["name"] for x in normal], ["mpei-gpui-smoke", "runtime"])
            self.assertEqual(normal[0]["origin"], "first-party")
            self.assertEqual(normal[0]["review"], "missing-declaration")
            self.assertEqual(normal[1]["license"], "MIT AND ISC")
            self.assertEqual(normal[1]["notice_paths"], ["LICENSE-ISC", "NOTICE"])
            self.assertEqual(report["build_or_macro_only"][0]["review"], "file-only")
            self.assertNotIn(tmp, json.dumps(report))
            self.assertNotIn("linux-only", json.dumps(report))

    def test_rejects_malformed_or_ambiguous_metadata(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            packages = self.make_inputs(root)
            with self.assertRaises(ValueError):
                parse_tree("not a Cargo tree line")
            with self.assertRaises(ValueError):
                assemble(packages, {("not-resolved", "0.1.0")}, set(), root / "app")
            runtime = {("runtime", "1.2.3")}
            with self.assertRaises(ValueError):
                assemble([*packages, packages[1]], runtime, runtime, root / "app")

    def test_rejects_a_license_path_outside_its_crate(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            packages = self.make_inputs(root)
            packages[2]["license_file"] = "../../private.txt"
            (root / "private.txt").touch()
            key = {("build-helper", "0.0.1")}
            report = assemble(packages, key, key, root / "app")
            row = report["target_candidates"][0]
            self.assertEqual(row["notice_paths"], [])
            self.assertEqual(row["review"], "missing-license-file")
            self.assertNotIn("private.txt", json.dumps(report))


if __name__ == "__main__":
    unittest.main()
