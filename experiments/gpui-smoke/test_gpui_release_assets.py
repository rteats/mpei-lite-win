"""Contract tests for the offline GPUI release-bundle command."""
import hashlib
import json
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).with_name("gpui-release-assets.py")
VERSION = "2026.12.07.61001"
COMMIT = "0123456789abcdef0123456789abcdef01234567"


class ReleaseAssets(unittest.TestCase):
    def setUp(self):
        custody = tempfile.TemporaryDirectory()
        self.addCleanup(custody.cleanup)
        self.root = Path(custody.name)
        self.key = self.root / "key.pem"
        self.public = self.root / "public.der"
        self.exe = self.root / "built.exe"
        self.out = self.root / "bundle"
        self.openssl("genpkey", "-algorithm", "Ed25519", "-out", self.key)
        self.openssl("pkey", "-in", self.key, "-pubout", "-outform", "DER", "-out", self.public)
        self.public_hex = self.public.read_bytes()[12:].hex()
        self.make_image()

    def openssl(self, *args):
        return subprocess.run(["openssl", *args], check=True, capture_output=True)

    def make_image(self, version=VERSION, gui=2):
        header = bytearray(512)
        header[:2] = b"MZ"
        struct.pack_into("<I", header, 60, 128)
        header[128:132] = b"PE\0\0"
        struct.pack_into("<H", header, 132, 0x8664)
        struct.pack_into("<H", header, 148, 240)
        struct.pack_into("<H", header, 152, 0x20B)
        struct.pack_into("<H", header, 220, gui)
        self.exe.write_bytes(header + f"MPEI-GPUI-RELEASE:{version}:{COMMIT}:{self.public_hex}:END".encode())

    def build(self, expected_key=None):
        return subprocess.run(
            [sys.executable, SCRIPT, "--executable", self.exe, "--version", VERSION,
             "--commit", COMMIT, "--public-key", expected_key or self.public_hex,
             "--key-file", self.key, "--output", self.out], capture_output=True, text=True
        )

    def test_builds_authentic_exact_release_assets(self):
        result = self.build()
        self.assertEqual(result.returncode, 0, result.stderr)
        image = self.out / "MPEI-Lite-Win.exe"
        manifest = self.out / "update.json"
        signature = self.out / "update.json.sig"
        self.assertEqual(sorted(p.name for p in self.out.iterdir()),
                         ["MPEI-Lite-Win.exe", "update.json", "update.json.sig"])
        self.assertEqual(image.read_bytes(), self.exe.read_bytes())
        self.assertEqual(json.loads(manifest.read_bytes()), {
            "schema": 1, "version": VERSION, "commit": COMMIT,
            "asset": image.name, "platform": "windows-x64",
            "size": len(self.exe.read_bytes()), "sha256": hashlib.sha256(self.exe.read_bytes()).hexdigest(),
        })
        self.assertEqual(signature.stat().st_size, 64)
        self.openssl("pkeyutl", "-verify", "-rawin", "-pubin", "-keyform", "DER",
                     "-inkey", self.public, "-in", manifest, "-sigfile", signature)

    def test_refuses_unrelated_or_console_binary(self):
        for version, gui in ((VERSION + "1", 2), (VERSION, 3)):
            self.make_image(version, gui)
            result = self.build()
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("not the expected GPUI Windows GUI x64 build", result.stderr)
            self.assertFalse(self.out.exists())

    def test_refuses_signer_that_does_not_match_the_build(self):
        self.openssl("genpkey", "-algorithm", "Ed25519", "-out", self.key)
        result = self.build()
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse(self.out.exists())

    def test_does_not_overwrite_a_previous_good_bundle(self):
        first = self.build()
        self.assertEqual(first.returncode, 0, first.stderr)
        before = (self.out / "update.json.sig").read_bytes()
        result = self.build()
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual((self.out / "update.json.sig").read_bytes(), before)

    def test_publication_verifies_signed_dry_run_and_rejects_tampered_bytes(self):
        result = self.build()
        self.assertEqual(result.returncode, 0, result.stderr)
        args = [sys.executable, SCRIPT.with_name("gpui_publish.py"),
                "--bundle", self.out, "--version", VERSION, "--commit", COMMIT,
                "--public-key", self.public_hex]
        clean = subprocess.run(args, capture_output=True, text=True)
        self.assertEqual(clean.returncode, 0, clean.stderr)
        self.assertIn("(no writes)", clean.stdout)
        image = self.out / "MPEI-Lite-Win.exe"
        with image.open("ab") as file:
            file.write(b"x")
        tampered = subprocess.run(args, capture_output=True, text=True)
        self.assertNotEqual(tampered.returncode, 0)
        self.assertIn("Signed manifest does not describe", tampered.stderr)


if __name__ == "__main__":
    unittest.main()
