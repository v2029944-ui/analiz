"""Real installed SQL data proof for the reference shell.

Run after import_year/check_report_views, before replacement/renaming/restoration.
The isolated fixture has 366 daily 2024 reports, four organizations, one real
work (Альфа) per organization/day, count .5 and amount 5 per row. No database
report/settings writes, API replacements, synthetic browser results or network
are used here. Native helpers may create and remove their own filter records.
CSV exporters are invoked through their real IPC API into a temporary folder;
the native Save dialog is not substituted. Only window.print is temporarily
replaced to avoid opening the OS print dialog while checking print CSS.
"""

import csv
import io
import json
import math
import re
import tempfile
from pathlib import Path

from playwright.sync_api import Error as PlaywrightError
from playwright.sync_api import expect
from reference_organization_contrast import check_organization_contrast

TIMEOUT = 90_000


def _number(text):
    text = re.sub(r"\s+п\.\s*п\.$", "", text.rstrip())
    raw = re.sub(r"[^0-9,.\-]", "", text.replace("−", "-"))
    return float(raw.replace(",", ".")) if raw else None


def _api(page, method, *args):
    return page.evaluate(
        "({method,args}) => window.desktopAPI[method](...args)",
        {"method": method, "args": args},
    )


def _detail_payload(req, section, before):
    payload = {"request": req, "section": section, "metric": "amount"}
    if section == "organizations":
        payload["baseOrg"] = req["organizations"][0]
    elif section in ("usual", "regularity"):
        payload.update(window=4, options={"status": "all", "search": "Альфа"})
        if section == "regularity":
            payload["options"]["baseline"] = before
        else:
            payload["options"]["range_window"] = True
    else:
        payload["before"] = before
        if section == "structure":
            payload["limit"] = 10
    return payload


def _check_detail_totals(section, row):
    assert [_number(row[1]), _number(row[2])] == [620, 580], (section, row)
    if section != "structure":
        assert _number(row[3]) == -40, row
    if section == "contributions":
        assert _number(row[-1]) == 100, row


def _check_detail_row(section, row):
    if section in ("comparison", "contributions", "structure"):
        _check_detail_totals(section, row)
    elif section == "organizations":
        assert [_number(n) for n in row[1:]] == [145] + [145, 0, 0] * 3, row
    elif section == "usual":
        assert _number(row[2]) == 580, row
    else:
        assert [_number(n) for n in row[1:5]] == [29, 100, 31, 100], row


def _check_detail_exports(page, scratch, scope, evidence):
    """Check the six real native detail tables on the known complete intervals."""
    req = {
        "revision": scope["revision"],
        "source": "daily",
        "displayType": "day",
        "organizations": scope["organizations"],
        "selectedNames": [],
        "query": {
            "method": "range",
            "from": scope["from"],
            "to": scope["to"],
            "percent": 30,
            "min_count": 5,
            "min_amount": 1000,
        },
    }
    before = {"from": scope["baseFrom"], "to": scope["baseTo"]}
    checks = {}
    for section in [
        "comparison",
        "contributions",
        "organizations",
        "structure",
        "usual",
        "regularity",
    ]:
        payload = _detail_payload(req, section, before)
        path = scratch / ("detail-" + section + ".csv")
        _api(page, "referenceDetailCsv", payload, str(path))
        raw = path.read_bytes()
        assert raw.startswith(b"\xef\xbb\xbf")
        records = list(csv.reader(io.StringIO(raw.decode("utf-8-sig")), delimiter=";"))
        rows = [r for r in records if r and r[0] == "Альфа"]
        assert len(rows) == 1, (section, records)
        row = rows[0]
        _check_detail_row(section, row)
        checks[section] = row
    evidence["csv"]["referenceDetailCsv"] = checks


def _check_work_trend(records):
    assert records[0][1:] == ["2024-02"], records
    assert [row for row in records[1:] if row and row[0] == "Альфа"] == [
        ["Альфа", "580"]
    ], records
    assert records[1] == ["Итого по выбранным работам", "580"], records


def _check_organization_trend(records, scope):
    assert records[0][2:] == ["2024-02"], records
    data = [row for row in records[1:] if row and row[0] in scope["organizations"]]
    assert len(data) == 12, records
    expected = {"Сумма": 145, "Количество": 14.5, "Сумма / количество": 10}
    assert {(row[0], row[1]) for row in data} == {
        (org, metric) for org in scope["organizations"] for metric in expected
    }, records
    assert all(len(row) == 3 and _number(row[2]) == expected[row[1]] for row in data), (
        records
    )


def _check_organization_totals(records, scope):
    data = records[1:]
    assert len(data) == 4 and {row[0] for row in data} == set(scope["organizations"]), (
        records
    )
    assert all(
        [_number(value) for value in row[1:4]] == [145, 14.5, 10]
        and row[4] == "Полные данные"
        for row in data
    ), records


def _check_trend_exports(page, scratch, scope, evidence):
    """Use the same monthly bucket as the selected reference filter scope."""
    assert (scope["displayType"], scope["from"], scope["to"]) == (
        "month",
        "2024-02-01",
        "2024-02-29",
    ), scope
    request = {
        "revision": scope["revision"],
        "source": "daily",
        "displayType": scope["displayType"],
        "organizations": scope["organizations"],
        "selectedNames": [],
        "query": {
            "method": "range",
            "from": scope["from"],
            "to": scope["to"],
            "percent": 30,
            "min_count": 5,
            "min_amount": 1000,
        },
    }
    checks = {}
    for table in ["works", "organizations", "organizationTotals"]:
        metrics = ["amount"] if table == "works" else ["amount", "count", "average"]
        options = {"table": table, "metrics": metrics, "hideEmpty": False}
        path = scratch / ("trend-" + table + ".csv")
        _api(page, "referenceTrendCsv", request, options, str(path))
        raw = path.read_bytes()
        assert raw.startswith(b"\xef\xbb\xbf")
        records = list(csv.reader(io.StringIO(raw.decode("utf-8-sig")), delimiter=";"))
        if table == "works":
            _check_work_trend(records)
        elif table == "organizations":
            _check_organization_trend(records, scope)
        else:
            _check_organization_totals(records, scope)
        try:
            _api(page, "referenceTrendCsv", request, options, str(path))
        except PlaywrightError:
            pass
        else:
            raise AssertionError("Native trend CSV export overwrote a scratch file")
        assert path.read_bytes() == raw
        checks[table] = records
    evidence["csv"]["referenceTrendCsv"] = checks


class _DetailTableParity:
    def __init__(self, page, scratch, scope):
        self.page = page
        self.scratch = scratch
        self.req = {
            "revision": scope["revision"],
            "source": "daily",
            "displayType": "day",
            "organizations": scope["organizations"],
            "selectedNames": [],
            "query": {
                "method": "range",
                "from": scope["from"],
                "to": scope["to"],
                "percent": 30,
                "min_count": 0,
                "min_amount": 0,
            },
        }
        self.baseline = {"from": scope["baseFrom"], "to": scope["baseTo"]}
        self.metrics = {
            "amount": "Сумма",
            "count": "Количество",
            "average": "Сумма / количество",
        }
        self.orgs = self.req["organizations"]
        self.observed = {}

    def tab(self, key):
        self.page.locator(f'#analyticsTabs [data-section="{key}"]').click()
        expect(self.page.locator("#refNative")).to_have_attribute("data-panel", key)

    def choose_metrics(self, id):
        picker = self.page.locator(f"#{id}")
        menu = picker.locator("details")
        if menu.count() and not menu.evaluate("node => node.open"):
            menu.locator("summary").click()
        for metric in self.metrics:
            picker.locator(f'input[value="{metric}"]').check()
        if menu.count():
            menu.locator("summary").click()

    def table_section(self, root, title):
        return self.page.locator(root + " .metric-table").filter(
            has=self.page.get_by_role("heading", name=title, exact=True)
        )

    def ui_row(self, root, title, label):
        rows = (
            self.table_section(root, title)
            .locator("tbody tr")
            .filter(has=self.page.get_by_role("cell", name=label, exact=True))
        )
        expect(rows).to_have_count(1, timeout=TIMEOUT)
        return rows.locator("td").all_text_contents()

    def csv_rows(self, name, spec, trend=False):
        path = self.scratch / (name + ".csv")
        if trend:
            _api(self.page, "referenceTrendCsv", self.req, spec, str(path))
        else:
            _api(
                self.page,
                "referenceDetailCsv",
                {"request": self.req, **spec},
                str(path),
            )
        with path.open(encoding="utf-8-sig", newline="") as stream:
            return list(csv.reader(stream, delimiter=";"))

    def compare(self, name, rendered, exported, expected):
        values = [_number(v) for v in rendered]
        assert values == [_number(v) for v in exported] == expected, (
            name,
            rendered,
            exported,
            expected,
        )
        self.observed[name] = values

    def check_trend(self):
        self.page.locator('#chartBreakdownLabel button[value="organizations"]').click()
        self.choose_metrics("chartMetrics")
        self.page.locator("#hideEmptyPeriods").uncheck()
        self.page.locator('#chartPanel [data-chart="table"]').click()
        records = self.csv_rows(
            "trend-parity",
            {
                "table": "organizations",
                "metrics": list(self.metrics),
                "hideEmpty": False,
                "matchChart": True,
            },
            trend=True,
        )
        assert records[0] == ["Подразделение", "Показатель", "2024-02-02"], records
        title = "Все выбранные показатели по подразделениям"
        columns = self.table_section("#dataTable", title).locator("thead th")
        expect(columns).to_have_count(4, timeout=TIMEOUT)
        headers = columns.all_text_contents()
        assert headers[0] == "Подразделение" and set(headers[1:]) == set(
            self.metrics.values()
        ), headers
        for org in self.orgs:
            data = self.ui_row("#dataTable", title, org)
            for metric, expected in zip(
                self.metrics.values(), [5, 0.5, 10], strict=True
            ):
                exported = next(row for row in records[1:] if row[:2] == [org, metric])
                self.compare(
                    f"Динамика / {org} / {metric}",
                    [data[headers.index(metric)]],
                    exported[2:],
                    [expected],
                )

    def check_comparison(self):
        self.tab("comparison")
        self.page.locator('#refComparisonModes [data-value="organizations"]').click()
        self.choose_metrics("comparisonMetrics")
        for metric, expected in zip(self.metrics, [5, 0.5, 10], strict=True):
            data = self.ui_row("#comparisonTable", self.metrics[metric], "Альфа")
            base_org = self.page.locator("#comparisonBaseOrg").input_value()
            assert base_org in self.orgs, base_org
            rows = self.csv_rows(
                f"comparison-parity-{metric}",
                {"section": "organizations", "metric": metric, "baseOrg": base_org},
            )
            exported = next(row for row in rows if row[0] == "Альфа")
            self.compare(
                f"Сравнение / {self.metrics[metric]}",
                data[1:],
                exported[1:],
                [
                    value
                    for org in self.orgs
                    for value in ([expected] if org == base_org else [expected, 0, 0])
                ],
            )

    def check_structure(self):
        self.tab("structurePanel")
        expect(self.page.locator("#structureLimit")).to_have_value("10")
        for metric, expected in [("amount", 20), ("count", 2)]:
            self.page.locator(
                f'#structureMetricButtons [data-value="{metric}"]'
            ).click()
            data = self.ui_row("#structureResults", self.metrics[metric], "Альфа")
            rows = self.csv_rows(
                f"structure-parity-{metric}",
                {
                    "section": "structure",
                    "metric": metric,
                    "before": self.baseline,
                    "limit": 10,
                },
            )
            exported = next(row for row in rows if row[0] == "Альфа")
            self.compare(
                f"Состав работ / {self.metrics[metric]}",
                data[1:],
                exported[1:],
                [expected, expected, 100, 100, 100, 0],
            )

    def check_usual(self):
        self.tab("usualPanel")
        expect(self.page.locator("#usualWindow")).to_have_value("4")
        for metric, expected in zip(self.metrics, [20, 2, 10], strict=True):
            data = self.ui_row("#usualResults", self.metrics[metric], "Альфа")
            rows = self.csv_rows(
                f"usual-parity-{metric}",
                {
                    "section": "usual",
                    "metric": metric,
                    "window": 4,
                    "options": {"search": "", "status": "all", "range_window": True},
                },
            )
            exported = next(row for row in rows if row[0] == "Альфа")
            self.compare(
                f"Отклонения / {self.metrics[metric]}",
                data[1:5],
                exported[1:5],
                [expected, expected, 0, 0],
            )
            assert data[5] == exported[5] == "Обычный уровень", (data, exported)

    def check_regularity(self):
        self.tab("regularityPanel")
        expect(self.page.locator("#regularityGap")).to_have_value("4")
        data = self.ui_row(
            "#regularityResults", "Как часто выполнялись услуги", "Альфа"
        )
        rows = self.csv_rows(
            "regularity-parity",
            {
                "section": "regularity",
                "metric": "count",
                "window": 4,
                "options": {"search": "", "status": "all", "baseline": self.baseline},
            },
        )
        exported = next(row for row in rows if row[0] == "Альфа")
        self.compare(
            "Частота / периоды с активностью",
            data[1:6],
            exported[1:6],
            [1, 100, 1, 100, 0],
        )


def _check_detail_table_csv_parity(page, scratch, scope, evidence):
    """Compare rendered rows with native CSV on the same complete daily selection."""
    assert (scope["from"], scope["to"], scope["baseFrom"], scope["baseTo"]) == (
        "2024-02-02",
        "2024-02-02",
        "2024-02-01",
        "2024-02-01",
    ), scope
    assert scope["allNames"] and len(scope["organizations"]) == 4, scope
    tables = _DetailTableParity(page, scratch, scope)
    page.locator("#sharedHeader .main-nav").get_by_role(
        "button", name="Сводка", exact=True
    ).click()
    page.locator('#analyticsTabs [data-section="chartPanel"]').click()
    expect(page.locator("#refNative")).to_have_attribute("data-panel", "chartPanel")
    try:
        tables.check_trend()
        tables.check_comparison()
        tables.check_structure()
        tables.check_usual()
        tables.check_regularity()
        evidence["detailTableCsvParity"] = tables.observed
    finally:
        page.locator('#analyticsTabs [data-section="chartPanel"]').click()
    expect(page.locator('#analyticsTabs [data-section="chartPanel"]')).to_be_focused()


def select_filter_period(container, unit, mode):
    value, suffix = {
        "День": ("day", "дн."),
        "Неделя": ("week", "нед."),
        "Месяц": ("month", "мес."),
        "Год": ("year", "г."),
    }[unit]
    container.locator("[data-period-selection]").select_option(f"{value}:{mode}")
    # Native period calculation is async. Wait for the dates and shift controls
    # to repaint before the calendar test captures its initial date.
    expect(container.locator('[data-shift="1"]')).to_have_attribute(
        "aria-label", re.compile(r"\s" + re.escape(suffix) + r"$")
    )
    expect(container.locator("[data-end-field]")).to_have_js_property(
        "hidden", mode == "single"
    )


def apply_filter_edits(page, *, required=False):
    apply = page.locator("#reportShell [data-apply-filters]")
    if required or (apply.is_visible() and apply.is_enabled()):
        apply.click()


def check_partial_comparison_details(page, organizations):
    def tab(key):
        page.locator(f'#analyticsTabs [data-section="{key}"]').click()
        expect(page.locator("#refNative")).to_have_attribute("data-panel", key)

    page.locator("#sharedHeader .main-nav").get_by_role(
        "button", name="Сводка", exact=True
    ).click()
    try:
        tab("comparison")
        page.locator('#refComparisonModes [data-value="periods"]').click()
        charts = page.locator("#comparisonCharts")
        period_plot = charts.locator('svg[aria-label="Сравнение периодов"]').first
        expect(period_plot).to_be_visible(timeout=TIMEOUT)
        expect(period_plot).to_contain_text("Базовый период")
        expect(period_plot).to_contain_text("Анализируемый период")
        page.locator('#refComparisonModes [data-value="organizations"]').click()
        expect(charts).to_have_attribute(
            "aria-label", "Графики сравнения подразделений"
        )
        coverage = page.locator("#comparisonCoverage")
        expect(coverage).to_contain_text("Полные отчёты у 0 из 4", timeout=TIMEOUT)
        expect(coverage.locator(":scope > *")).to_have_count(1)
        expect(coverage).not_to_contain_text("Нет сопоставимых подразделений")
        summary = page.locator("#kpis table tbody tr")
        expect(summary).to_have_count(4)
        for row in summary.all():
            assert row.locator("th").text_content() in organizations
            assert [_number(v) for v in row.locator("td").all_text_contents()] == [
                5,
                0.5,
                25,
                10,
            ]
        amount = page.locator("#comparisonTable .metric-table").filter(
            has=page.get_by_role("heading", name="Сумма", exact=True)
        )
        cells = amount.locator("tbody tr").first.locator("td")
        expect(cells).to_have_count(11, timeout=TIMEOUT)
        assert [_number(v) for v in cells.all_text_contents()[1:]] == [5] + [
            5,
            0,
            0,
        ] * 3
        tab("structurePanel")
        page.locator('#structureMetricButtons [data-value="amount"]').click()
        structure = page.locator("#structureResults")
        expect(structure).to_contain_text(
            "Доли рассчитаны от доступного итога каждого периода", timeout=TIMEOUT
        )
        cells = structure.locator("table tbody tr").first.locator("td")
        expect(cells).to_have_count(7, timeout=TIMEOUT)
        assert [_number(v) for v in cells.all_text_contents()[1:]] == [
            20,
            20,
            100,
            100,
            100,
            0,
        ]
    finally:
        page.locator('#analyticsTabs [data-section="chartPanel"]').click()


def choose_calendar_date(page, trigger, value):
    trigger.click()
    dialog = page.locator("dialog.period-calendar[open]")
    expect(dialog).to_be_visible(timeout=TIMEOUT)
    grid = dialog.locator(".cal-grid")
    while grid.get_attribute("data-mode") != "years":
        dialog.locator(".cal-toolbar > button").nth(1).click()
    year = int(value[:4])
    for _ in range(30):
        years = [
            int(v[:4])
            for v in grid.locator("button[data-stamp]").evaluate_all(
                "nodes => nodes.map(node => node.dataset.stamp)"
            )
        ]
        if year in years:
            break
        dialog.get_by_role(
            "button",
            name="Назад по календарю" if year < min(years) else "Вперёд по календарю",
            exact=True,
        ).click()
    else:
        raise AssertionError("Calendar could not reach fixture year " + value)

    def pick(stamp):
        cell = grid.locator(f'button[data-stamp="{stamp}"]')
        outside = dialog.get_by_role(
            "button", name="Показать даты без отчётов", exact=True
        )
        if (
            cell.is_disabled()
            and outside.count()
            and outside.get_attribute("aria-pressed") == "false"
        ):
            outside.click()
        cell.click()

    pick(value[:4] + "-01-01")
    if grid.get_attribute("data-mode") == "months":
        pick(value[:7] + "-01")
    if grid.get_attribute("data-mode") == "days":
        pick(value)
    dialog.get_by_role("button", name="Подтвердить", exact=True).click()
    expect(page.locator("dialog.period-calendar[open]")).to_have_count(0)


def _expected_print_rows(page, screen):
    source = (
        "#s1 .data-card table :is(tbody,tfoot) tr"
        if screen == "#s1"
        else "#s2 .changes-table tbody tr"
    )
    expected_rows = page.locator(source).evaluate_all(
        '(rows) => rows.map(row => [...row.cells].slice(0, row.closest("#s1") ? row.cells.length : 6).map(cell => cell.textContent))'
    )
    expected_values = (
        page.locator("#s1 .metric-value").all_text_contents()
        if screen == "#s1"
        else None
    )
    if expected_values is not None and expected_values[-1] != "—":
        expected_values[-1] += " По доступным данным"
    positions = (
        re.search(
            r"Позиции\s+(\d+)[–—-](\d+)\s+из\s+(\d+)",
            page.locator("#s2 .pager-footer").inner_text(),
        )
        if screen == "#s2"
        else None
    )
    first_row, total_rows = (
        (int(positions[1]) - 1, int(positions[3]))
        if positions
        else (0, len(expected_rows))
    )
    return expected_rows, expected_values, first_row, total_rows


def _capture_print_frame(page, screen):
    # Print CSS hides the trigger itself. Invoke that production element's
    # actual handler, then await its bounded native SQL reads before capture.
    page.locator(screen).get_by_role(
        "button", name="Печать / PDF", exact=True, include_hidden=True
    ).first.evaluate("(node) => node.click()")
    page.wait_for_function(
        "() => window.__referenceSmokePrintFrames.length === 1", timeout=TIMEOUT
    )
    frames = page.evaluate("window.__referenceSmokePrintFrames")
    assert len(frames) == 1 and frames[0]["screen"] == "document", frames
    frame = frames[0]
    return frame


def _check_print_context(frame, title, periods):
    assert frame["visible"] == {
        key: key == "#referencePrintDocument" for key in frame["visible"]
    }, frame
    assert frame["title"] == title, frame
    assert (
        len(periods) >= 2 and "Анализируемый период: " + periods[0] in frame["context"]
    ), frame
    assert (
        "Базовый период: " + periods[1].removeprefix("Сравнение с ") in frame["context"]
    ), frame


def _check_print_rows(frame, screen, expected_rows, first_row, total_rows):
    rows = frame["organizations" if screen == "#s1" else "changes"]
    assert (
        len(rows) == total_rows
        and rows[first_row : first_row + len(expected_rows)] == expected_rows
    ), frame
    assert len({tuple(row[:2]) for row in rows}) == len(rows), frame
    if screen == "#s2":
        assert "Строк: " + str(total_rows) + " ·" in frame["context"], frame


def _check_print_comparison(frame, comparable, scenario, expected_values):
    assert len(frame["comparison"]) == (
        3 if comparable or scenario == "partial" else 0
    ), frame
    assert f"Подразделения с полными отчётами: {comparable} из 4" in frame["context"], (
        frame
    )
    assert "Область работ: Все работы" in frame["context"], frame
    if expected_values is not None:
        assert [row[1] for row in frame["observed"]] == expected_values, frame


def _summary_csv_rows(rows, organizations):
    header = next(
        i for i, row in enumerate(rows) if row[:2] == ["Подразделение", "Сумма"]
    )
    assert rows[-1][0] == "Итого", rows
    data = rows[header + 1 : -1]
    assert len(data) == 4 and {r[0] for r in data} == set(organizations), rows
    return data


def _check_complete_summary(rows, data):
    assert all(_number(row[1]) == 145 and _number(row[2]) == 14.5 for row in data), rows
    assert all(_number(row[3]) == 25 for row in data), rows


def _check_summary_coverage(rows, data, coverage):
    if coverage == "empty":
        assert all(
            row[1:5] == ["", "", "", ""] and row[5] == "нет данных" for row in data
        ), rows
    elif coverage == "partial":
        assert all(
            [_number(value) for value in row[1:5]] == [5, 0.5, 25, 10]
            and row[5] == "частичные данные"
            and _number(row[6]) == 0
            for row in data
        ), rows
    else:
        _check_complete_summary(rows, data)


def _changes_csv_rows(rows, coverage):
    header = next(
        i for i, row in enumerate(rows) if row[:2] == ["Работа", "Подразделение"]
    )
    data = rows[header + 1 :]
    assert len(data) == (0 if coverage == "empty" else 4), rows
    return data


def _check_changes_coverage(rows, data, coverage):
    if coverage == "complete":
        assert all(
            row[0] == "Альфа"
            and _number(row[2]) == 155
            and _number(row[3]) == 145
            and _number(row[4]) == -10
            for row in data
        ), rows
    elif coverage == "partial":
        assert all(
            row[0] == "Альфа" and [_number(n) for n in row[2:6]] == [5, 5, 0, 0]
            for row in data
        ), rows


def _check_csv_sample(rows, organizations, has_comparison):
    sample = next(
        row for row in rows if row and row[0] == "Подразделения с полными отчётами"
    )
    assert sample[1:3] == [("4" if has_comparison else "0"), "4"], rows
    assert sample[3] == (", ".join(organizations) if has_comparison else ""), rows


def _check_partial_csv(rows, organizations):
    members = [row for row in rows if row and row[0] == "Состав сравнения"]
    assert {tuple(row[1:]) for row in members} == {
        (org, "неполные базовый и анализируемый интервалы") for org in organizations
    }, rows
    totals = rows.index(["Показатель", "Было", "Стало", "Изменение", "Изменение, %"])
    assert [
        [_number(value) for value in row[1:]] for row in rows[totals + 1 : totals + 4]
    ] == [[20, 20, 0, 0], [2, 2, 0, 0], [10, 10, 0, 0]], rows


def _check_csv_no_overwrite(page, method, filters, path, raw):
    try:
        _api(page, method, filters, str(path))
    except PlaywrightError:
        pass
    else:
        raise AssertionError("Native CSV export overwrote an existing scratch file")
    assert path.read_bytes() == raw


class _ReferenceData:
    """Shared filter and export state for one read-only reference data check."""

    def __init__(self, page, output, revision, organizations):
        self.page = page
        self.output = output
        self.revision = revision
        self.organizations = organizations
        self.evidence = {
            "revision": revision,
            "organizations": organizations,
            "checks": [],
            "csv": {},
        }

    def record(self, name, root="#s1"):
        self.page.locator(root).scroll_into_view_if_needed()
        if name == "01-complete-current-and-base":
            self.page.evaluate("window.scrollTo(0, 0)")
        self.page.screenshot(
            path=str(self.output / ("reference-data-" + name + ".png"))
        )
        self.evidence["checks"].append(name)
        (self.output / "reference-data-proof.json").write_text(
            json.dumps(self.evidence, ensure_ascii=False, indent=2), encoding="utf-8"
        )

    def scope(self):
        return self.page.evaluate("window.referenceFilters.scope")

    def settled(self, screen=None):
        self.page.wait_for_function(
            """() => window.referenceFilters.scope &&
            document.querySelector('#s1').getAttribute('aria-busy') !== 'true' &&
            (document.querySelector('#s2').hidden ||
             document.querySelector('#s2').getAttribute('aria-busy') !== 'true')""",
            timeout=TIMEOUT,
        )
        if screen:
            expect(self.page.locator(screen)).to_be_visible(timeout=TIMEOUT)

    def navigate(self, name):
        self.page.locator("#sharedHeader .main-nav").get_by_role(
            "button", name=name, exact=True
        ).click()
        self.settled("#s2" if name == "Анализ изменений" else "#s1")

    def fold(self):
        root = self.page.locator("#reportShell .filter-fold")
        if not root.evaluate("(node) => node.open"):
            trigger = root.locator(":scope > summary")
            if not trigger.is_visible():
                trigger = self.page.locator("#summaryFilters")
            trigger.click()

    def select_period(self, unit, start, end=None, baseline="prev"):
        self.fold()
        select_filter_period(
            self.page.locator("#reportShell"), unit, "range" if end else "single"
        )
        choose_calendar_date(
            self.page, self.page.locator('#reportShell [data-date="start"]'), start
        )
        self.settled()
        if end:
            choose_calendar_date(
                self.page, self.page.locator('#reportShell [data-date="end"]'), end
            )
            self.settled()
        self.page.locator("#sum-base").select_option(baseline)
        apply_filter_edits(self.page)
        self.settled()
        current = self.scope()
        assert current["displayFrom"] == start, current
        return current

    def summary(self, amount, count, average=10):
        values = self.page.locator("#s1 .metric-value").all_text_contents()
        assert len(values) == 3, values
        actual = [_number(v) for v in values]
        expected = [amount, count, average]
        for got, want in zip(actual, expected, strict=True):
            assert (
                got is None
                if want is None
                else got is not None and math.isclose(got, want, abs_tol=0.005)
            ), (actual, expected)

    def request(self, kind="all", **overrides):
        current = self.scope()
        result = {
            "revision": self.revision,
            "reportType": current["type"],
            "from": current["from"],
            "to": current["to"],
            "baseFrom": current["baseFrom"],
            "baseTo": current["baseTo"],
            "organizations": current["organizations"],
            "metric": current["metric"],
            "percent": 30,
            "minCount": 5,
            "minAmount": 1000,
            "kind": kind,
            "search": "",
            "sort": "delta",
            "page": 0,
        }
        result.update(overrides)
        return result

    def thresholds(self, percent):
        self.page.locator("#s2 .filter-threshold").click()
        dialog = self.page.locator("#sheet")
        expect(dialog).to_be_visible(timeout=TIMEOUT)
        slider = dialog.locator('input[type="range"]')
        slider.focus()
        slider.press("Home" if percent == 0 else "End")
        assert slider.input_value() == str(percent)
        for field in dialog.locator('input[type="number"]').all():
            field.fill("0")
        dialog.get_by_role("button", name="Применить", exact=True).click()
        expect(dialog).not_to_be_visible(timeout=TIMEOUT)
        self.settled("#s2")

    def open_quality(self, trigger):
        trigger.click()
        sheet = self.page.locator("#sheet")
        expect(sheet).to_contain_text("Состав сравнения")
        sheet.get_by_role("button", name="Проверить отчёты", exact=True).click()
        expect(sheet).to_contain_text("Качество отчётов")
        return sheet

    def print_view(self, screen, *, comparable=4, scenario="complete"):
        page = self.page
        # Capture the dedicated print document synchronously while it exists.
        # Change-table printing prepares all filtered SQL pages asynchronously.
        title = (
            "Сводка выполненных работ"
            if screen == "#s1"
            else page.locator("#s2 .changes-heading h2").inner_text()
        )
        periods = page.evaluate("""() => {
            const scope = window.referenceFilters.scope;
            const format = new Intl.DateTimeFormat('ru-RU', {
              day: 'numeric', month: 'short', year: 'numeric', timeZone: 'UTC'
            });
            const day = stamp => new Date(stamp + 'T12:00:00Z');
            const range = (from, to) => from === to ? format.format(day(from)) : format.formatRange(day(from), day(to));
            return [
              range(scope.displayFrom || scope.from, scope.displayTo || scope.to),
              range(scope.displayBaseFrom || scope.baseFrom, scope.displayBaseTo || scope.baseTo)
            ];
        }""")
        expected_rows, expected_values, first_row, total_rows = _expected_print_rows(
            page, screen
        )
        page.emulate_media(media="print")
        page.evaluate("""() => {window.__referenceSmokePrint=window.print;
            window.__referenceSmokePrintFrames=[];window.print=()=>{
              const visible=id=>{const node=document.querySelector(id);return Boolean(node &&
                node.getClientRects().length && getComputedStyle(node).visibility!=='hidden');};
              const root=document.getElementById('referencePrintDocument');
              const rows=selector=>Array.from(root?.querySelectorAll(selector)||[],row=>
                Array.from(row.cells,cell=>cell.textContent));
              window.__referenceSmokePrintFrames.push({screen:document.body.dataset.referencePrint,
                visible:Object.fromEntries(['#s1','#s2','#reportShell','#sharedHeader','#toolsPage','#referencePrintDocument']
                  .map(id=>[id,visible(id)])),title:root?.querySelector('h1')?.textContent,
                organizations:rows('.print-organizations tbody tr'),changes:rows('.print-changes tbody tr'),
                observed:rows('.print-observed tbody tr'),comparison:rows('.print-comparison tbody tr'),
                context:root?.textContent});
            };}""")
        try:
            frame = _capture_print_frame(page, screen)
            _check_print_context(frame, title, periods)
            _check_print_rows(frame, screen, expected_rows, first_row, total_rows)
            _check_print_comparison(frame, comparable, scenario, expected_values)
            page.wait_for_function(
                "() => !document.body.hasAttribute('data-reference-print') && !document.getElementById('referencePrintDocument')",
                timeout=TIMEOUT,
            )
            key = screen if scenario == "complete" else screen + "-" + scenario
            self.evidence["checks"].append("print-media-" + key[1:])
            self.evidence.setdefault("print", {})[key] = frame
            return frame
        finally:
            page.emulate_media(media="screen")
            page.evaluate("""() => {window.print=window.__referenceSmokePrint;
                delete window.__referenceSmokePrint;delete window.__referenceSmokePrintFrames;}""")

    def csv_export(self, method, path, *, coverage="complete"):
        page = self.page
        has_comparison = coverage == "complete"
        filters = self.request()
        _api(page, method, filters, str(path))
        raw = path.read_bytes()
        assert raw.startswith(b"\xef\xbb\xbf")
        rows = list(csv.reader(io.StringIO(raw.decode("utf-8-sig")), delimiter=";"))
        if method == "referenceSummaryCsv":
            assert rows[0][1:] == [self.scope()["from"], self.scope()["to"]], rows
            assert rows[1][1:] == [self.scope()["baseFrom"], self.scope()["baseTo"]], (
                rows
            )
            data = _summary_csv_rows(rows, self.organizations)
            _check_summary_coverage(rows, data, coverage)
        else:
            data = _changes_csv_rows(rows, coverage)
            _check_changes_coverage(rows, data, coverage)
        _check_csv_sample(rows, self.organizations, has_comparison)
        if coverage == "partial":
            _check_partial_csv(rows, self.organizations)
        _check_csv_no_overwrite(page, method, filters, path, raw)
        self.evidence["csv"][
            method + ("-data" if has_comparison else "-" + coverage)
        ] = rows


def _check_selected_day(ui):
    page = ui.page
    page.set_viewport_size({"width": 1440, "height": 1000})
    ui.navigate("Сводка")
    ui.fold()
    expect(page.locator("#referenceData")).to_have_text("Общий итог")
    expect(page.locator("#referenceData")).to_be_disabled()
    # Use the real organization picker to establish all four organizations.
    page.locator('#reportShell [data-pick="orgs"]').click()
    dialog = page.locator("#sheet")
    dialog.get_by_role("button", name="Выбрать все", exact=True).click()
    dialog.get_by_role("button", name="Применить", exact=True).click()
    page.locator("#reportShell [data-measure]").select_option("amount")
    ui.select_period("День", "2024-02-02")
    current = ui.scope()
    assert (
        current["from"],
        current["to"],
        current["baseFrom"],
        current["baseTo"],
    ) == ("2024-02-02", "2024-02-02", "2024-02-01", "2024-02-01"), current
    ui.summary(20, 2)
    expect(page.locator("#s1 .metric-sample").first).to_have_text("по 4 из 4")
    expect(page.locator("#s1 .quality-notice")).not_to_be_visible()
    assert page.locator("#s1 table tbody tr").count() == 4
    assert all(
        "частичные" not in text
        for text in page.locator("#s1 table tbody tr").all_text_contents()
    )
    filters = page.locator("#reportShell .filter-fold")
    was_open = filters.evaluate("node => node.open")
    ui.fold()
    check_organization_contrast(page, filters, ui.output)
    if not was_open:
        page.keyboard.press("Escape")
    return current


def _check_day_comparison(ui):
    page = ui.page
    oracle = _api(page, "referenceChanges", ui.request())
    assert oracle["comparable"] == ui.organizations and oracle["total"] == 4, oracle
    assert all(
        row["before"] == 5 and row["after"] == 5 and row["delta"] == 0
        for row in oracle["rows"]
    ), oracle
    complete = _api(
        page,
        "nativeAnalysisCompare",
        ui.revision,
        "day",
        "2024-02-01",
        "2024-02-01",
        "2024-02-02",
        "2024-02-02",
        ui.organizations,
    )
    assert all(
        complete["summary"][part]["complete"]
        and complete["summary"][part]["missing"] == 0
        for part in ["before", "after"]
    ), complete
    ui.evidence["complete_comparison"] = oracle


def _check_day_quality(ui, current):
    page = ui.page
    quality = page.locator("#s1 .metric-sample").first
    sheet = ui.open_quality(quality)
    expect(sheet.locator("td.coverage-ok")).to_have_count(4, timeout=TIMEOUT)
    expect(sheet.locator(".coverage-matrix thead")).to_contain_text("02.02.2024")
    sheet.get_by_role("button", name="База сравнения", exact=True).click()
    expect(sheet.locator(".coverage-matrix thead")).to_contain_text(
        "01.02.2024", timeout=TIMEOUT
    )
    expect(sheet.locator("td.coverage-ok")).to_have_count(4)
    sheet.get_by_role("button", name="Закрыть", exact=True).click()
    expect(quality).to_be_focused()
    ui.record("01-complete-current-and-base")
    ui.print_view("#s1")
    with tempfile.TemporaryDirectory(prefix="analiz-detail-parity-") as scratch:
        _check_detail_table_csv_parity(page, Path(scratch), current, ui.evidence)


def _check_unequal_months(ui):
    page = ui.page
    # February and January are independently complete, deliberately unequal intervals.
    current = ui.select_period("Месяц", "2024-02-01", baseline="prevMonth")
    assert (current["to"], current["baseFrom"], current["baseTo"]) == (
        "2024-02-29",
        "2024-01-01",
        "2024-01-31",
    ), current
    ui.summary(580, 58)
    ui.fold()
    expect(page.locator("#reportShell .period-length-note")).to_be_visible()
    ui.navigate("Анализ изменений")
    expect(page.locator("#s2 .table-empty")).to_contain_text("Значимых изменений нет")
    expect(page.locator("#s2 .match-note")).to_contain_text("Значимые позиции · 0")
    page.locator("#s2 .match-note").get_by_role(
        "button", name="Показать все 4", exact=True
    ).click()
    ui.settled("#s2")
    expect(page.locator("#s2 .changes-table tbody tr")).to_have_count(4)
    for cells in page.locator("#s2 .changes-table tbody tr").all():
        values = cells.locator("td").all_text_contents()
        assert values[0] == "Альфа" and values[1] in ui.organizations, values
        assert [_number(v) for v in values[2:5]] == [155, 145, -10], values
        assert math.isclose(_number(values[5]), -6.5, abs_tol=0.01), values
    expect(page.locator("#s2 .pager-footer")).to_contain_text("Позиции 1–4 из 4")
    expect(page.locator('#s2 [data-page-action="next"]')).to_have_attribute(
        "aria-disabled", "true"
    )


def _check_search_and_thresholds(ui):
    page = ui.page
    search = page.locator("#s2 input[placeholder]")
    search.fill("no such fixture work")
    expect(page.locator("#s2 .table-empty")).to_contain_text(
        "Совпадений нет", timeout=TIMEOUT
    )
    expect(page.locator("#s2 [data-export-changes]")).to_be_disabled()
    search.fill("Альфа")
    expect(page.locator("#s2 .changes-table tbody tr")).to_have_count(
        4, timeout=TIMEOUT
    )
    for sort in ["name", "percent", "delta"]:
        page.locator("#s2 [data-sort]").select_option(sort)
        ui.settled("#s2")
        expect(page.locator("#s2 .changes-table tbody tr")).to_have_count(4)
    search.fill("")
    ui.thresholds(0)
    expect(page.locator("#s2 .kpi [data-count]").nth(1)).to_have_text("▼ 4")
    page.locator("#s2 .kpi").nth(1).click()
    ui.settled("#s2")
    expect(page.locator("#s2 .changes-table tbody tr")).to_have_count(4)
    ui.thresholds(200)
    expect(page.locator("#s2 .kpi [data-count]").nth(1)).to_have_text("▼ 0")
    expect(page.locator("#s2 .changes-table tbody tr")).to_have_count(0)
    ui.thresholds(0)
    expect(
        page.locator("#s2 .match-note").get_by_role(
            "button", name="Показать все 4", exact=True
        )
    ).to_have_count(0)
    page.locator("#s2 .match-note").get_by_role(
        "button", name="Только значимые", exact=True
    ).click()
    expect(page.locator("#s2 .match-note")).to_contain_text("Значимые позиции · 4")
    ui.settled("#s2")
    ui.print_view("#s2")
    ui.record("02-unequal-interval-changes", "#s2")


def _check_complete_exports(ui, scratch):
    page = ui.page
    ui.csv_export("referenceChangesCsv", scratch / "changes.csv")
    ui.csv_export("referenceSummaryCsv", scratch / "summary.csv")
    _check_detail_exports(page, scratch, ui.scope(), ui.evidence)
    _check_trend_exports(page, scratch, ui.scope(), ui.evidence)


def _check_absent_baseline(ui):
    page = ui.page
    # Partially observed current interval and wholly absent baseline.
    ui.navigate("Сводка")
    ui.select_period("День", "2023-12-31", "2024-01-01")
    ui.summary(20, 2)
    expect(page.locator("#s1 .metric-sample").first).to_have_text("Почему недоступно?")
    expect(page.locator("#s1 .quality-notice")).to_contain_text("Итоги частичные")
    expect(page.locator("#s1 .quality-notice")).to_contain_text(
        "За базовый интервал нет пригодных данных"
    )
    assert all(
        "частичные данные" in text
        for text in page.locator("#s1 table tbody tr").all_text_contents()
    )
    ui.record("03-partial-adjacent-year")


def _check_partial_summary(ui, scratch):
    page = ui.page
    # Each interval contains exactly one real day and one missing day.
    current = ui.select_period("День", "2024-12-31", "2025-01-01", baseline="year")
    assert (
        current["from"],
        current["to"],
        current["baseFrom"],
        current["baseTo"],
    ) == ("2024-12-31", "2025-01-01", "2023-12-31", "2024-01-01"), current
    ui.summary(20, 2)
    reason = "Сравнение по доступным отчётам"
    expect(page.locator("#s1 .quality-counters")).to_contain_text("Пропусков: 8")
    info = page.locator("#s1 .quality-info")
    detail = page.locator("#s1 .quality-details")
    expect(detail).not_to_be_visible()
    info.focus()
    info.press("Enter")
    expect(detail).to_be_visible()
    expect(detail).to_contain_text(reason)
    info.press("Space")
    expect(detail).not_to_be_visible()
    expect(info).to_be_focused()
    expect(page.locator("#s1 .metric-delta").first).to_contain_text("Без изменений")
    frame = ui.print_view("#s1", comparable=0, scenario="partial")
    assert all(
        text in frame["context"]
        for text in (
            reason,
            "База: пропусков отчётов — 4",
            "Анализ: пропусков отчётов — 4",
        )
    ), frame
    assert [_number(n) for n in frame["comparison"][0][1:5]] == [
        20,
        20,
        0,
        0,
    ], frame
    ui.csv_export(
        "referenceSummaryCsv",
        scratch / "partial-summary.csv",
        coverage="partial",
    )
    assert all(
        [_number(v) for v in row.locator("td").all_text_contents()[1:]]
        == [5, 0.5, 25, 10, 0]
        for row in page.locator("#s1 table tbody tr").all()
    )
    check_partial_comparison_details(page, ui.organizations)


def _check_partial_changes(ui, scratch):
    page = ui.page
    ui.navigate("Анализ изменений")
    expect(page.locator("#s2 .table-empty")).to_contain_text("Значимых изменений нет")
    page.locator("#s2 .match-note").get_by_role(
        "button", name="Показать все 4", exact=True
    ).click()
    ui.settled("#s2")
    expect(page.locator("#s2 .changes-table tbody tr")).to_have_count(4)
    expect(page.locator("#s2 .quality-notice")).to_contain_text(
        "изменения по доступным отчётам"
    )
    expect(page.locator("#s2 .quality-notice")).to_contain_text("Пропусков: 8")
    frame = ui.print_view("#s2", comparable=0, scenario="partial")
    assert (
        "Изменения в таблице рассчитываются по доступным отчётам" in frame["context"]
    ), frame
    assert len(frame["changes"]) == 4, frame
    assert all(
        [_number(n) for n in row[2:6]] == [5, 5, 0, 0] for row in frame["changes"]
    ), frame
    ui.csv_export(
        "referenceChangesCsv",
        scratch / "partial-changes.csv",
        coverage="partial",
    )
    ui.record("03b-both-intervals-partial", "#s2")
    page.locator("#s2 .match-note").get_by_role(
        "button", name="Только значимые", exact=True
    ).click()


def _check_empty_periods(ui, scratch):
    page = ui.page
    ui.navigate("Сводка")
    ui.select_period("День", "2023-12-29", "2023-12-30")
    ui.summary(None, None, None)
    ui.csv_export(
        "referenceSummaryCsv", scratch / "empty-summary.csv", coverage="empty"
    )
    ui.csv_export(
        "referenceChangesCsv", scratch / "empty-changes.csv", coverage="empty"
    )
    ui.navigate("Анализ изменений")
    expect(page.locator("#s2 .table-empty")).to_contain_text("Нет сопоставимых позиций")
    expect(page.locator("#s2 [data-export-changes]")).to_be_disabled()
    ui.record("04-empty-not-zero", "#s2")


def _check_unset_organizations(ui, scratch):
    page = ui.page
    # An unset organization selection is valid UI state, not an export of zeros.
    ui.fold()
    page.locator('#reportShell [data-pick="orgs"]').click()
    dialog = page.locator("#sheet")
    dialog.get_by_role("button", name="Снять выбор", exact=True).click()
    dialog.get_by_role("button", name="Применить", exact=True).click()
    apply_filter_edits(page)
    expect(page.locator("#s2 .table-empty")).to_contain_text(
        "Выберите периоды и подразделения"
    )
    bad = ui.request(organizations=[])
    path = scratch / "unset.csv"
    try:
        _api(page, "referenceSummaryCsv", bad, str(path))
    except PlaywrightError:
        pass
    else:
        raise AssertionError("Unset organizations produced an invented CSV summary")
    assert not path.exists()
    ui.fold()
    page.locator('#reportShell [data-pick="orgs"]').click()
    dialog.get_by_role("button", name="Выбрать все", exact=True).click()
    dialog.get_by_role("button", name="Применить", exact=True).click()
    apply_filter_edits(page)


def _open_annual_coverage(ui):
    page = ui.page
    # Real year matrix has twelve 31-day pages, without adding test reports.
    ui.navigate("Сводка")
    ui.select_period("Год", "2024-01-01", baseline="year")
    ui.summary(7320, 732)
    trigger = page.locator("#s1 .metric-sample").first
    sheet = ui.open_quality(trigger)
    expect(sheet).to_be_visible()
    periods = sheet.locator('[data-sql-pager="coverage-periods"]')
    expect(periods).to_have_attribute("data-sql-window", "0", timeout=TIMEOUT)
    expect(sheet.locator("td.coverage-ok")).to_have_count(124)
    # Jump directly to December, whose final window contains 25 days.
    periods.locator('[data-page-action="choose"]').click()
    periods.locator('[data-page-number="12"]').click()
    expect(periods).to_have_attribute("data-sql-window", "11", timeout=TIMEOUT)
    expect(sheet.locator(".coverage-matrix thead")).to_contain_text("31.12.2024")
    expect(sheet.locator("td.coverage-ok")).to_have_count(100)
    # Cross one SQL boundary backwards, then activate the first cell. Its
    # automatic scroll into view must keep the selected November window.
    periods.locator('[data-page-action="previous"]').click()
    expect(periods).to_have_attribute("data-sql-window", "10", timeout=TIMEOUT)
    expect(sheet.locator("td.coverage-ok")).to_have_count(124)
    november_cell = sheet.locator(".coverage-cell-action").first
    november_cell.click()
    inspection = sheet.locator(".coverage-inspection")
    expect(inspection.locator(".coverage-report")).to_have_count(1, timeout=TIMEOUT)
    expect(inspection.get_by_role("heading").first).to_contain_text("06.11.2024")
    expect(periods).to_have_attribute("data-sql-window", "10")
    inspection.get_by_role("button", name="Закрыть подробности", exact=True).click()
    expect(november_cell).to_be_focused()
    periods.locator('[data-page-action="choose"]').click()
    periods.locator('[data-page-number="1"]').click()
    expect(periods).to_have_attribute("data-sql-window", "0", timeout=TIMEOUT)
    expect(sheet.locator(".coverage-matrix thead")).to_contain_text("01.01.2024")
    expect(sheet.locator("td.coverage-ok")).to_have_count(124)
    return trigger, sheet


def _check_source_evidence(ui, sheet):
    page = ui.page
    cell = sheet.locator(".coverage-cell-action").first
    cell.click()
    inspection = sheet.locator(".coverage-inspection")
    expect(inspection).to_be_visible()
    expect(inspection.locator(".coverage-report")).to_have_count(1, timeout=TIMEOUT)
    detail = inspection.locator(".coverage-report > details")
    detail.locator(":scope > summary").click()
    expect(inspection.locator(".coverage-source-evidence")).to_contain_text(
        "Лист отчёта: Q1", timeout=TIMEOUT
    )
    expect(inspection).to_contain_text("Признак явного нуля: нет.")
    expect(inspection).to_contain_text("Полнота источника не установлена.")
    source_notes = inspection.get_by_role(
        "button", name="Замечания источника", exact=True
    )
    ui.evidence["source_notes_available"] = bool(source_notes.count())
    if source_notes.count():
        source_notes.click()
        expect(inspection).to_contain_text(
            "Признак нуля отчёта с общими замечаниями", timeout=TIMEOUT
        )
        inspection.get_by_role(
            "button", name="Замечания выбранного отчёта", exact=True
        ).click()
        expect(inspection).to_contain_text("Признак явного нуля: нет.", timeout=TIMEOUT)
    expect(
        inspection.get_by_role("button", name="Следующие замечания →", exact=True)
    ).to_have_count(0)
    expect(inspection.locator('[data-sql-pager="coverage-notes"]')).not_to_be_visible()
    expect(inspection).not_to_contain_text("Показано 0 из 0")
    ui.evidence["diagnostic_paging"] = (
        "No further diagnostic rows in the zero-issue fixture."
    )
    ui.record("05-current-quality-evidence", "#sheet")
    detail.locator(":scope > summary").focus()
    page.keyboard.press("Escape")
    assert not detail.evaluate("(node) => node.open")
    expect(inspection).to_be_visible()
    expect(sheet).to_be_visible()
    page.keyboard.press("Escape")
    expect(inspection).not_to_be_visible()
    expect(sheet).to_be_visible()
    expect(cell).to_be_focused()


def _check_baseline_dismissal(ui, trigger, sheet):
    page = ui.page
    sheet.get_by_role("button", name="База сравнения", exact=True).click()
    expect(sheet.locator("td.coverage-missing")).to_have_count(124, timeout=TIMEOUT)
    sheet.locator(".coverage-cell-action").first.click()
    expect(sheet.locator(".coverage-inspection")).to_contain_text(
        "Нет сохранённого отчёта", timeout=TIMEOUT
    )
    sheet.get_by_role("button", name="Закрыть подробности", exact=True).click()
    expect(sheet).to_be_visible()
    page.keyboard.press("Escape")
    expect(sheet).not_to_be_visible()
    expect(trigger).to_be_focused()
    # Reopening and explicit dismissal use the same normal route.
    ui.open_quality(trigger)
    expect(sheet.locator("td.coverage-ok")).to_have_count(124, timeout=TIMEOUT)
    sheet.get_by_role("button", name="Закрыть", exact=True).click()
    expect(sheet).not_to_be_visible()
    ui.record("06-baseline-quality-and-dismissal")


def _verify_read_only_snapshot(ui):
    page = ui.page
    assert _api(page, "nativeSettingsBootstrap")["revision"] == ui.revision
    final = _api(page, "managementReportSummary", ui.revision, {"report_type": "day"})
    assert final["reports"] == 366 and math.isclose(final["amount"], 7320), final
    assert page.evaluate("window.unifiedOriginal.state.reports.length") == 0


def _restore_reference_view(ui, initial_viewport):
    page = ui.page
    page.emulate_media(media="screen")
    if page.evaluate("Boolean(window.__referenceSmokePrint)"):
        page.evaluate(
            "window.print=window.__referenceSmokePrint;delete window.__referenceSmokePrint"
        )
    for dialog in ["dialog.period-calendar[open]", "#sheet[open]"]:
        if page.locator(dialog).count():
            page.locator(dialog).evaluate("(node) => node.close()")
    # Restore through the real visible reset route; native data are untouched.
    ui.fold()
    page.locator("#reportShell .filter-reset").click()
    apply_filter_edits(page)
    page.locator("#sharedHeader .main-nav").get_by_role(
        "button", name="Сводка", exact=True
    ).click()
    if initial_viewport:
        page.set_viewport_size(initial_viewport)
    else:
        # Installed WebView2 connected over CDP has no configured viewport.
        session = page.context.new_cdp_session(page)
        try:
            session.send("Emulation.clearDeviceMetricsOverride")
        finally:
            session.detach()


def check_reference_data(page, output):
    output = Path(output)
    output.mkdir(parents=True, exist_ok=True)
    snapshot = _api(page, "nativeSettingsBootstrap")
    revision, organizations = snapshot["revision"], snapshot["org_names"]
    assert snapshot["reports"] == 366 and len(organizations) == 4, snapshot
    original = _api(page, "managementReportSummary", revision, {"report_type": "day"})
    assert original["reports"] == 366 and math.isclose(original["amount"], 7320), (
        original
    )
    assert page.evaluate("window.unifiedOriginal.state.reports.length") == 0
    ui = _ReferenceData(page, output, revision, organizations)
    initial_viewport = page.viewport_size
    try:
        current = _check_selected_day(ui)
        _check_day_comparison(ui)
        _check_day_quality(ui, current)
        _check_unequal_months(ui)
        _check_search_and_thresholds(ui)
        with tempfile.TemporaryDirectory(prefix="analiz-reference-data-") as scratch:
            scratch = Path(scratch)
            _check_complete_exports(ui, scratch)
            _check_absent_baseline(ui)
            _check_partial_summary(ui, scratch)
            _check_partial_changes(ui, scratch)
            _check_empty_periods(ui, scratch)
            _check_unset_organizations(ui, scratch)
        trigger, sheet = _open_annual_coverage(ui)
        _check_source_evidence(ui, sheet)
        _check_baseline_dismissal(ui, trigger, sheet)
        _verify_read_only_snapshot(ui)
    finally:
        _restore_reference_view(ui, initial_viewport)
