"""Negative controls for the visual, performance and coverage gates."""

import base64
import json
import subprocess
from types import SimpleNamespace
from unittest.mock import patch

import quality_pair
import os
import tempfile
import unittest
from pathlib import Path

from playwright.sync_api import sync_playwright
from quality_performance import READY, shift_period, summarize
from quality_pixels import SHOTS, compare
from reference_history_scroll import check_history_wheel
from tools import qa_rust_coverage


class ProfileMerge(unittest.TestCase):
    def test_all_profiles_reach_llvm_even_above_windows_command_limit(self):
        with tempfile.TemporaryDirectory(prefix="coverage space ") as tmp:
            raw = Path(tmp) / "raw"
            raw.mkdir()
            for i in range(480):
                (raw / f"12345678901234567890_0-{1000+i}.profraw").touch()
            expected = sorted(raw.glob("*.profraw"))
            self.assertGreater(len(subprocess.list2cmdline(expected)), 32767)
            (raw / "ignored.txt").touch()
            (raw.parent / "build.profraw").touch()
            merged = raw.parent / "tests.profdata"
            with patch.object(qa_rust_coverage, "tool", return_value="llvm-profdata"), patch.object(
                qa_rust_coverage.subprocess, "run"
            ) as run:
                qa_rust_coverage.merge_profiles(raw, merged)
                run.assert_called_once()
                argv = run.call_args.args[0]
                self.assertTrue(run.call_args.kwargs["check"])
                self.assertEqual(run.call_args.kwargs["cwd"], raw)
                self.assertLess(len(subprocess.list2cmdline(argv)), 32767)
                self.assertEqual(argv[:5], ["llvm-profdata", "merge", "-sparse", "-o", merged])
                listing = Path(argv[argv.index("-f") + 1])
                names = listing.read_text(encoding="utf-8").splitlines()
                self.assertEqual([raw / name for name in names], expected)

    def test_empty_profiles_and_merge_errors_fail_the_gate(self):
        with tempfile.TemporaryDirectory() as tmp:
            raw = Path(tmp) / "raw"
            raw.mkdir()
            merged = raw.parent / "tests.profdata"
            with self.assertRaisesRegex(RuntimeError, "No test profiles"):
                qa_rust_coverage.merge_profiles(raw, merged)
            (raw / "1-1.profraw").touch()
            with patch.object(qa_rust_coverage, "tool", return_value="llvm-profdata"), patch.object(
                qa_rust_coverage.subprocess, "run", side_effect=subprocess.CalledProcessError(1, "merge")
            ), self.assertRaises(subprocess.CalledProcessError):
                qa_rust_coverage.merge_profiles(raw, merged)


class Measurements(unittest.TestCase):
    def test_cold_and_warmup_are_excluded(self):
        rows = [{"summary": n} for n in (600, 555, 7, 6, 500, 1, 10, 5, 8)]
        stats = summarize(rows)["summary"]
        self.assertEqual(stats["median_ms"], 7)
        self.assertEqual(stats["max_ms"], 500)
        self.assertEqual(stats["cold_ms"], 600)
        with self.assertRaises(ValueError):
            summarize(rows[:-1])


class InitialCapture(unittest.TestCase):
    def test_no_invented_reference_and_no_empty_capture(self):
        def capture(browser, web, out, delay):
            out.mkdir()
            for name in SHOTS:
                (out / name).write_bytes(name.encode())
            return {"metrics": {"summary": {"median_ms": 7}}}

        with tempfile.TemporaryDirectory() as tmp, patch.object(
            quality_pair, "sync_playwright"
        ) as pw, patch.object(quality_pair, "examine", side_effect=capture) as examine:
            pw.return_value.__enter__.return_value.chromium.launch.return_value.version = "test"
            args = SimpleNamespace(ipc_ms=0, initial=True, base_id=None, head_id="root",
                                   before=None, after=Path(tmp), output=Path(tmp) / "initial")
            quality_pair.run(args)
            examine.assert_called_once()
            report = json.loads((args.output / "performance.json").read_text(encoding="utf-8"))
            self.assertEqual(report["revisions"], ["root"])
            self.assertEqual(report["comparison"], "no-parent")
            self.assertEqual(set(report["screenshots"]), set(SHOTS))
            self.assertEqual(report["after"]["metrics"]["summary"]["median_ms"], 7)
            self.assertNotIn("before", report)
            self.assertNotIn("median_delta_ms", report)
            self.assertFalse((args.output / "pixels.json").exists())
            args.output = Path(tmp) / "missing"
            examine.side_effect = lambda *unused: {}
            with self.assertRaises(FileNotFoundError):
                quality_pair.run(args)
            args.base_id = args.head_id
            args.before = args.after
            for args.initial in (True, False):
                with self.assertRaises(ValueError):
                    quality_pair.run(args)


class VisualGate(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        pw = sync_playwright().start()
        cls.addClassCleanup(pw.stop)
        browser = pw.chromium.launch(
            executable_path=os.environ.get("ANALIZ_QA_BROWSER")
        )
        cls.addClassCleanup(browser.close)
        cls.page = browser.new_page()

    def test_history_wheel_scrolls_content_and_preserves_search_focus(self):
        page = self.page
        page.set_content("""
          <style>
            body { margin:0; height:200vh }
            nav { position:fixed; inset:0 auto 0 0; width:220px;
                  overflow-y:auto; overscroll-behavior:contain }
            nav div { height:200vh }
            input { position:absolute; top:130vh; left:300px }
          </style>
          <nav><div></div></nav><input type="search" id="changesSearch">""")
        search = page.locator("#changesSearch")
        search.focus()
        page.locator("nav").evaluate("rail => rail.scrollTop = 240")
        check_history_wheel(page, search)
        self.assertEqual(page.locator("nav").evaluate("rail => rail.scrollTop"), 240)
        self.assertTrue(search.evaluate("input => input === document.activeElement"))

    def test_shift_waits_for_pending_period_before_applying(self):
        self.page.set_content("""
          <form onsubmit="return false">
            <button data-shift="1" type="button"
              onclick="setTimeout(() => this.nextElementSibling.disabled=false, 150)">Shift</button>
            <button data-apply-filters disabled onclick="this.textContent='Done'">Apply</button>
          </form>""")
        shift_period(self.page.locator("form"))
        self.assertEqual(self.page.locator("[data-apply-filters]").inner_text(), "Done")

    def test_stale_partial_and_busy_summary_are_rejected(self):
        page = self.page
        page.set_content("""
            <div id="s1" aria-busy="true">
              <span class="metric-value">1&nbsp;568,00</span>
              <span class="metric-value">128</span>
            </div>
        """)
        page.evaluate("""window.referenceFilters = {scope:{
          from:'2024-02-05',to:'2024-02-08',organizations:['А','Б','В','Г']
        }}""")
        args = ["2024-02-05", "2024-02-08", 4, 1568, 128]
        self.assertFalse(page.evaluate(READY, args))
        page.evaluate("document.querySelector('#s1').setAttribute('aria-busy','false')")
        self.assertTrue(page.evaluate(READY, args))
        for index, wrong in ((0, "2024-02-01"), (2, 1), (3, 1500), (4, 100)):
            changed = args.copy()
            changed[index] = wrong
            self.assertFalse(page.evaluate(READY, changed))

    def png(self, width, color):
        encoded = self.page.evaluate(
            """([width,color])=>{
          const c=document.createElement("canvas");c.width=width;c.height=1;
          const ctx=c.getContext("2d");ctx.fillStyle=color;ctx.fillRect(0,0,1,1);
          return c.toDataURL().split(',')[1];
        }""",
            [width, color],
        )
        return base64.b64decode(encoded)

    def check_pair(self, path, approvals):
        for name, width, color in zip(
            SHOTS, (1, 1, 2), ("red", "blue", "red"), strict=True
        ):
            for label in ("before", "after"):
                folder = path / label
                folder.mkdir(exist_ok=True)
                image = (
                    self.png(1, "red") if label == "before" else self.png(width, color)
                )
                (folder / name).write_bytes(image)
        return compare(self.page, path, approvals)

    def test_color_size_and_exact_approval(self):
        with tempfile.TemporaryDirectory() as tmp:
            first = self.check_pair(Path(tmp), {})
            self.assertEqual([v["changed"] for v in first.values()], [0, 1, 1])
            self.assertEqual(
                [v["status"] for v in first.values()], ["same", "review", "review"]
            )
            pair = first[SHOTS[1]]["hashes"]
            nested = Path(tmp) / "approved"
            nested.mkdir()
            result = self.check_pair(nested, {SHOTS[1]: pair, SHOTS[2]: pair})
            self.assertEqual(result[SHOTS[1]]["status"], "approved")
            self.assertEqual(result[SHOTS[2]]["status"], "review")
            self.assertTrue((nested / "diff" / SHOTS[1]).is_file())
