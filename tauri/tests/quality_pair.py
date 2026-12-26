"""Run one test harness against two locally prepared Preview bundles."""

import argparse
import json
import os
import platform
import unittest
from pathlib import Path
from unittest.mock import patch

from playwright.sync_api import sync_playwright
from quality_performance import benchmark
from quality_pixels import SHOTS, compare, digest
from test_period_dynamics_browser import ROOT, PeriodDynamics

HERE = Path(__file__).resolve().parent
FIXTURES = [
    ROOT / "tests/fixtures" / name
    for name in (
        "calendar-transport.js",
        "report-calendar.js",
        "period-dynamics-desktop.js",
    )
]
SCENES = (
    "test_comparison_paths_legends_csv_print_widths_and_return_to_totals",
    "test_equal_values_keep_each_period_line_visible",
)


def suite_for(browser, web):
    # Keep the inputs, tests and browser identical. Only the compiled UI varies.
    class Capture(PeriodDynamics):
        @classmethod
        def setUpClass(cls):
            cls.output = web
            cls.browser = browser

    return Capture


def examine(browser, web, out, delay, *, historical=False):
    if not (web / "index.html").is_file():
        raise FileNotFoundError(f"Run prepare:frontend first: {web}")
    out.mkdir()
    case = suite_for(browser, web)
    case.historical = historical
    case.setUpClass()
    page = browser.new_page(viewport={"width": 1440, "height": 1050})
    try:
        performance = benchmark(
            page, FIXTURES, case(SCENES[0]).serve, delay, historical=historical
        )
        runtime = page.evaluate("""() => ({
            userAgent:navigator.userAgent, locale:navigator.language, scale:devicePixelRatio,
            viewport:[innerWidth,innerHeight], timezone:Intl.DateTimeFormat().resolvedOptions().timeZone,
            fonts:[...document.fonts].map(font=>[font.family,font.weight,font.status])
        })""")
    finally:
        page.close()
    with patch.dict(os.environ, PERIOD_DYNAMICS_SCREENSHOTS=str(out)):
        suite = unittest.TestSuite(case(name) for name in SCENES)
        result = unittest.TextTestRunner(verbosity=2).run(suite)
        if not result.wasSuccessful() or result.skipped:
            raise RuntimeError(f"Screenshot scenarios failed for {web}")
    return {"runtime": runtime, "metrics": performance}


def run(args):
    if args.ipc_ms < 0 or args.ipc_ms > 100:
        raise ValueError("Use 0..100 ms of synthetic IPC delay")
    if args.initial:
        if args.before or args.base_id:
            raise ValueError("An initial capture takes only one revision")
    elif not args.before or not args.base_id or args.head_id == args.base_id:
        raise ValueError("Comparison requires two different revisions")
    args.output.mkdir(parents=True, exist_ok=False)
    data = {
        "revisions": [args.head_id] if args.initial else [args.base_id, args.head_id],
        "system": platform.platform(),
        "synthetic_ipc_delay_ms": args.ipc_ms,
        "http_cache": "disabled by Playwright routing",
        "fixtures": {p.name: digest(p.read_bytes()) for p in FIXTURES},
    }
    with sync_playwright() as pw:
        browser = pw.chromium.launch(
            executable_path=os.environ.get("ANALIZ_QA_BROWSER")
        )
        data["browser"] = browser.version
        if args.initial:
            folder = args.output / "after"
            data["after"] = examine(browser, args.after.resolve(), folder, args.ipc_ms)
            data["comparison"] = "no-parent"
            data["screenshots"] = {name: digest((folder / name).read_bytes()) for name in SHOTS}
            (args.output / "performance.json").write_text(
                json.dumps(data, indent=2, ensure_ascii=False), encoding="utf-8"
            )
            browser.close()
            return
        for side, web in (("before", args.before), ("after", args.after)):
            data[side] = examine(
                browser, web.resolve(), args.output / side, args.ipc_ms, historical=side == "before"
            )
        data["median_delta_ms"] = {
            key: round(
                value["median_ms"] - data["before"]["metrics"][key]["median_ms"], 2
            )
            for key, value in data["after"]["metrics"].items()
        }
        report = json.dumps(data, indent=2, ensure_ascii=False)
        (args.output / "performance.json").write_text(report, encoding="utf-8")
        print("Median differences (ms):", data["median_delta_ms"])
        approvals = json.loads(
            (HERE / "visual-approvals.json").read_text(encoding="utf-8")
        )
        results = compare(browser.new_page(), args.output, approvals)
        browser.close()
    print(json.dumps(results, indent=2))
    if any(item["status"] == "review" for item in results.values()):
        print("Review the images and exact hash pairs in pixels.json")
        raise SystemExit(3)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--initial", action="store_true")
    parser.add_argument("--before", type=Path)
    parser.add_argument("--after", type=Path, required=True)
    parser.add_argument("--base-id")
    parser.add_argument("--head-id", required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--ipc-ms", type=int, default=0)
    run(parser.parse_args())
