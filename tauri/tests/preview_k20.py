"""K20 and K-005 on synthetic daily reports. One count unit across all works."""

import csv
import io

from playwright.sync_api import expect
from test_reference_summary_average_csv import (
    KNOWN,
    PAIRED,
    Division,
    Expected,
    check_summary_csv,
)

DAYS = ["2024-01-04", "2024-01-05", "2024-01-06"]
PAIRED_TEXT = PAIRED + " — 10,00, было 8,00, +25%"
KNOWN_TEXT = KNOWN + " — 5,00"


def workbook(root, org):
    from windows_smoke import quality_evidence_xlsx

    # K-005 has its own day. Neither Zero nor Beta enters either side of K20.
    rows = [
        ["Работа", "Количество", "Сумма"] * 3,
        [org, 2, 17, org, 2, 16, org, 4, 20],
        ["Alpha", 2, 10, "Alpha", 2, 16, "Alpha", 2, 20],
        ["Zero", 0, 0, None, None, None, "Gamma", 2, None],
        ["Beta", None, 7],
    ]
    path = root / "observed.xlsx"
    path.write_bytes(quality_evidence_xlsx(rows))
    return path


def _check_ranking(page, revision, org, source_id):
    from windows_smoke import api

    day = DAYS[0]
    for data in ({"source_id": source_id}, {}):
        for division in (None, org):
            for metric, expected in (
                ("count", [("Alpha", 2), ("Zero", 0)]),
                ("amount", [("Alpha", 10), ("Beta", 7), ("Zero", 0)]),
                ("average", [("Alpha", 5)]),
            ):
                rank = api(
                    page, "nativeAnalysisRanking", revision, "day", day, day,
                    [org], division, metric, "selectable", None, None, data,
                )
                rows = [(row["name"], row[metric]) for row in rank["rows"]]
                assert rows == expected, (data, division, metric, rank)
                if metric == "amount":
                    assert rank["rows"][1]["count"] is None, rank


def _expected(org, revision):
    _, previous, current = DAYS
    context = (
        ("Сводка доступных данных", current, current),
        ("База сравнения", previous, previous),
        ("Тип исходных отчётов", "day"),
        ("Данные", "Общий итог"),
        ("Ревизия", str(revision)),
        ("Область работ", "Все работы"),
        ("Выбранные подразделения", org),
        ("Подразделения с полными отчётами", "1", "1", org),
        (
            "Выборка сравнения",
            (
                "Сводные итоги учитывают доступные отчёты выбранных "
                "подразделений. Пропуск не означает ноль."
            ),
        ),
        ("Состав сравнения", org, "полные отчёты за оба интервала"),
        ("Качество данных", "Сравниваются известные суммы. На разницу могут влиять пропуски в Excel."),
        ("Анализ", "Количество для среднего по сопоставимым строкам", "2", "Всего известно", "4"),
    )
    partial = "частичные данные, есть строки без суммы"
    return Expected(
        context, (16, 20, 4, 25), (2, 4, 2, 100), (8, 10, 2, 25), 5,
        (Division(org, 20, 4, 100, 10, partial, 4),), 100, "По заполненным строкам",
    )


def _legacy_bytes(checked_rows):
    # D-022 preserves K-003 only in the old format. All other fields and the
    # byte encoding must agree with the independently verified paired export.
    rows = [
        tuple("Сумма / количество" if cell == PAIRED else cell for cell in row)
        for row in checked_rows if not row or row[0] != KNOWN
    ]
    rows[-1] = ("Итого", "20", "4", "100", "5", "По доступным данным", "4")
    stream = io.StringIO(newline="")
    csv.writer(stream, delimiter=";", quoting=csv.QUOTE_ALL, lineterminator="\r\n").writerows(rows)
    return stream.getvalue().encode("utf-8-sig")


def _check_csv(page, root, scope):
    from windows_smoke import api

    request = {
        "scope": scope, "metric": "amount", "percent": 0, "min_count": 0,
        "min_amount": 0, "kind": "all", "search": "", "sort": "name", "page": 0,
    }
    # As in F-32, exercise the real file writer separately from the native picker.
    paired = root / "paired.csv"
    default = root / "default.csv"
    legacy = root / "legacy.csv"
    api(page, "nativeDailySummaryCsv", request, str(paired), None, True)
    api(page, "nativeDailySummaryCsv", request, str(default))
    api(page, "nativeDailySummaryCsv", request, str(legacy), None, False)
    expected = _expected(scope["organizations"][0], scope["revision"])
    rows = check_summary_csv(paired, expected)
    assert default.read_bytes() == legacy.read_bytes() == _legacy_bytes(rows)


def check_csv_preview(page, *, both, known="5,00", paired="10,00"):
    explanation = page.locator("#summaryCsvExplanation")
    expect(explanation).to_be_visible()
    expect(explanation).to_contain_text("Только для следующего CSV")
    expect(explanation).to_contain_text("Сводка не изменится")
    footer = "Среднее в строке «Итого» — "
    rows = [footer + known + " " + KNOWN]
    if both:
        rows = [
            footer + paired + " По строкам с суммой и количеством",
            "Отдельная строка — " + known + " " + KNOWN,
        ]
    expect(explanation.locator(".csv-average")).to_have_text(rows)


def _check_keyboard(page):
    button = page.locator("#s1 .data-card .card-heading button")
    choice = page.locator("#summaryPairedCsv")
    expect(choice).to_have_accessible_name("Добавить второй расчёт среднего")
    table = page.locator("#s1 .data-card table")
    original = table.inner_text()
    expect(button).to_be_enabled()
    expect(choice).not_to_be_checked()
    check_csv_preview(page, both=False)
    button.press("Tab")
    expect(choice).to_be_focused()
    choice.press("Space")
    expect(choice).to_be_checked()
    check_csv_preview(page, both=True)
    expect(choice).to_be_focused()
    assert table.inner_text() == original
    choice.press("Shift+Tab")
    expect(button).to_be_focused()
    button.press("Tab")
    choice.press("Space")
    expect(choice).not_to_be_checked()
    check_csv_preview(page, both=False)
    # Sorting replaces the header nodes. Focus must follow the same column.
    sort = page.locator("#summaryResults .division-sort:visible").first
    sort.press("Enter")
    expect(sort).to_be_focused()
    order = page.locator("#summaryOrder")
    expect(order).to_be_visible()
    order.press("Enter")
    expect(order).to_be_focused()
    expect(page.locator("#summaryResults > #divisionChart:first-child")).to_be_visible()
    order.press("Space")
    expect(order).to_be_focused()
    expect(page.locator("#summaryResults > .data-card:first-child")).to_be_visible()
    # Emulate CSS viewports, without changing the system's DPI or the user profile.
    page.set_viewport_size({"width": 720, "height": 530})
    layout = page.locator("#summaryLayout")
    expect(layout).to_be_focused()
    for key, pressed in (("Enter", "true"), ("Space", "false")):
        layout.press(key)
        expect(layout).to_have_attribute("aria-pressed", pressed)
        expect(layout).to_be_focused()
        expect(layout).to_be_in_viewport(ratio=1)
    page.set_viewport_size({"width": 1320, "height": 900})
    expect(order).to_be_focused()


def _check_rows(rows, org):
    assert len(rows) == 2, rows
    assert rows[0][0].startswith(org) and rows[1][0] == "Итого", rows
    for row in rows:
        assert row[1:] == ["20,00", "4", "100,0%", "10,00", "+4,00"], row


def check_view(page, org, *, pdf=None):
    page.set_viewport_size({"width": 1320, "height": 900})
    card = page.locator('#s1 .metric-card[data-metric="average"]')
    expect(card.locator(".paired-average")).to_have_text(PAIRED_TEXT, timeout=30_000)
    expect(card.locator(".paired-average")).to_be_visible()
    expect(card.locator(".metric-name")).to_have_text(KNOWN + " —")
    expect(card.locator(".metric-value")).to_have_text("5,00")
    expect(page.locator("#summaryResults > .data-card:first-child")).to_be_visible()
    _check_keyboard(page)
    read = "rows => rows.map(row => Array.from(row.cells, cell => cell.textContent.trim()))"
    _check_rows(page.locator("#summaryResults .data-card :is(tbody,tfoot) tr").evaluate_all(read), org)
    # Keep the real print document attached while Chromium lays out its pages.
    # Only the renderer suite writes a PDF. No printer dialog on an installed client.
    page.emulate_media(media="print")
    try:
        page.evaluate("window.dispatchEvent(new Event('beforeprint'))")
        report = page.locator("#referencePrintDocument")
        expect(report.locator(".print-averages span")).to_have_text([PAIRED_TEXT, KNOWN_TEXT])
        expect(report.locator(".print-comparison tbody tr").last.locator("td")).to_have_text([
            "Сумма / количество по сопоставимым строкам", "8,00", "10,00", "+2,00", "+25,0%"
        ])
        _check_rows(report.locator(".print-organizations tbody tr").evaluate_all(read), org)
        if pdf is not None:
            expect(report.locator(".print-organizations")).to_be_visible()
            page.evaluate("document.fonts.ready")
            page.pdf(path=str(pdf), format="A4", prefer_css_page_size=True)
    finally:
        page.evaluate("window.dispatchEvent(new Event('afterprint'))")
        page.emulate_media(media="screen")
    expect(page.locator("#referencePrintDocument")).to_have_count(0)


def check_installed(page, root, org, source_id):
    from windows_smoke import api, select_standard_report, wait_for_app_state

    state = api(page, "nativeSettingsBootstrap")
    assert state["reports"] == 3, state
    revision = state["revision"]
    _check_ranking(page, revision, org, source_id)
    # The manual update check dismissed the picker without selecting a report.
    page.locator("#sharedHeader .main-nav").get_by_role(
        "button", name="Сводка", exact=True
    ).click()
    select_standard_report(page)
    wait_for_app_state(page, f"window.referenceFilters?.scope?.revision === {revision}", "K20")
    page.evaluate("""async ([org, day]) => {
        await referenceFilters.setOrganizations([org]);
        await referenceFilters.setMetric('amount');
        await referenceFilters.openImportedPeriod({kind:'day', from:day, to:day});
    }""", [org, DAYS[2]])
    scope = page.evaluate("analysisSummary.dailyPair(referenceFilters.scope)")
    assert scope == {
        "revision": revision, "organizations": [org], "data": {"source_id": None},
        "base": {"from": DAYS[1], "to": DAYS[1]},
        "current": {"from": DAYS[2], "to": DAYS[2]},
    }, scope
    summary = api(page, "nativeDailyAnalysisSummary", scope)
    before = summary["base"]["available_total"]
    after = summary["current"]["available_total"]
    assert (before["amount"], before["count"], before["average"]) == (16, 2, 8), before
    assert (after["amount"], after["count"], after["average"]) == (20, 4, 10), after
    assert (after["summary_average"], after["partial_average_quantity"]) == (5, 2), after
    check_view(page, org)
    _check_csv(page, root, scope)
    print("Installed WebView2 K20: 8 -> 10 (+25%), known 5, CSV both modes, "
          "print DOM, keyboard, K-005 zero retained and unknown excluded", flush=True)
