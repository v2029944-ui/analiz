"""Installed WebView2 acceptance for the paged folder/manual weekly import path."""

import io
import json
import re
import time
import zipfile
from pathlib import Path

from playwright.sync_api import expect
from reference_control_layout import check_control_layout
from reference_file_dialogs import OwnedFileDialogs


def two_sheet_workbook(single):
    """Distinct numeric totals make selecting the wrong sheet observable in SQLite."""
    with zipfile.ZipFile(io.BytesIO(single)) as source:
        files = {name: source.read(name) for name in source.namelist()}
    files["xl/workbook.xml"] = files["xl/workbook.xml"].replace(
        b"</sheets>", b'<sheet name="Second" sheetId="2" r:id="rId2"/></sheets>'
    )
    files["xl/_rels/workbook.xml.rels"] = files["xl/_rels/workbook.xml.rels"].replace(
        b"</Relationships>",
        b'<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/></Relationships>',
    )
    files["[Content_Types].xml"] = files["[Content_Types].xml"].replace(
        b"</Types>",
        b'<Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>',
    )
    files["xl/worksheets/sheet2.xml"] = re.sub(
        rb"<v>([^<]+)</v>",
        lambda match: ("<v>" + str(float(match[1]) * 2) + "</v>").encode(),
        files["xl/worksheets/sheet1.xml"],
    )
    output = io.BytesIO()
    with zipfile.ZipFile(output, "w", zipfile.ZIP_STORED) as archive:
        for name, value in files.items():
            archive.writestr(name, value)
    return output.getvalue()


# Keep windows_smoke imports local to avoid a cycle in the installed runner.
def _prepare_import_books(temporary):
    from windows_smoke import daily_workbook_bytes

    folder = temporary / "import-flow-101"
    folder.mkdir()
    single = daily_workbook_bytes()
    for index in range(100):
        (folder / f"{index:03}.xlsx").write_bytes(single)
    book = folder / "zz-two-sheet.xlsx"
    book.write_bytes(two_sheet_workbook(single))
    return folder, book


def _save_weekly_rule(page, folder, book):
    from windows_smoke import api, navigate, set_folder

    before = api(page, "nativeSettingsBootstrap")
    assert before["reports"] == 0, "This acceptance requires an isolated empty database"
    previous = api(page, "list")["folder"]
    navigate(page, "upload")
    expect(page.locator("#unifiedUploadImport")).to_have_attribute(
        "aria-pressed", "true"
    )
    expect(page.locator('#uploadStep [aria-current="step"]')).to_contain_text("Файл")
    expect(page.locator("#uploadParameterCard")).to_be_hidden()
    expect(page.locator("#uploadSourceFolder")).to_have_attribute(
        "aria-pressed", "true"
    )
    expect(page.locator("#uploadStructureExamples")).to_be_hidden()
    page.locator("#uploadSourceFile").click()
    expect(page.locator("#uploadStructureExamples")).to_be_visible()
    expect(page.locator("#inspectFile")).to_be_hidden()
    expect(page.locator("#uploadReviewCard")).to_be_hidden()
    expect(page.locator("#unifiedImportStatus")).to_be_empty()
    listing = set_folder(page, folder, [p.name for p in folder.glob("*.xlsx")])
    assert len(listing["files"]) == 101 and listing["files"][100]["name"] == book.name
    file = listing["files"][100]
    rule = {"format": "auto", "type": "week", "start": "2031-01-08", "sheet": "Second"}
    api(
        page,
        "nativeSetRuleChecked",
        file["name"],
        rule,
        listing["revision"],
        listing["folder"],
        file["nativeSignature"],
    )
    page.evaluate("window.unifiedUI.refresh()")
    return previous, rule


def _check_file_picker_preview(page, book, rule, confirmations, output):
    from windows_smoke import wait_for_text

    # The Windows file dialog can return a DOS path instead of the folder's verbatim path.
    # Start with this entry point before the folder row has populated any saved choices.
    dialogs = OwnedFileDialogs(confirmations)
    page.locator("#uploadSourceFile").click()
    expect(page.locator("#desktopSource")).to_be_hidden()
    expect(page.locator("#uploadSourceFile")).to_have_attribute("aria-pressed", "true")
    page.locator("#excelFile").click()
    title = "Выберите XLSX для нативного импорта"
    hwnd, owner = dialogs.find(title)
    dialogs.open_file_for_preview(
        hwnd, owner, title, book, output / "import-flow-xlsx-picker.png"
    )
    wait_for_text(page, "#excelFileStatus", book.name)
    expect(page.locator("#uploadParameterCard")).to_be_visible()
    expect(page.locator("#uploadStructureExamples")).to_be_hidden()
    check_control_layout(page)
    expect(page.locator("#sheetSelect")).to_have_value("xl/worksheets/sheet2.xml")
    expect(page.locator("#importType")).to_have_value("week")
    expect(page.locator("#importWeek")).to_have_value(rule["start"])
    page.locator("#inspectFile").click()
    wait_for_text(page, "#unifiedImportStatus", "Проверка завершена", 90_000)
    expect(page.locator('#uploadStep [aria-current="step"]')).to_contain_text(
        "Сохранение"
    )
    expect(page.locator("#saveImport")).to_have_text("Сохранить в личную базу")
    picker_counts = page.locator("#importPreview .kpi strong").all_text_contents()[:2]
    expect(page.locator("#importPreview")).to_contain_text("08.01.2031 — 18.02.2031")
    expect(page.locator("#sheetSelect")).to_be_enabled()
    page.locator("#importType").select_option("day")
    expect(page.locator("#importPreview")).to_be_empty()
    return picker_counts


def _open_last_folder_row(page, book, rule):
    from windows_smoke import wait_for_text

    page.locator("#uploadSourceFolder").click()
    page.locator("#sourceFolderRefresh").click()
    expect(page.locator("#sourceFolderRefresh")).to_be_enabled()
    wait_for_text(page, "#sourceFolderCount", "101")
    pager = page.locator('[data-sql-pager="sourceFolderRows"]')
    pager.locator('[data-page-action="choose"]').click()
    # A file watcher may deliver another scan while the page picker is open.
    page.evaluate("window.unifiedReports.refreshFolder()")
    expect(pager.locator('[data-page-action="choose"]')).to_have_attribute(
        "aria-expanded", "true"
    )
    pager.locator('[data-page-number="2"]').click()
    expect(pager.locator("[data-page-range]")).to_contain_text("51–100 из 101")
    expect(page.locator("#sourceFolderRows tr")).to_have_count(50)
    pager.locator('[data-page-action="choose"]').click()
    pager.locator('[data-page-number="3"]').click()
    expect(pager.locator("[data-page-range]")).to_contain_text("101–101 из 101")
    row = page.locator("#sourceFolderRows tr").filter(has_text=book.name)
    expect(row).to_be_visible()
    expect(page.locator("#excelFile")).to_be_hidden()
    expect(page.locator("#uploadSourceFolder")).to_have_attribute(
        "aria-pressed", "true"
    )
    expect(page.locator("#sourceFolderRows tr")).to_have_count(1)
    row.get_by_role(
        "button", name="Открыть для проверки " + book.name, exact=True
    ).click()
    expect(page.locator("#uploadSelectedBook")).to_contain_text(book.name)
    expect(page.locator("#sheetSelect")).to_have_value("xl/worksheets/sheet2.xml")
    expect(page.locator("#importType")).to_have_value("week")
    expect(page.locator("#importWeek")).to_have_value(rule["start"])


def _folder_preview(page, book):
    from windows_smoke import api

    listing = api(page, "list")
    file = next(f for f in listing["files"] if f["name"] == book.name)
    lease = api(page, "nativeFolderImportSession", True)
    try:
        return api(
            page,
            "nativeFolderImportPreview",
            {
                "session": lease,
                "folder": listing["folder"],
                "revision": listing["revision"],
                "name": file["name"],
                "signature": file["nativeSignature"],
            },
        )
    finally:
        api(page, "nativeFolderImportSession", False)


def _compare_weekly_previews(page, auto, picker_counts):
    from windows_smoke import wait_for_text

    started = time.monotonic()
    page.locator("#inspectFile").click()
    wait_for_text(page, "#unifiedImportStatus", "Проверка завершена", 90_000)
    assert auto["reportCount"] == 6 and auto["rowCount"] == 12
    assert auto["periodRange"] == {
        "kind": "week",
        "from": "2031-01-08",
        "to": "2031-02-18",
    }
    expect(page.locator("#importPreview")).to_contain_text("08.01.2031 — 18.02.2031")
    assert picker_counts == [str(auto["reportCount"]), str(auto["rowCount"])], (
        picker_counts
    )
    assert page.locator("#importPreview .kpi strong").first.inner_text() == str(
        auto["reportCount"]
    )
    assert page.locator("#importPreview .kpi strong").nth(1).inner_text() == str(
        auto["rowCount"]
    )
    expect(page.locator("#saveDailyFolderRule")).not_to_be_visible()
    return started


def _check_sheet_and_date_changes(page, rule):
    from windows_smoke import wait_for_text

    # Invalidating parameters must remove the old figures at once and block writes.
    page.locator("#importType").select_option("day")
    expect(page.locator("#importPreview")).to_be_empty()
    expect(page.locator("#saveImport")).to_be_disabled()
    page.locator("#importType").select_option("week")
    page.locator("#inspectFile").click()
    wait_for_text(page, "#unifiedImportStatus", "Проверка завершена", 90_000)

    # A different sheet has a deliberately delayed last set. Only the dates
    # and doubled amounts of the newly reviewed second sheet may reach SQLite.
    def choose_date(trigger, value):
        page.locator(trigger).click()
        calendar = page.locator("dialog.period-calendar[open]")
        calendar.locator('[data-stamp="' + value + '"]').click()
        calendar.get_by_role("button", name="Подтвердить", exact=True).click()

    page.locator("#sheetSelect").select_option("xl/worksheets/sheet1.xml")
    choose_date("#importWeek + .ref-calendar-field", "2031-01-01")
    page.locator("#inspectFile").click()
    wait_for_text(page, "#unifiedImportStatus", "Проверка завершена", 90_000)
    if not page.locator("#importAdvanced").evaluate("node=>node.open"):
        page.locator("#importAdvanced > summary").click()
    choose_date(
        '#importPeriodDates input[data-ordinal="5"] + .ref-calendar-field', "2031-02-26"
    )
    page.locator("#inspectFile").click()
    expect(page.locator("#importPreview")).to_contain_text(
        "01.01.2031 — 04.03.2031", timeout=90_000
    )
    page.locator("#sheetSelect").select_option("xl/worksheets/sheet2.xml")
    choose_date("#importWeek + .ref-calendar-field", rule["start"])
    expect(page.locator("#saveImport")).to_be_disabled()
    page.locator("#inspectFile").click()
    expect(page.locator("#importPreview")).to_contain_text(
        "08.01.2031 — 18.02.2031", timeout=90_000
    )
    expect(page.locator("#unifiedAcceptOverlap, #unifiedAcceptQuality")).to_have_count(
        0
    )


def _save_weekly_import(page, confirmations):
    from windows_smoke import wait_for_text

    confirmations.cancel_then_accept(
        page.locator("#saveImport"),
        "Повторно проверить Excel и сохранить 6 отчётов",
        cancel_focus=page.locator("#importReviewHeading"),
    )
    wait_for_text(page, "#unifiedImportStatus", "Сохранено отчётов: 6", 90_000)
    expect(
        page.get_by_role("button", name="Открыть загруженный период", exact=True)
    ).to_have_count(0)
    page.locator('.upload-outcome[data-kind="saved"]').get_by_role(
        "button", name="Открыть список отчётов", exact=True
    ).click()
    expect(page.locator("#unifiedUploadList")).to_have_attribute("aria-pressed", "true")
    expect(page.locator("#reports")).to_contain_text("Недельный отчёт")


def _check_saved_weeks(page, output, picker_counts, auto, started):
    from windows_smoke import api

    scope = page.evaluate("window.referenceFilters.scope")
    assert scope is None or scope["type"] == "day" and scope["source"] == "daily", scope
    snapshot = api(page, "nativeSettingsBootstrap")
    summary = api(
        page,
        "managementReportSummary",
        snapshot["revision"],
        {"report_type": "week", "from": "2031-01-08", "to": "2031-02-18"},
    )
    assert summary["reports"] == 6 and abs(summary["amount"] - 5460) < 0.000001, summary
    saved = api(
        page,
        "managementReportWindow",
        snapshot["revision"],
        {"report_type": "week"},
        0,
        50,
    )
    starts = sorted(r["start"] for r in saved["rows"])
    assert starts == [
        "2031-01-08",
        "2031-01-15",
        "2031-01-22",
        "2031-01-29",
        "2031-02-05",
        "2031-02-12",
    ], starts
    page.screenshot(path=str(output / "import-flow-second-sheet-week.png"))
    (output / "import-flow.json").write_text(
        json.dumps(
            {
                "folderRows": 101,
                "selectedSheet": "Second",
                "nativePickerPreview": {
                    "sheet": "Second",
                    "reportCount": int(picker_counts[0]),
                    "rowCount": int(picker_counts[1]),
                },
                "automaticPreview": {
                    k: auto[k] for k in ("reportCount", "rowCount", "periodRange")
                },
                "savedWeeklyStarts": starts,
                "savedWeeklySummary": summary,
                "manualPreviewAndSaveSeconds": time.monotonic() - started,
                "scope": scope,
            },
            ensure_ascii=False,
            indent=2,
        ),
        encoding="utf-8",
    )
    return snapshot


def _check_auto_daily_preview(page, book, output, snapshot):
    # The SAME valid auto rule must detect a daily book after its source changes.
    # This is preview-only; the six saved weekly reports and revision stay intact.
    from test_daily_wide import wide_xlsx
    from windows_smoke import api, navigate, wait_for_text

    book.write_bytes(wide_xlsx(2024))
    navigate(page, "upload")
    page.locator("#unifiedUploadImport").click()
    expect(page.locator("#unifiedUploadImport")).to_have_attribute(
        "aria-pressed", "true"
    )
    page.locator("#uploadSourceFolder").click()
    page.locator("#sourceFolderRefresh").click()
    expect(page.locator("#sourceFolderRefresh")).to_be_enabled()
    pager = page.locator('[data-sql-pager="sourceFolderRows"]')
    if not page.locator("#sourceFolderRows tr").filter(has_text=book.name).is_visible():
        pager.locator('[data-page-action="choose"]').click()
        pager.locator('[data-page-number="3"]').click()
    expect(pager.locator("[data-page-range]")).to_contain_text("101–101 из 101")
    page.locator("#sourceFolderRows tr").filter(has_text=book.name).get_by_role(
        "button", name="Открыть для проверки " + book.name, exact=True
    ).click()
    expect(
        page.locator('#importLayoutChoices [data-layout="daily-wide"]')
    ).to_have_attribute("aria-pressed", "true", timeout=90_000)
    expect(page.locator("#sheetSelect")).not_to_be_visible()
    page.locator("#inspectFile").click()
    wait_for_text(page, "#unifiedImportStatus", "Проверка завершена", 90_000)
    assert page.locator("#importPreview .kpi strong").first.inner_text() == "366"
    auto_daily = _folder_preview(page, book)
    assert auto_daily["reportCount"] == 366
    expect(page.locator("#importPreview")).to_contain_text(
        " — ".join(".".join(reversed(auto_daily["periodRange"][key].split("-"))) for key in ("from", "to"))
    )
    assert api(page, "nativeRevision") == snapshot["revision"]
    page.screenshot(path=str(output / "import-flow-auto-daily-preview.png"))


def check_reference_import_flow(page, temporary, confirmations, output):
    from windows_smoke import api, invoke, navigate

    temporary, output = Path(temporary), Path(output)
    folder, book = _prepare_import_books(temporary)
    previous, rule = _save_weekly_rule(page, folder, book)
    picker_counts = _check_file_picker_preview(page, book, rule, confirmations, output)
    _open_last_folder_row(page, book, rule)
    auto = _folder_preview(page, book)
    started = _compare_weekly_previews(page, auto, picker_counts)
    _check_sheet_and_date_changes(page, rule)
    _save_weekly_import(page, confirmations)
    snapshot = _check_saved_weeks(page, output, picker_counts, auto, started)
    _check_auto_daily_preview(page, book, output, snapshot)

    api(page, "unifiedClearReports", snapshot["revision"])
    invoke(page, "set_folder", {"folder": previous})
    assert page.evaluate("window.unifiedUI.refresh()")["reports"] == 0
    navigate(page, "upload")
    page.locator("#uploadSourceFolder").click()
    page.locator("#sourceFolderRefresh").click()
