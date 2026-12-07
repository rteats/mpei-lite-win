import hashlib
from pathlib import Path
import struct
import tempfile
import unittest

from check_windows_gui import report


def pe_header(subsystem, machine=0x8664):
    # Minimal header bytes only. No executable code or complete PE sections.
    header = bytearray(256)
    header[:2] = b"MZ"
    struct.pack_into("<I", header, 60, 64)
    header[64:68] = b"PE\0\0"
    struct.pack_into("<H", header, 68, machine)
    struct.pack_into("<H", header, 84, 112)
    struct.pack_into("<H", header, 88, 0x20B)
    struct.pack_into("<H", header, 88 + 68, subsystem)
    return bytes(header)


class GuiExecutableTest(unittest.TestCase):
    def test_x64_gui_reports_subsystem_and_exact_bytes(self):
        with tempfile.TemporaryDirectory() as folder:
            exe = Path(folder) / "Schedule.exe"
            exe.write_bytes(pe_header(2))
            self.assertEqual(report(exe), {
                "binary": "Schedule.exe", "machine": "x86_64", "subsystem": 2,
                "sha256": hashlib.sha256(pe_header(2)).hexdigest(),
            })

    def test_rejects_console_truncated_and_other_architecture(self):
        with tempfile.TemporaryDirectory() as folder:
            exe = Path(folder) / "Schedule.exe"
            for data, message in (
                (pe_header(3), "expected Windows GUI subsystem 2, found 3"),
                (pe_header(2)[:157], "not a complete Windows x64 optional header"),
                (pe_header(2, 0xAA64), "not a complete Windows x64 optional header"),
                (b"\x7fELF", "not a Windows executable"),
            ):
                with self.subTest(message=message):
                    exe.write_bytes(data)
                    with self.assertRaisesRegex(ValueError, message):
                        report(exe)


if __name__ == "__main__":
    unittest.main()
