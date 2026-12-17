"""Chromium checks for standalone selects and the prepared desktop updater."""

import subprocess
import tempfile
import unittest
from mimetypes import guess_type
from pathlib import Path
from urllib.parse import urlsplit

from browser_source import browser_source
from playwright.sync_api import expect, sync_playwright

ROOT = Path(__file__).resolve().parents[1]


class SelectsUpdates(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        build = tempfile.TemporaryDirectory()
        cls.addClassCleanup(build.cleanup)
        cls.output = Path(build.name).resolve()
        subprocess.run(
            [
                "node",
                "-e",
                'require("./tauri/prepare.cjs").prepare({output:process.argv[1]})',
                str(cls.output),
            ],
            cwd=ROOT,
            check=True,
        )
        playwright = sync_playwright().start()
        cls.addClassCleanup(playwright.stop)
        cls.browser = playwright.chromium.launch(executable_path="/usr/bin/chromium")
        cls.addClassCleanup(cls.browser.close)

    def setUp(self):
        self.context = self.browser.new_context(
            viewport={"width": 390, "height": 900}, is_mobile=True, has_touch=True
        )
        self.addCleanup(self.context.close)
        self.page = self.context.new_page()
        self.errors = []
        self.page.on("pageerror", lambda error: self.errors.append(str(error)))

    def tearDown(self):
        self.assertEqual(self.errors, [])

    def serve_desktop(self, route):
        name = urlsplit(route.request.url).path.lstrip("/") or "index.html"
        path = (self.output / name).resolve()
        if self.output not in path.parents or not path.is_file():
            route.abort()
            return
        route.fulfill(
            path=path, content_type=guess_type(path)[0] or "application/octet-stream"
        )

    def updates(self):
        self.page.route("https://desktop.local.test/**", self.serve_desktop)
        self.page.add_init_script("""{
          window.downloads=0;window.failSignature=false;window.confirm=async()=>false;
          window.__TAURI__={core:{Channel:class{},invoke:async cmd=>{
            if(cmd==='updater_configured')return true;
            if(cmd==='shared_workspace_status')return {mode:'personal',pending:false,available:true,workspace_token:'test'};
            if(cmd==='native_read_revision')return 1;
            if(cmd==='native_settings_bootstrap')return {revision:1,org_names:['А','Б','В','Г'],reports:0,groups:0};
            if(cmd==='native_analysis_index_page')return {processed:0,done:true,next:null};
            if(cmd==='native_analysis_index_type')return 0;
            if(cmd==='unified_period_options')return {rows:[],min:null,max:null,next:null};
            return null;
          }},dialog:{open:async()=>null,save:async()=>null},app:{getVersion:async()=>'0.1.0'},updater:{check:async()=>({
            version:'0.2.0',currentVersion:'0.1.0',body:'Описание <em>версии</em>',close:async()=>{},
            downloadAndInstall:async callback=>{
                downloads++;
                if(window.failSignature)throw Error('Invalid signature');
                callback({event:'Finished'});
            }
          })}};
        }""")
        self.page.goto("https://desktop.local.test/")
        self.assertTrue(self.page.evaluate("window.appReady"))
        self.wait_for_update_status()

    def wait_for_update_status(self):
        expect(self.page.locator("#appUpdateStatus")).to_contain_text("Доступна версия")

    def test_native_and_multiple_selects_share_geometry_and_work_with_keyboard(self):
        self.page.route(
            "https://selects.test/",
            lambda route: route.fulfill(
                content_type="text/html", body=browser_source(ROOT / "index.html")
            ),
        )
        self.page.goto("https://selects.test/")
        self.page.evaluate("window.appReady")
        expect(self.page.locator("#appUpdateNotice")).to_have_count(0)
        for width in [320, 390, 1024]:
            self.page.set_viewport_size({"width": width, "height": 900})
            for theme in ["light", "dark"]:
                self.page.evaluate(
                    "(theme)=>document.documentElement.dataset.theme=theme", theme
                )
                styles = self.page.evaluate("""() => {
                    const selectors = ['#periodType', '#orgFilter summary', '#categoryFilter .category-filter-control'];
                    return selectors.map(selector => {
                        const node = document.querySelector(selector);
                        const s = getComputedStyle(node);
                        return [s.fontSize,s.borderRadius,s.borderColor,s.backgroundColor,node.getBoundingClientRect().height];
                    });
                }""")
                self.assertEqual(styles[0], styles[1])
                self.assertEqual(styles[0], styles[2])
                self.assertTrue(
                    self.page.evaluate(
                        "document.documentElement.scrollWidth<=innerWidth"
                    )
                )
        self.page.locator("#periodType").click()
        self.page.keyboard.press("End")
        self.page.keyboard.press("Enter")
        expect(self.page.locator("#periodType")).to_have_value("day")
        self.page.locator("#orgFilter summary").click()
        checkbox = self.page.locator("#orgFilter input").first
        was_checked = checkbox.is_checked()
        checkbox.focus()
        self.page.keyboard.press("Space")
        self.assertNotEqual(checkbox.is_checked(), was_checked)
        self.page.keyboard.press("Escape")
        self.assertFalse(
            self.page.locator("#orgFilter details").evaluate("node=>node.open")
        )

    def test_notice_deferral_badge_and_plain_text_notes(self):
        self.updates()
        notice = self.page.locator("#appUpdateNotice")
        badge = self.page.locator("#refSettings #appUpdateBadge")
        expect(notice).to_be_visible()
        expect(badge).to_be_visible()
        self.page.locator("#noticeWhatsNew").click()
        expect(self.page.locator("#appUpdateNotes")).to_contain_text("<em>версии</em>")
        expect(self.page.locator("#appUpdateNotes em")).to_have_count(0)
        self.page.keyboard.press("Escape")
        self.page.locator("#deferAppUpdate").click()
        expect(notice).to_be_hidden()
        self.page.reload()
        self.assertTrue(self.page.evaluate("window.appReady"))
        self.wait_for_update_status()
        expect(notice).to_be_hidden()
        expect(badge).to_be_visible()
        self.page.locator("#refSettings").click()
        self.page.locator("#checkAppUpdate").click()
        expect(notice).to_be_visible()
        self.page.locator("#noticeInstallUpdate").click()
        expect(self.page.locator("#noticeInstallUpdate")).to_be_enabled()
        self.assertEqual(self.page.evaluate("downloads"), 0)

    def test_update_blocks_saves_and_active_import_then_requires_confirmation(self):
        self.updates()
        install = self.page.locator("#noticeInstallUpdate")
        self.page.evaluate("window.tauriOperations.saves=1")
        install.click()
        expect(self.page.locator("#appUpdateNoticeStatus")).to_contain_text(
            "завершения сохранения"
        )
        self.assertEqual(self.page.evaluate("downloads"), 0)
        self.page.evaluate("window.tauriOperations.saves=0;state.excelImports=1")
        install.click()
        expect(self.page.locator("#appUpdateNoticeStatus")).to_contain_text(
            "Завершите импорт"
        )
        self.assertEqual(self.page.evaluate("downloads"), 0)
        self.page.evaluate("state.excelImports=0;window.confirm=async()=>true")
        install.click()
        self.page.wait_for_function("downloads===1&&!state.appUpdating")

    def test_update_failure_is_visible_in_analytics_not_only_hidden_settings(self):
        self.updates()
        expect(self.page.locator("#s1")).to_be_visible()
        expect(self.page.locator("#onlineUpdates")).to_be_hidden()
        self.page.evaluate("state.excelImports=1")
        self.page.locator("#noticeInstallUpdate").click()
        expect(self.page.locator("#appUpdateNotice")).to_be_visible()
        status = self.page.locator("#appUpdateNoticeStatus")
        expect(status).to_be_visible()
        expect(status).to_contain_text("Завершите импорт")
        self.page.evaluate(
            "state.excelImports=0;window.failSignature=true;window.confirm=async()=>true"
        )
        self.page.locator("#noticeInstallUpdate").click()
        expect(status).to_be_visible()
        expect(status).to_contain_text("Invalid signature")
        self.assertFalse(self.page.evaluate("state.appUpdating"))

    def test_long_native_options_and_update_notice_fit_phone(self):
        self.updates()
        for width in [320, 390]:
            self.page.set_viewport_size({"width": width, "height": 900})
            self.page.locator(
                '[data-period-selection] option[value="week:single"]'
            ).evaluate(
                "node=>node.textContent='Очень длинное название отчётного периода для проверки переноса и границ'"
            )
            self.assertTrue(
                self.page.evaluate("document.documentElement.scrollWidth<=innerWidth")
            )
            expect(self.page.locator("#noticeInstallUpdate")).to_be_visible()

    def test_update_indicator_contrasts_with_desktop_header(self):
        self.updates()
        badge = self.page.locator("#refSettings #appUpdateBadge")
        for theme in ["light", "dark"]:
            self.page.locator("#refRoot").evaluate(
                "(node,theme)=>node.dataset.theme=theme", theme
            )
            expect(badge).to_be_visible()
            ratio = badge.evaluate(r"""badge => {
                const rgb=value=>value.match(/[\d.]+/g).slice(0,3).map(Number).map(x=>{
                    x/=255;return x<=.04045?x/12.92:((x+.055)/1.055)**2.4;
                });
                const lum=value=>{const c=rgb(value);return .2126*c[0]+.7152*c[1]+.0722*c[2]};
                const foreground=lum(getComputedStyle(badge).color);
                const background=lum(getComputedStyle(badge.parentElement).backgroundColor);
                return (Math.max(foreground,background)+.05)/(Math.min(foreground,background)+.05);
            }""")
            self.assertGreaterEqual(ratio, 3)

    def test_tauri_update_controls_wait_for_confirmation(self):
        self.updates()
        self.page.locator("#refSettings").click()
        for width in [390, 1280]:
            self.page.set_viewport_size({"width": width, "height": 900})
            self.assertTrue(
                self.page.evaluate("document.documentElement.scrollWidth<=innerWidth")
            )
        install = self.page.locator("#installAppUpdate")
        install.click()
        expect(install).to_be_enabled()
        self.assertEqual(self.page.evaluate("downloads"), 0)
        self.page.evaluate("window.confirm=async()=>true")
        install.click()
        self.page.wait_for_function("downloads===1&&!state.appUpdating")
        self.assertFalse(self.page.locator("#refRoot").evaluate("node=>node.inert"))
