"""Load the real linked files, with the app's local policy and no web server."""

import json
import os
import unittest
from pathlib import Path
from urllib.parse import urlsplit

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
FILES = {
    "index.html",
    "tauri/browser.css",
    "tauri/browser-xlsx.js",
    "tauri/browser-app.js",
}


class BrowserAssets(unittest.TestCase):
    def test_offline_entry_loads_local_code_styles_and_xlsx_under_csp(self):
        config = json.loads((ROOT / "tauri/src-tauri/tauri.conf.json").read_text())
        policy = config["app"]["security"]["csp"]
        loaded, blocked, errors = set(), [], []

        def serve(route):
            url = urlsplit(route.request.url)
            name = url.path.lstrip("/")
            if url.hostname != "assets.local.test" or name not in FILES:
                blocked.append(route.request.url)
                route.abort()
                return
            loaded.add(name)
            route.fulfill(
                path=ROOT / name,
                headers={"Content-Security-Policy": policy},
            )

        with sync_playwright() as pw:
            browser = pw.chromium.launch(
                executable_path=os.environ.get("ANALIZ_QA_BROWSER")
            )
            try:
                page = browser.new_page()
                page.route("**/*", serve)
                page.on("pageerror", lambda error: errors.append(str(error)))
                page.goto("https://assets.local.test/index.html")
                self.assertSetEqual(loaded, FILES)
                self.assertEqual(blocked, [])
                page.wait_for_function("!!window.appReady")
                page.evaluate("window.appReady")
                self.assertEqual(page.evaluate("typeof window.XLSX.read"), "function")
                self.assertTrue(page.locator("#dashboard").is_visible())
                self.assertTrue(page.evaluate("document.fonts.size > 0"))
                self.assertEqual(errors, [])
            finally:
                browser.close()
