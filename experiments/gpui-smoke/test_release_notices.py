"""Contract checks for the same notice validation used by the release workflow."""

import hashlib
import json
from pathlib import Path
import tempfile
import unittest
import zipfile

from check_release_notices import check


class ReleaseNoticesTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.archive = Path(directory.name) / "notices.zip"
        checksum = "a" * 64
        self.lock = (f'[[package]]\nname = "sample"\nversion = "1.0.0"\n'
                     f'source = "registry+https://github.com/rust-lang/crates.io-index"\n'
                     f'checksum = "{checksum}"\n').encode()
        self.graph = {("sample", "1.0.0")}
        source = "https://static.crates.io/crates/sample/sample-1.0.0.crate"
        notice = b"Sample license.\n"
        appendix = f"text/{hashlib.sha256(notice).hexdigest()}.txt"
        manifest = {
            "cargo_lock_sha256": hashlib.sha256(self.lock).hexdigest(),
            "packages": [{"package": "sample", "version": "1.0.0", "source": source,
                          "source_sha256": checksum, "files": {"LICENSE": appendix}}],
        }
        with zipfile.ZipFile(self.archive, "w") as archive:
            archive.writestr("NOTICE.txt", source)
            archive.writestr("packages.json", json.dumps(manifest))
            archive.writestr(appendix, notice)

    def test_windows_checkout_accepts_the_same_locked_notices(self):
        check(self.archive, self.lock.replace(b"\n", b"\r\n"), self.graph)

    def test_content_change_still_rejects_the_notice_bundle_on_windows(self):
        stale = self.lock.replace(b"1.0.0", b"1.0.1").replace(b"\n", b"\r\n")
        with self.assertRaisesRegex(ValueError, "different Cargo.lock"):
            check(self.archive, stale, {("sample", "1.0.1")})
