"""Run directly with Python 3, outside the regular desktop test matrix."""
import tempfile
import time
import unittest
import zipfile
from pathlib import Path

import manual_import_load as fixture


class PhysicalWorkbook(unittest.TestCase):
    def test_coverage_and_markers(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for width in (2048, 2049, 3000, 10000, 10001):
                result = fixture.generate(root / f"{width}.xlsx", 4, False, 1, list("ABCD"), width)
                self.assertEqual(result["columns"], width)
                self.assertEqual(result["quantity"], 4)
                self.assertEqual(result["amount"], 9)
            self.assertEqual(fixture.column(10000), "NTP")
            dense = fixture.generate(root / "dense.xlsx", 4, True, 1, list("ABCD"))
            self.assertEqual(dense["dataCells"], 40000)
            self.assertEqual(dense["density"], 1)
            self.assertEqual(dense["last"]["NTP9"], "3")
            self.assertEqual(dense["last"]["GJH9"], "1")
            self.assertEqual(dense["last"]["BZT9"], "42052")
            self.assertTrue(dense["last"]["BZU9"])
            narrow = fixture.generate(root / "three.xlsx", 4, True, 1, list("ABCD"), 3000)
            self.assertEqual(narrow["dataCells"], 12000)
            self.assertEqual(narrow["density"], 1)
            self.assertEqual(narrow["last"], {"BZT9": "42052", "BZU9": "Вид 1, м",
                                              "CRD9": "1", "DKJ9": "3"})
            with self.assertRaisesRegex(ValueError, "generation budget"):
                fixture.generate(root / "too-large.xlsx", 30000, True, 1, list("ABCD"), 3000)
            self.assertFalse((root / "too-large.xlsx").exists())

    def test_dimension_is_not_coverage(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            fixture.generate(root / "valid.xlsx", 4, False, 1, list("ABCD"))
            with zipfile.ZipFile(root / "valid.xlsx") as src:
                xml = src.read(fixture.SHEET)
            for missing in (False, True):
                patch = xml.replace(b"<sheetData>", b'<dimension ref="A1:NTP9"/><sheetData>')
                if missing:
                    patch = patch.replace(b'<c r="NTP9"><v>3</v></c>', b'')
                with zipfile.ZipFile(root / "check.xlsx", "w") as z:
                    z.writestr(fixture.SHEET, patch)
                def check():
                    return fixture.inspect(root / "check.xlsx", 4, False, 1, list("ABCD"), 10000,
                                           time.monotonic() + 10)
                if missing:
                    with self.assertRaises((KeyError, ValueError)):
                        check()
                else:
                    self.assertLess(check()["density"], 0.01)


if __name__ == "__main__":
    unittest.main()
