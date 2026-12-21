"""Installed manual period previews on the disposable personal-v6 profile."""

import io
import json
import sqlite3
from contextlib import closing
from hashlib import sha256
from xml.sax.saxutils import escape
from zipfile import ZipFile

from playwright.sync_api import expect

ARCHIVES = (
    ("week", "2024-01-08", "2024-01-14", 700, "Архивная работа за неделю"),
    ("month", "2024-02-01", "2024-02-29", 2900, "Архивная работа за месяц"),
)
PICKER = "Выберите XLSX для нативного импорта"


def seed_period_archives(database, organization):
    # Called after the verified, empty v4 fixture has closed. Startup indexes
    # these legacy report JSON rows before the normal v6 activation copies them.
    with closing(sqlite3.connect(database.as_uri() + "?mode=rw", uri=True)) as db, db:
        assert db.execute("PRAGMA user_version").fetchone() == (4,)
        assert db.execute("SELECT count(*) FROM reports").fetchone() == (0,)
        for kind, start, end, amount, work in ARCHIVES:
            report_id = f"fixture-archive-{kind}"
            report = {
                "id": report_id,
                "type": kind,
                "start": start,
                "end": end,
                "rows": [
                    {
                        "work": work,
                        "organization": organization,
                        "count": 1,
                        "amount": amount,
                    }
                ],
            }
            db.execute(
                "INSERT INTO reports(id,report_type,period_start,period_end,json) VALUES(?,?,?,?,?)",
                (report_id, kind, start, end, json.dumps(report, ensure_ascii=False)),
            )
    return len(ARCHIVES)


def period_workbooks(profile, orgs):
    from reference_import_flow import two_sheet_workbook
    from windows_smoke import daily_workbook_bytes, quality_evidence_xlsx

    week = profile / "period-week.xlsx"
    with (
        ZipFile(io.BytesIO(two_sheet_workbook(daily_workbook_bytes()))) as source,
        ZipFile(week, "w") as target,
    ):
        for name in source.namelist():
            data = source.read(name)
            if name == "xl/worksheets/sheet1.xml":
                # The first sheet has headers alone. A successful preview of
                # twelve rows must use the explicitly selected second sheet.
                data = data.split(b"</row>", 1)[0] + b"</row></sheetData></worksheet>"
            if name == "xl/worksheets/sheet2.xml":
                for original, current in zip(("СМУ16", "АВТО"), orgs[:2], strict=True):
                    data = data.replace(
                        f"<t>{original}</t>".encode(),
                        f"<t>{escape(current)}</t>".encode(),
                    )
            target.writestr(name, data)
    month = profile / "period-month.xlsx"
    month.write_bytes(
        quality_evidence_xlsx(
            [
                ["Работа", "2024-02-01", None],
                [None, "Количество", "Сумма"],
                [escape(orgs[0]), 1, 2900],
                ["Контрольный месяц", 1, 2900],
                ["Итого", 1, 2900],
            ]
        )
    )
    return week, month


def database_fingerprint(database):
    # Include uncheckpointed data as well as the SQLite main file.
    wal = database.with_name(database.name + "-wal")
    return tuple(
        sha256(path.read_bytes()).hexdigest() if path.exists() else None
        for path in (database, wal)
    )


def check_period_reports_and_daily_totals(
    page, revision, organization, periods, *, detail_amounts=None
):
    from windows_smoke import api, navigate

    navigate(page, "upload")
    page.locator("#unifiedUploadList").click()
    for _, start, end, amount, work in periods:
        record = page.locator(
            f'#reports .report-record[data-start="{start}"][data-end="{end}"]'
        )
        formatted = page.evaluate(
            'amount => window.unifiedUI.fmt(amount,"amount")', amount
        )
        expect(record).to_contain_text(formatted)
        record.get_by_role("button", name="Открыть", exact=True).click()
        details = (
            page.locator("#unifiedReportRows").get_by_role("row").filter(has_text=work)
        )
        detail_amount = (detail_amounts or {}).get(work, amount)
        expect(details).to_contain_text(
            page.evaluate(
                'amount => window.unifiedUI.fmt(amount,"amount")', detail_amount
            )
        )
        page.get_by_role("button", name="К списку отчётов", exact=True).click()

        request = {
            "revision": revision,
            "data": {},
            "organizations": [organization],
            "base": {"from": "2024-01-06", "to": "2024-01-06"},
            "current": {"from": start, "to": end},
        }
        summary = api(page, "nativeDailyAnalysisSummary", request)
        base, current = summary["base"], summary["current"]
        # A lacks one amount and B lacks a quantity. Their known cells still
        # contribute to the combined day while the complete totals are unknown.
        assert summary["data"]["source_id"] is None, (request, summary)
        assert (
            base["available_reports"],
            base["available_total"]["amount"],
            base["available_total"]["count"],
            base["total"]["amount"],
            base["total"]["count"],
            base["amount_missing_rows"],
            base["quantity_missing_rows"],
        ) == (1, 190, 15, None, None, True, True), (request, base)
        assert (
            current["available_reports"],
            current["available_total"]["amount"],
            current["available_total"]["count"],
            current["total"]["amount"],
            current["total"]["count"],
        ) == (0, None, None, None, None), (request, current)


def check_personal_period_preview(
    page, profile, database, confirmations, previous_token
):
    from reference_file_dialogs import OwnedFileDialogs
    from windows_smoke import (
        api,
        assert_rejected,
        invoke,
        set_calendar_field,
        wait_for_text,
    )

    status = invoke(page, "shared_workspace_status")
    assert (
        status["diagnostic_personal_excel"]
        and status["workspace_token"] != previous_token
    )
    revision = confirmations.revision()
    orgs = api(page, "nativeSettingsBootstrap")["org_names"]
    check_period_reports_and_daily_totals(page, revision, orgs[0], ARCHIVES)

    baseline = database_fingerprint(database)
    week, month = period_workbooks(profile, orgs)
    dialogs = OwnedFileDialogs(confirmations)
    page.locator("#unifiedUploadImport").click()
    page.locator("#uploadSourceFile").click()
    picker = page.locator("#excelFile")
    save = page.locator("#saveImport")

    def choose(book, kind, layout, field, date):
        picker.click()
        hwnd, owner = dialogs.find(PICKER)
        dialogs.open_file_for_preview(
            hwnd, owner, PICKER, book, profile / (book.stem + ".png")
        )
        wait_for_text(page, "#excelFileStatus", book.name)
        page.locator("#importType").select_option(kind)
        page.locator(f'#importLayoutChoices [data-layout="{layout}"]').click()
        set_calendar_field(page, field, date)

    def inspect(start, end, reports, rows, replacements):
        page.locator("#inspectFile").click()
        wait_for_text(page, "#unifiedImportStatus", "Проверка завершена.", 90_000)
        preview = page.locator("#importPreview")
        expect(
            preview.get_by_role("row").filter(has=page.get_by_text(".".join(reversed(start.split("-"))), exact=True))
        ).to_contain_text(".".join(reversed(end.split("-"))))
        cards = preview.locator(".kpi strong")
        expect(cards.nth(0)).to_have_text(str(reports))
        expect(cards.nth(1)).to_have_text(str(rows))
        expect(cards.nth(4)).to_have_text(str(replacements))
        expect(save).to_be_visible()
        if replacements:
            expect(page.locator("#unifiedImportStatus")).to_contain_text(
                "неизвестный или неподходящий источник"
            )
            expect(save).to_have_text("Только предпросмотр")
            expect(save).to_be_disabled()
        else:
            expect(save).to_have_text("Сохранить в личную базу")
            expect(save).to_be_enabled()
        expect(page.locator("#f32ImportSource")).to_be_hidden()
        assert (
            confirmations.revision() == revision
            and database_fingerprint(database) == baseline
        )

    choose(week, "week", "legacy", "importWeek", "2024-01-08")
    sheet = page.locator("#sheetSelect")
    expect(sheet.locator("option")).to_have_count(2)
    sheet.select_option(label="Second")
    expect(sheet).to_have_value("xl/worksheets/sheet2.xml")
    inspect("2024-01-08", "2024-01-14", 6, 12, replacements=1)
    # The same layout becomes eligible when every period is new.
    set_calendar_field(page, "importWeek", "2024-05-06")
    inspect("2024-05-06", "2024-05-12", 6, 12, replacements=0)

    choose(month, "month", "daily-wide", "importMonth", "2024-02")
    page.locator("#unifiedWideSheetMode").select_option("selected")
    page.locator("#unifiedWideSheet0").check()
    inspect("2024-02-01", "2024-02-29", 1, 1, replacements=1)
    expect(
        page.locator("#importPreview").get_by_role(
            "button", name="Просмотреть все замечания"
        )
    ).to_be_visible()

    picker.click()
    hwnd, owner = dialogs.find(PICKER)
    dialogs.dismiss(hwnd, owner, PICKER, "cancel")
    wait_for_text(page, "#unifiedImportStatus", "Выбор файла отменён.")
    expect(save).to_have_text("Только предпросмотр")
    expect(save).to_be_disabled()
    expect(page.locator("#excelFileStatus")).to_have_text(month.name)
    assert (
        confirmations.revision() == revision
        and database_fingerprint(database) == baseline
    )

    args = {
        "source": str(month),
        "options": {
            "kind": "month",
            "start": "2024-02-01",
            "organizations": orgs,
            "sheets": ["Проверка источника"],
            "mappings": {},
        },
    }
    valid = invoke(page, "native_wide_import_preview", args)
    assert valid["revision"] == revision and valid["reportCount"] == 1
    quality_query = {
        "source": str(month),
        "selection": {"format": "daily-wide", "options": args["options"]},
        "reviewToken": valid["reviewToken"],
        "filter": {"report_type": "month"},
    }
    quality = invoke(
        page, "native_preview_quality_page", {"query": quality_query, "offset": 0}
    )
    assert quality["revision"] == revision and isinstance(quality["issues"], list), (
        quality
    )
    quality_csv = profile / "personal-month-preview-quality.csv"
    invoke(
        page,
        "native_preview_quality_csv",
        {"query": quality_query, "destination": str(quality_csv)},
    )
    assert quality_csv.is_file()
    assert_rejected(
        lambda: invoke(
            page,
            "native_wide_import_preview",
            {**args, "workspaceToken": previous_token},
        ),
        "Period preview accepted the token from before restart",
        "выбранная база изменилась",
    )
    assert_rejected(
        lambda: invoke(
            page,
            "native_wide_import_apply",
            {
                **args,
                "reviewToken": valid["reviewToken"],
                "confirmation": {
                    "replaceExact": True,
                    "acceptCrossType": True,
                    "acceptQuality": True,
                },
            },
        ),
        "Period Apply accepted a diagnostic review token",
        "только для чтения",
    )
    assert (
        confirmations.revision() == revision
        and database_fingerprint(database) == baseline
    )
    return {
        "archivesOpened": ["week", "month"],
        "dailyFallback": False,
        "previewFormats": ["legacy", "period-pairs"],
        "cancelPreservedPreview": True,
        "staleWorkspaceDenied": True,
        "applyDenied": True,
        "sqliteUnchanged": True,
        "multiPeriodWithoutConflictsReadyToSave": True,
    }
