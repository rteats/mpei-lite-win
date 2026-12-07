"""Exercise the rolling GPUI release via its public publication boundary."""
from copy import deepcopy
import hashlib
from pathlib import Path
import tempfile
import unittest

from gpui_publish import ASSET, FILES, REPO, publish

OLD = "a" * 40
NEW = "b" * 40
V1 = "2026.12.07.61001"
V2 = "2026.12.07.61002"


def digest(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


class Fixture:
    def __init__(self):
        self.tag = OLD
        self.head = NEW
        self.release = {"id": 1, "tag_name": "latest", "body": "Version: " + V1}
        self.assets = {1: self.asset(1, ASSET, b"Win32 before cutover")}
        self.seq = 1
        self.mutations = 0
        self.cut = None
        self.corrupt = False

    @staticmethod
    def asset(i, name, data):
        return {"id": i, "name": name, "state": "uploaded", "digest": digest(data)}

    def find(self, name):
        return next((a for a in self.assets.values() if a["name"] == name), None)

    def call(self, method, path, *, fields=None, upload=None):
        root = f"repos/{REPO}"
        if method == "GET":
            match path:
                case p if p == root + "/git/ref/heads/main":
                    return {"object": {"sha": self.head}}
                case p if p == root + "/releases/tags/latest":
                    return deepcopy(self.release)
                case p if p == root + "/releases/1/assets?per_page=100":
                    return deepcopy(list(self.assets.values()))
                case p if p == root + "/git/ref/tags/latest":
                    return {"object": {"sha": self.tag, "type": "commit"}}
                case _:
                    raise AssertionError(path)
        result = None
        if method == "POST" and path.startswith(f"https://uploads.github.com/{root}/releases/1/assets?name="):
            name = path.split("?name=")[1]
            assert not self.find(name)
            self.seq += 1
            result = self.asset(self.seq, name, b"corrupt" if self.corrupt else upload.read_bytes())
            self.assets[self.seq] = result
        elif method == "PATCH" and path.startswith(root + "/releases/assets/"):
            assert not self.find(fields["name"])
            self.assets[int(path.split("/")[-1])]["name"] = fields["name"]
        elif method == "DELETE" and path.startswith(root + "/releases/assets/"):
            del self.assets[int(path.split("/")[-1])]
        elif method == "PATCH" and path == root + "/git/refs/tags/latest":
            assert fields["sha"] == self.head
            self.tag = fields["sha"]
        elif method == "PATCH" and path == root + "/releases/1":
            self.release.update(fields)
            result = self.release
        else:
            raise AssertionError((method, path))
        self.mutations += 1
        if self.cut == self.mutations:
            raise OSError("interrupted after mutation")
        return deepcopy(result)


class PublishTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.paths = {}
        for name in FILES:
            path = Path(tmp.name) / name
            path.write_bytes(("sealed " + name).encode())
            self.paths[name] = path

    def execute(self, api, version=V2):
        publish(api, version, NEW, self.paths)

    def assert_released(self, api):
        self.assertEqual(api.tag, NEW)
        self.assertIn(f"Version: {V2}", api.release["body"])
        self.assertEqual({a["name"]: a["digest"] for a in api.assets.values()},
                         {n: digest(p.read_bytes()) for n, p in self.paths.items()})

    def test_explicit_cutover_installs_the_three_verified_files_only(self):
        api = Fixture()
        self.execute(api)
        self.assert_released(api)

    def test_recovers_exact_bundle_after_every_lost_mutation_response(self):
        clean = Fixture()
        self.execute(clean)
        for cut in range(1, clean.mutations + 1):
            with self.subTest(cut=cut):
                interrupted = Fixture()
                interrupted.cut = cut
                with self.assertRaisesRegex(OSError, "interrupted"):
                    self.execute(interrupted)
                # The old executable or the replacement remains available.
                valid = {digest(b"Win32 before cutover"), digest(self.paths[ASSET].read_bytes())}
                self.assertTrue(any(a["name"].endswith(ASSET) and a["digest"] in valid
                                    for a in interrupted.assets.values()))
                self.execute(interrupted)
                self.assert_released(interrupted)
                calls = interrupted.mutations
                self.execute(interrupted)
                self.assertEqual(calls, interrupted.mutations)

    def test_corrupt_upload_never_changes_the_live_executable_or_metadata(self):
        api = Fixture()
        original = deepcopy(api.find(ASSET))
        api.corrupt = True
        with self.assertRaisesRegex(ValueError, "digest"):
            self.execute(api)
        self.assertEqual(api.find(ASSET), original)
        self.assertEqual(api.tag, OLD)
        self.assertIn(f"Version: {V1}", api.release["body"])
        self.assertIsNone(api.find("update.json"))

    def test_stale_commit_or_older_version_cannot_mutate_the_release(self):
        api = Fixture()
        api.head = OLD
        with self.assertRaisesRegex(ValueError, "no longer main"):
            self.execute(api)
        self.assertEqual(api.mutations, 0)
        api.head = NEW
        with self.assertRaisesRegex(ValueError, "unknown or newer"):
            self.execute(api, "2026.12.07.61000")
        self.assertEqual(api.mutations, 0)

    def test_retry_replaces_an_incomplete_github_upload_placeholder(self):
        api = Fixture()
        staged = f"mpei-stage-{V2}-{ASSET}"
        api.seq += 1
        api.assets[api.seq] = dict(id=api.seq, name=staged, state="starter", digest=None)
        self.execute(api)
        self.assert_released(api)

    def test_old_run_cannot_overwrite_a_newer_staged_bundle(self):
        api = Fixture()
        api.seq += 1
        api.assets[api.seq] = api.asset(api.seq, f"mpei-stage-2026.12.07.61003-{ASSET}", b"newer")
        with self.assertRaisesRegex(ValueError, "newer GPUI release"):
            self.execute(api)
        self.assertEqual(api.mutations, 0)

    def test_only_retains_a_gpui_test_download_when_requested(self):
        api = Fixture()
        publish(api, V2, NEW, self.paths, retain_starter=True)
        starter = api.find(f"MPEI-Lite-Win-Test-{V2}.exe")
        self.assertEqual(starter["digest"], digest(self.paths[ASSET].read_bytes()))
        self.assertTrue(all(digest(b"Win32 before cutover") != a.get("digest") for a in api.assets.values()))
        self.assertEqual(set(a["name"] for a in api.assets.values()),
                         {*FILES, f"MPEI-Lite-Win-Test-{V2}.exe"})


if __name__ == "__main__":
    unittest.main()
