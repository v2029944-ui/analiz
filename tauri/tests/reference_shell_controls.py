"""Controls and screenshot inventory for one installed reference shell run."""

import json
from math import isfinite

from playwright.sync_api import TimeoutError as PlaywrightTimeoutError
from playwright.sync_api import expect
from reference_control_layout import check_control_layout
from reference_table_help import check_table_help

TIMEOUT = 90_000


class ReferenceShell:
    """Keep page, output and disclosure state separate for each viewport run."""

    def __init__(self, page, output, has_reports, screenshot_scope):
        self.page = page
        self.output = output
        self.has_reports = has_reports
        self.screenshot_scope = screenshot_scope
        self.prefix = "reference-reports" if has_reports else "reference-empty"
        if screenshot_scope:
            self.prefix += "-" + screenshot_scope
        self.inventory = []
        self.checked_disclosures = set()

    def record(self, name, root=None, scroll=True):
        root = root if root is not None else self.page.locator("body")
        self.page.wait_for_function(
            """() => !window.tauriOperations?.reads &&
          !window.tauriOperations?.saves && ![...document.querySelectorAll('[aria-busy="true"]')]
          .some(node => node.getClientRects().length)""",
            timeout=TIMEOUT,
        )
        if scroll and root.count() == 1:
            # Large sections must start at their heading; centering them crops
            # the top of import forms and analytics tabs out of the inventory.
            large_section = root.evaluate("""node => node.tagName !== 'DIALOG' &&
              !node.closest('dialog') && node.getBoundingClientRect().height >
              document.documentElement.clientHeight""")
            if large_section:
                root.evaluate(
                    "node => node.scrollIntoView({block:'start',inline:'nearest',behavior:'instant'})"
                )
            else:
                root.scroll_into_view_if_needed()
        controls = root.locator(
            "button,input,select,textarea,summary,a"
        ).evaluate_all("""nodes => nodes
          .filter(node => node.getClientRects().length && getComputedStyle(node).visibility !== 'hidden')
          .map(node => ({tag:node.tagName,id:node.id,
            name:node.getAttribute('aria-label') || node.innerText || node.title || node.placeholder || '',
            type:node.type || '',disabled:Boolean(node.disabled),value:node.value ?? null,
            expanded:node.getAttribute('aria-expanded'),pressed:node.getAttribute('aria-pressed')}))""")
        check_control_layout(self.page)
        self.inventory.append({"step": name, "controls": controls})
        self.page.screenshot(path=str(self.output / f"{self.prefix}-{name}.png"))
        (self.output / f"{self.prefix}-inventory.json").write_text(
            json.dumps(self.inventory, ensure_ascii=False, indent=2), encoding="utf-8"
        )

    @staticmethod
    def focused(locator):
        expect(locator).to_be_focused(timeout=TIMEOUT)

    def switch_in_place(self, control, *, keyboard=False):
        # Start with the switch already in view, as it is for a real click.
        # Playwright's own scroll-to-element should not affect this measurement.
        control.evaluate("""el => {
            el.focus({preventScroll:true});
            if (el.closest('#desktopNavigation')) {
                document.querySelector('#toolsPage').scrollIntoView({block:'start',behavior:'instant'});
            } else {
                scrollBy({top:el.getBoundingClientRect().top - innerHeight / 2, behavior:'instant'});
            }
        }""")
        settle = "() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)))"
        self.page.evaluate(settle)
        position = "el => [window.scrollY,el.getBoundingClientRect().top]"
        before = control.evaluate(position)
        if keyboard:
            control.press("Enter")
        else:
            control.click()

        def check_position():
            self.page.evaluate(settle)
            after = control.evaluate(position)
            assert all(abs(a - b) <= 2 for a, b in zip(after, before, strict=True)), (
                before,
                after,
            )
            self.focused(control)

        return check_position

    def modal(self, dialog):
        expect(dialog).to_be_visible(timeout=TIMEOUT)
        assert dialog.evaluate('(node) => node.open && node.matches(":modal")')
        # Browser top-layer dialogs must intercept actual background interaction.
        try:
            self.page.locator("#refSettings").click(trial=True, timeout=600)
        except PlaywrightTimeoutError:
            pass
        else:
            raise AssertionError(
                "An open modal did not block the background settings button"
            )
        # Native dialogs may hand Tab to browser chrome (activeElement=body).
        # A focusable control in the underlying application must never receive it.
        for _ in range(4):
            self.page.keyboard.press("Tab")
            assert dialog.evaluate(
                "(node) => document.activeElement === document.body || node.contains(document.activeElement)"
            ), "Modal focused a background control"

    def check_disclosures(self, root, step):
        ids = root.locator("details[id]").evaluate_all(
            "nodes => nodes.map(node => node.id)"
        )
        for key in ids:
            if key in self.checked_disclosures:
                continue
            box = root.locator("details[id=" + json.dumps(key) + "]")
            summary = box.locator(":scope > summary").first
            if not summary.is_visible():
                continue
            was_open = box.evaluate("node => node.open")
            modals = self.page.locator("dialog:modal").count()
            # Exercise a full close/reopen cycle from this actual section.
            # Restore its entry state so subsequent routes see the same screen.
            states = [False, True] if was_open else [True, False, True, False]
            for expanded in states:
                summary.click()
                expect(box).to_have_js_property("open", expanded)
                expect(summary).to_be_focused()
                expect(self.page.locator("dialog:modal")).to_have_count(modals)
            self.checked_disclosures.add(key)
            self.inventory.append(
                {
                    "step": step,
                    "disclosure": key,
                    "initiallyOpen": was_open,
                    "closedAndReopened": True,
                    "focusRestored": True,
                }
            )

    def close_sheet(self, trigger, how="button"):
        sheet = self.page.locator("#sheet")
        if how == "escape":
            self.page.keyboard.press("Escape")
        else:
            sheet.get_by_role("button", name="Закрыть", exact=True).click()
        expect(sheet).not_to_be_visible(timeout=TIMEOUT)
        self.focused(trigger)

    def open_management(self, key):
        trigger = self.page.locator("#refImport" if key == "upload" else "#refSettings")
        trigger.click()
        if key == "groups":
            self.page.locator('.tool-tabs [data-section="groups"]').click()
        return trigger

    def panel(self, target):
        expect(self.page.locator("#toolsPage")).to_be_visible(timeout=TIMEOUT)
        expect(self.page.locator("#" + target)).to_be_visible(timeout=TIMEOUT)
        back = self.page.locator("#backBtn")
        if target in (
            "chartPanel",
            "structurePanel",
            "comparison",
            "usualPanel",
            "regularityPanel",
        ):
            expect(back).to_be_hidden()
        else:
            expect(back).to_be_visible()

    def close_panel(self, trigger, return_panel=None):
        self.page.locator("#backBtn").click()
        if return_panel:
            self.panel(return_panel)
        elif self.page.locator("#s1").is_visible():
            expect(self.page.locator("#refRoot")).to_have_attribute(
                "data-summary-analytics", ""
            )
            expect(self.page.locator("#toolsPage")).to_be_visible()
        else:
            expect(self.page.locator("#toolsPage")).not_to_be_visible(timeout=TIMEOUT)
        self.focused(trigger)

    def export_available(self, selector, has_rows, name):
        control = self.page.locator(selector)
        if has_rows:
            expect(control).to_be_hidden(timeout=TIMEOUT)
        else:
            expect(control).to_have_count(0)
        self.inventory.append(
            {
                "step": name,
                "available": False,
                "reason": None
                if has_rows
                else "The current result has no rows to export.",
            }
        )

    def chart_hover(self, root):
        marks = root.locator(
            "svg rect[aria-label]:visible, svg circle[aria-label]:visible"
        )
        for index in range(marks.count()):
            mark = marks.nth(index)
            label = mark.get_attribute("aria-label")
            value_text = label.rsplit(":", 1)[-1].strip()
            normalized = "".join(value_text.split()).replace(",", ".")
            value = float(normalized)
            assert isfinite(value), "A chart mark exposes a nonfinite value"
            if value == 0:
                continue
            title = mark.locator("title")
            tooltip = (
                title.text_content()
                if title.count()
                else mark.get_attribute("data-chart-tooltip")
            )
            if tooltip is not None:
                assert tooltip == label, (
                    "Chart tooltip differs from its accessible data label"
                )
            mark.hover()
            assert mark.evaluate('(node) => node.matches(":hover")'), (
                "The chart mark was not hovered"
            )
            self.inventory.append(
                {
                    "step": "08-horizontal-chart-hover",
                    "available": True,
                    "accessibleLabel": label,
                    "tooltip": tooltip or label,
                    "displayedValue": value_text,
                    "numericValue": value,
                }
            )
            return
        self.inventory.append(
            {
                "step": "08-horizontal-chart-hover",
                "available": False,
                "visibleMarks": marks.count(),
                "reason": "No visible nonzero SVG series mark for the current filters.",
            }
        )

    def table_help(self, selector, name, expected_count=None):
        # Disclosure toggle events are queued separately from the click. Let
        # them start their controller work before deciding whether SQL is done.
        self.page.evaluate("""() => new Promise(resolve =>
          requestAnimationFrame(() => requestAnimationFrame(resolve)))""")
        # A missing conditional table is meaningful only after its SQL is done.
        self.page.wait_for_function(
            """() => !window.tauriOperations?.reads &&
          !window.tauriOperations?.saves && ![...document.querySelectorAll('[aria-busy="true"]')]
          .some(node => node.getClientRects().length)""",
            timeout=TIMEOUT,
        )
        section = self.page.locator(selector + ":visible").first
        available = section.count() > 0
        if available:
            expect(section.locator("thead th").first).to_be_visible(timeout=TIMEOUT)
            visible_headers = section.locator("thead th:visible").count()
            assert visible_headers > 0, (
                "A rendered results table has no visible headings"
            )
            expected = visible_headers if expected_count is None else expected_count
            labels = check_table_help(section, expected)
            self.inventory.append(
                {
                    "step": name,
                    "table": selector,
                    "available": True,
                    "visibleHeaders": visible_headers,
                    "checkedHints": labels,
                }
            )
        else:
            root = self.page.locator(selector.split(" ", 1)[0])
            reason = (
                root.inner_text().strip()[:500]
                if root.count() and root.is_visible()
                else ""
            )
            self.inventory.append(
                {
                    "step": name,
                    "table": selector,
                    "available": False,
                    "reason": reason
                    or "No visible results table for the current filters.",
                }
            )

    def quality_controls(self):
        self.page.locator("#unifiedUploadQuality").click()
        status = self.page.locator("#qualitySummary")
        # Successful empty and populated queries both explain the coverage limit.
        expect(self.page.locator("#qualityCoverage")).to_contain_text(
            "Отсутствие замечаний само по себе не подтверждает полноту", timeout=TIMEOUT
        )
        has_issues = status.inner_text().startswith("Найдено")
        self.export_available(
            "#qualityExportCsv", has_issues, "04-quality-csv-availability"
        )
        self.inventory.append(
            {
                "step": "04-quality-advice-availability",
                "available": has_issues,
                "reason": None
                if has_issues
                else "The current result has no issue advice.",
            }
        )
        if has_issues:
            overview = self.page.get_by_role(
                "button", name="Открыть отчёт с замечаниями", exact=True
            )
            if overview.is_visible():
                overview.click()
            groups = self.page.locator("#qualityTable .quality-report-group")
            if groups.count():
                expect(groups.first).to_have_js_property("open", False)
                groups.first.locator(":scope > summary").click()
                expect(groups.first).to_have_js_property("open", True)
            expect(self.page.locator("#qualityTable tbody tr").first).to_be_visible()
            advice = self.page.locator("#qualityTable .quality-advice").first
            summary = advice.locator(":scope > summary")
            expect(summary).to_have_text("Как проверить и исправить")
            if advice.evaluate("(node) => node.open"):
                summary.click()
            for expanded in [True, False, True]:
                summary.click()
                expect(advice).to_have_js_property("open", expanded)
                self.focused(summary)
            expect(advice.locator("p")).to_be_visible()
        else:
            expect(status).to_contain_text("Замечаний по выбранным условиям нет")
            expect(self.page.locator("#qualityTable table")).to_have_count(0)
        self.record(
            "04-quality", self.page.locator("#qualityTable") if has_issues else status
        )
        self.table_help("#qualityTable section", "04-quality-table-help", 1)

    def calendar(self, trigger, name, mode=None, commit=False):
        """A calendar selection stays a draft until the explicit confirm button."""
        before = trigger.inner_text()
        trigger.click()
        dialog = self.page.locator("dialog.period-calendar[open]")
        self.modal(dialog)
        if mode:
            expect(dialog.locator(".cal-grid")).to_have_attribute("data-mode", mode)
        cells = dialog.locator(
            '.cal-grid button[data-stamp]:enabled[aria-pressed="false"]'
        )
        selected = None
        if cells.count():
            selected = cells.first.get_attribute("data-stamp")
            cells.first.click()
            expect(trigger).to_have_text(before)
        self.record(name + "-draft", dialog)
        dialog.get_by_role("button", name="Отмена", exact=True).click()
        expect(self.page.locator("dialog.period-calendar[open]")).to_have_count(0)
        expect(trigger).to_have_text(before)
        self.focused(trigger)
        trigger.click()
        dialog = self.page.locator("dialog.period-calendar[open]")
        expect(dialog).to_be_visible()
        box = dialog.bounding_box()
        # CDP-attached WebView2 pages have no emulated Playwright viewport.
        viewport = self.page.evaluate(
            "({width: window.innerWidth, height: window.innerHeight})"
        )
        assert box and viewport["width"] > 0 and viewport["height"] > 0
        # The calendar supports backdrop dismissal; click outside its box.
        point = {"x": 2, "y": 2}
        if (
            box["x"] <= 2 <= box["x"] + box["width"]
            and box["y"] <= 2 <= box["y"] + box["height"]
        ):
            point = {"x": viewport["width"] - 2, "y": viewport["height"] - 2}
        self.page.mouse.click(**point)
        expect(self.page.locator("dialog.period-calendar[open]")).to_have_count(0)
        expect(trigger).to_have_text(before)
        self.focused(trigger)
        trigger.click()
        expect(self.page.locator("dialog.period-calendar[open]")).to_have_count(1)
        self.page.keyboard.press("Escape")
        expect(self.page.locator("dialog.period-calendar[open]")).to_have_count(0)
        expect(trigger).to_have_text(before)
        self.focused(trigger)
        if commit:
            trigger.click()
            dialog = self.page.locator("dialog.period-calendar[open]")
            if selected:
                dialog.locator(f'button[data-stamp="{selected}"]').click()
            dialog.get_by_role("button", name="Подтвердить", exact=True).click()
            expect(self.page.locator("dialog.period-calendar[open]")).to_have_count(0)
            self.focused(trigger)
            if selected and mode == "days":
                expect(trigger).to_contain_text(".".join(reversed(selected.split("-"))))

    def history_close(self, trigger, panel_id, content_id, close_id, name):
        detail = self.page.locator("#" + panel_id)
        content = self.page.locator("#" + content_id)
        trigger.click()
        expect(detail).to_be_visible(timeout=TIMEOUT)
        expect(content).to_contain_text("Динамика за", timeout=TIMEOUT)
        self.record(name, detail)
        self.page.locator("#" + close_id).click()
        expect(detail).not_to_be_visible()
        self.focused(trigger)
        trigger.click()
        expect(detail).to_be_visible(timeout=TIMEOUT)
        expect(content).to_contain_text("Динамика за", timeout=TIMEOUT)
        self.page.keyboard.press("Escape")
        expect(detail).not_to_be_visible()
        self.focused(trigger)
