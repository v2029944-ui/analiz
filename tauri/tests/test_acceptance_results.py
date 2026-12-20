"""Synthetic protocols only. No installer, workbook or network access."""

import hashlib
import io
import json
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path

from acceptance_results import FAILED, PASS, UNVERIFIED, verify


def discovery(*names):
    rows = [f"{name.split('.')[-1]} ({name}) ... ok" for name in names]
    return "\n".join(rows + ["", "-" * 70, f"Ran {len(names)} tests in 0.001s", "", "OK\n"])


class Acceptance(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.folder = Path(temp.name)
        self.plan = self.folder / "plan.json"
        self.report = self.folder / "report.json"
        self.identity = dict(sha="a" * 40, profile="parts-only", mode="S",
                             attempt="run-1", package_sha256="b" * 64)
        self.rules = {}
        self.records = {}
        self.names = ["suite.C.test_x", "suite.C.test_y"]
        self.rules["Q"] = dict(kind="unittest", expected=self.names)
        self.records["Q"] = dict(status="passed", exit_codes=[0])
        self.log("Q", discovery(*self.names))
        self.rules["02.03"] = dict(kind="excluded", expected="D-016")
        self.records["02.03"] = dict(status="excluded", decision="D-016")
        self.add("02.17", {"views": ["totals", "dynamics", "coincident"]}, manual=True)
        self.add("02.18", {"repeat": 190, "published": False})
        for key in ("11.01", "11.02", "11.03", "11.04",
                    "16.01", "16.02", "16.03", "16.04", "16.05", "16.06"):
            self.add(key, {"context": "full", "sheets": ["A", "B"]})
        for key in ["5.1-A", "5.1-B", "5.1-C"] + [f"15.{i:02}" for i in range(1, 18)]:
            self.add(key, {"context": {"clients": 2, "transport": "SMB"}})
        self.add("15.03", {"context": {"clients": 2, "transport": "SMB"}, "total": 190,
                           "full_transfer": 0, "full_rebuild": 0})
        self.save(self.plan, self.rules)

    def add(self, key, expected, manual=False):
        kind = "manual" if manual else "automatic"
        self.rules[key] = dict(kind=kind, expected=expected)
        proof = dict(confirmed_by="reviewer") if manual else dict(exit_codes=[0], n=1)
        self.records[key] = dict(status="passed", observed=expected.copy(), **proof)
        self.log(key, f"synthetic observation {key}")

    def log(self, key, text):
        path = self.folder / (key + ".log")
        data = text.encode()
        path.write_bytes(data)
        self.records[key].update(log=path.name, log_sha256=hashlib.sha256(data).hexdigest())

    def save(self, path, checks):
        path.write_text(json.dumps(dict(self.identity, checks=checks)), encoding="utf-8")

    def check(self, code, *messages, save=True):
        if save:
            self.save(self.report, self.records)
        with redirect_stdout(io.StringIO()) as output:
            result = verify(self.plan, self.report)
        text = output.getvalue()
        self.assertEqual(result, code, text)
        for message in messages:
            self.assertIn(message, text)

    def test_complete(self):
        self.check(PASS, "Q: passed", "02.17: passed (manual)", "02.03: excluded D-016")

    def test_missing_unreadable_and_duplicate_keys(self):
        self.check(UNVERIFIED, "report.json", save=False)
        for data in (b"{", b"\xff", b'{"Q":1,"Q":2}'):
            self.report.write_bytes(data)
            self.check(UNVERIFIED, "report.json", save=False)

    def test_empty_plan_and_missing_plan(self):
        self.save(self.plan, {})
        self.check(UNVERIFIED, "empty mandatory plan")
        self.plan.unlink()
        self.check(UNVERIFIED, "plan.json")

    def test_identity_including_same_sha_previous_attempt(self):
        for key, value in dict(sha="c"*40, profile="diagnostic", mode="P",
                               attempt="old", package_sha256=None).items():
            original = self.identity[key]
            self.identity[key] = value
            self.check(UNVERIFIED, key)
            self.identity[key] = original

    def test_missing_each_obligation(self):
        for key in list(self.records):
            with self.subTest(key=key):
                row = self.records.pop(key)
                self.check(UNVERIFIED, key, "missing record")
                self.records[key] = row

    def test_only_documented_exclusion(self):
        self.records["02.03"]["decision"] = "other"
        self.check(UNVERIFIED, "02.03", "D-016 required")
        self.records["02.03"]["decision"] = "D-016"
        self.records["02.17"] = self.records["02.03"]
        self.check(UNVERIFIED, "02.17", "not completed")

    def test_missing_log_and_changed_log(self):
        path = self.folder / "Q.log"
        path.write_bytes(b"OK")
        self.check(UNVERIFIED, "wrong log digest")
        path.unlink()
        self.check(UNVERIFIED, "missing log: Q.log")

    def test_missing_name_same_total(self):
        self.log("Q", discovery(self.names[0], "suite.C.test_unrelated"))
        self.check(UNVERIFIED, "missing=['suite.C.test_y']", "test_unrelated", "Q.log")

    def test_duplicate_and_missing(self):
        self.log("Q", discovery(self.names[0], self.names[0]))
        self.check(UNVERIFIED, "duplicate=['suite.C.test_x']", "missing=['suite.C.test_y']")

    def test_zero_or_false_count(self):
        for output in (discovery(), discovery(*self.names).replace("Ran 2", "Ran 9")):
            self.log("Q", output)
            self.check(UNVERIFIED, "Q.log")
        self.log("Q", discovery(*self.names))
        for value in (0, False, -1, "1"):
            self.records["02.18"]["n"] = value
            self.check(UNVERIFIED, "02.18", "no executions")

    def test_verbose_lines_must_be_exact(self):
        for verdict in ("skipped 'reason'", "FAIL (expected ok)", "\nother ... ok", "ERROR"):
            self.log("Q", discovery(*self.names).replace("... ok", "... " + verdict, 1))
            self.check(UNVERIFIED, "Q.log")
        self.log("Q", discovery(*self.names).removesuffix("OK\n"))
        self.check(UNVERIFIED, "Q.log")

    def test_cancelled_skipped_and_unknown(self):
        for status in ("cancelled", "skipped", "ignored", "unknown", None):
            self.records["Q"]["status"] = status
            self.check(UNVERIFIED, "not completed", "Q.log")

    def test_failure_before_success(self):
        self.records["Q"]["exit_codes"] = [2, 0]
        self.check(UNVERIFIED, "unsuccessful process: [2, 0]")
        self.records["Q"]["status"] = "failed"
        self.check(FAILED, "FAILED Q")
        self.assertEqual(self.records["Q"]["exit_codes"], [2, 0])

    def test_unconfirmed_manual(self):
        self.records["02.17"]["confirmed_by"] = " "
        self.check(UNVERIFIED, "manual confirmation")

    def test_archive_scope_and_missing_sheet(self):
        self.records["16.06"]["observed"]["context"] = "small"
        self.records["11.01"]["observed"]["sheets"] = ["A"]
        self.check(FAILED, "UNVERIFIED 16.06", "FAILED 11.01")

    def test_correct_total_does_not_hide_wrong_transport_or_full_work(self):
        for field, wrong in (("transport", "mock"), ("clients", 1)):
            actual = self.rules["15.03"]["expected"].copy()
            actual["context"] = dict(actual["context"], **{field: wrong})
            self.records["15.03"]["observed"] = actual
            self.check(UNVERIFIED, "15.03", "wrong execution context")
        for field in ("full_transfer", "full_rebuild"):
            actual = self.rules["15.03"]["expected"].copy()
            actual[field] = 1
            self.records["15.03"]["observed"] = actual
            self.check(FAILED, "FAILED 15.03")
        del actual["full_rebuild"]
        self.check(UNVERIFIED, "incomplete or unexpected observations")

    def test_multiple_discoveries_need_one_code_each(self):
        self.log("Q", discovery(self.names[0]) + discovery(self.names[1]))
        self.check(UNVERIFIED, "exit code count")
        self.records["Q"]["exit_codes"] = [0, 0]
        self.check(PASS, "Q: passed")
        self.records["Q"]["exit_codes"] = [0, 0, 0]
        self.check(UNVERIFIED, "exit code count")

    def test_no_unknown_or_contradictory_fields(self):
        self.records["Q"]["skipped"] = ["suite.C.test_y"]
        self.check(UNVERIFIED, "unexpected or missing fields")
        del self.records["Q"]["skipped"]
        self.records["extra"] = self.records["Q"]
        self.check(UNVERIFIED, "unexpected ID")

    def test_boolean_exit_code_is_not_success(self):
        self.records["Q"]["exit_codes"] = [False]
        self.check(UNVERIFIED, "invalid exit codes")
