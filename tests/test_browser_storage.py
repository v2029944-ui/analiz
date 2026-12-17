"""Verify storage failure and recovery in a disposable Chromium context."""

import json
import unittest
from pathlib import Path

from browser_source import browser_source
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
URL = "https://storage.test/"
KEY = "work-reports-local-json-v1"
SETTINGS = {"orgNames": ["A", "B", "C", "D"], "groups": [], "catalog": []}
REPORT = {
    "id": "test-day",
    "type": "day",
    "start": "2025-01-01",
    "end": "2025-01-01",
    "organizations": ["A"],
    "rows": [{"work": "Обслуживание", "organization": "A", "count": 1, "amount": 10}],
    "warnings": [],
}
FAILED_OPEN = """
Object.defineProperty(window, 'indexedDB', {value:{
  open(){throw new Error('test: IndexedDB could not open');}
}});
"""
NO_INDEXED_DB = """
for(let owner=window;owner;owner=Object.getPrototypeOf(owner)){
  if(Object.hasOwn(owner,'indexedDB'))delete owner.indexedDB;
}
"""


class BrowserStorage(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.playwright = sync_playwright().start()
        cls.browser = cls.playwright.chromium.launch(
            executable_path="/usr/bin/chromium"
        )

    @classmethod
    def tearDownClass(cls):
        cls.browser.close()
        cls.playwright.stop()

    def setUp(self):
        context = self.browser.new_context()
        self.addCleanup(context.close)
        self.page = context.new_page()
        self.page.route(
            URL,
            lambda route: route.fulfill(
                content_type="text/html",
                body=browser_source(ROOT / "index.html"),
            ),
        )

    def open(self, script="", local_data=None):
        if local_data is not None:
            script = (
                f"localStorage.setItem({json.dumps(KEY)},{json.dumps(local_data)});\n"
                + script
            )
        if script:
            self.page.add_init_script(script)
        self.page.goto(URL)
        self.page.evaluate("window.appReady")

    def assert_writes_blocked(self):
        outcomes = self.page.evaluate(
            """async settings => {
          const attempts = [
            () => saveSettings(settings),
            () => storeReports([]),
            () => storeAllData([], settings)
          ];
          const results = [];
          for(const write of attempts){
            try{await write();results.push(null);}
            catch(error){results.push(error.message);}
          }
          return results;
        }""",
            SETTINGS,
        )
        self.assertTrue(
            all(reason and "Запись заблокирована" in reason for reason in outcomes),
            outcomes,
        )

    def test_unreadable_fallback_is_preserved(self):
        raw = "{invalid JSON"
        self.open(FAILED_OPEN, local_data=raw)
        self.assert_writes_blocked()
        self.assertEqual(
            self.page.evaluate("key => localStorage.getItem(key)", KEY), raw
        )
        self.assertIn("запасное хранилище", self.page.locator("#flash").text_content())

    def test_valid_fallback_is_read_only_after_indexed_db_failure(self):
        raw = json.dumps(
            {"reports": [REPORT], "settings": SETTINGS}, ensure_ascii=False
        )
        self.open(FAILED_OPEN, local_data=raw)
        self.assertEqual(
            self.page.evaluate("state.reports.map(report => report.id)"), [REPORT["id"]]
        )
        self.assert_writes_blocked()
        self.assertEqual(
            self.page.evaluate("key => localStorage.getItem(key)", KEY), raw
        )
        self.assertIn(
            "Запись заблокирована", self.page.locator("#storageModeInfo").text_content()
        )

    def test_failed_indexed_db_settings_read_cannot_publish_half_a_snapshot(self):
        self.open()
        self.page.evaluate(
            "data => storeAllData([data.report], data.settings)",
            {"report": REPORT, "settings": SETTINGS},
        )
        self.page.evaluate("window.name='fail-setting-read'")
        self.page.add_init_script("""
        if(window.name==='fail-setting-read'){
          const read=IDBObjectStore.prototype.get;
          IDBObjectStore.prototype.get=function(key){
            if(this.name==='settings')throw new Error('test: settings read failed');
            return read.call(this,key);
          };
        }
        """)
        self.page.reload()
        self.page.evaluate("window.appReady")
        self.assertEqual(self.page.evaluate("state.reports"), [])
        self.assert_writes_blocked()
        self.assertIsNone(self.page.evaluate("key => localStorage.getItem(key)", KEY))
        self.page.evaluate("window.name=''")
        self.page.reload()
        self.page.evaluate("window.appReady")
        self.assertEqual(
            self.page.evaluate("state.reports.map(report => report.id)"), [REPORT["id"]]
        )

    def test_fallback_is_writable_when_browser_has_no_indexed_db(self):
        self.open(NO_INDEXED_DB)
        self.assertFalse(self.page.evaluate("'indexedDB' in window"))
        self.page.evaluate(
            "data => storeAllData([data.report], data.settings)",
            {"report": REPORT, "settings": SETTINGS},
        )
        self.page.reload()
        self.page.evaluate("window.appReady")
        self.assertEqual(self.page.evaluate("state.reports"), [REPORT])
        self.assertEqual(self.page.evaluate("state.settings"), SETTINGS)
