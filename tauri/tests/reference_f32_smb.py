"""Installed F-32 acceptance with ordinary XLSX and a disposable UNC workspace."""

import csv
import hashlib
import json
import logging
import re
import sqlite3
from contextlib import closing
from datetime import date
from pathlib import Path
from typing import NamedTuple

from playwright.sync_api import expect
from parts_import_dialog import answer_parts_import
from reference_data_smoke import choose_calendar_date
from reference_print_periods import _check_button, _csv_rows, _number
from shared_period_controls import (
    choose_data,
    common_filters,
    common_period,
    select_standard_report,
)
from windows_smoke import (
    api,
    assert_rejected,
    invoke,
    navigate,
    quality_evidence_xlsx,
    report_delete_action,
    set_calendar_field,
    set_folder,
    source_evidence_xlsx,
    wait_for_app_state,
    wait_for_text,
)

logger = logging.getLogger(__name__)

FIRST_DAY = "2024-01-06"
SECOND_DAY = "2024-01-07"
THIRD_DAY = "2024-01-08"
SOURCE_A = "Приёмка — собственные работы"
SOURCE_B = "Приёмка — подрядчик"
LEGACY_WARNING_DAY = "2020-02-28"
MOVED_GROUP = "f32-move-work"
PARENT_GROUP = "f32-move-parent"
PARENT_NAME = "Родитель F-32"


def workbook(path, organization, amounts, *, control_amounts=None):
    rows = [
        ["Работа", "Количество", "Сумма"] * len(amounts),
        [
            cell
            for amount in (amounts if control_amounts is None else control_amounts)
            for cell in (organization, 1, amount)
        ],
        [cell for amount in amounts for cell in ("Монтаж, м", 1, amount)],
    ]
    path.write_bytes(quality_evidence_xlsx(rows))
    return path


def expect_amount(page, value):
    amount = page.locator("#s1 .metric-value").first
    expect(amount).to_be_visible()
    expect(amount).to_have_text(value, timeout=90_000)


def open_summary(page, *, day_on_select=None):
    page.locator("#sharedHeader .main-nav").get_by_role(
        "button", name="Сводка", exact=True
    ).click()
    # A new checkout clears the report. Opening Summary only expands its picker.
    if page.evaluate("window.reportPicker.active === null"):
        select_standard_report(page)
        if day_on_select:
            common_period(page, "День", day_on_select)
    expect(page.locator("#s1")).to_be_visible()


def open_old_reports_from_summary(page, text):
    notice = page.locator("#summaryWeeklyReports")
    expect(notice).to_be_visible()
    expect(notice).to_contain_text(text)
    notice.get_by_role("button", name="Открыть список отчётов", exact=True).click()
    expect(page.locator("#unifiedSavedReports")).to_be_visible()
    expect(page.locator("#reports")).to_contain_text("9\u00a0000,00", timeout=90_000)


def confirm(client, button, prompt, *, accept=True):
    button.click()
    hwnd, owner = client.confirmations.find_dialog(prompt)
    client.confirmations.answer(hwnd, owner, prompt, 1 if accept else 2)


def wait_for_workspace(page, context):
    page.wait_for_function(
        """expected => {
        const state = window.sharedWorkspace.state;
        return state?.mode === 'shared' && state.available && !state.pending
            && state.folder === expected.folder && state.generation === expected.generation
            && window.unifiedUI.revision === expected.revision
            && (!expected.token || state.workspace_token === expected.token);
    }""",
        arg=context,
        timeout=90_000,
    )


def read_workspace_context(page, native=None):
    if native is None:
        native = invoke(page, "shared_workspace_status")
    assert (
        native["mode"] == "shared" and native["available"] and not native["pending"]
    ), (native["mode"], native["available"], native["pending"], native["error"])
    token = native["workspace_token"]
    context = {
        "folder": native["folder"],
        "generation": native["generation"],
        "token": token,
        "revision": invoke(page, "native_read_revision", {"workspaceToken": token}),
    }
    wait_for_workspace(page, context)
    return context


def read_sources(page, token):
    return invoke(page, "native_parts_import_sources", {"workspaceToken": token})


def wait_for_renamed_sources(page, before, expected_sources):
    # Background sync can apply the published state before the rename reply.
    expected = {
        "folder": before["folder"],
        "generation": before["generation"] + 1,
        "revision": before["revision"] + 1,
    }
    wait_for_workspace(page, expected)
    current = read_workspace_context(page)
    assert {key: current[key] for key in expected} == expected, (expected, current)
    assert current["token"] != before["token"], (
        "Renaming a source did not rotate the checkout token"
    )
    assert_rejected(
        lambda: read_sources(page, before["token"]),
        "The replaced checkout token still reads sources",
        "выбранная база изменилась",
    )
    inputs = page.locator("#reportPartsNames input")
    expect(inputs).to_have_count(len(expected_sources))
    for index, source in enumerate(expected_sources):
        expect(inputs.nth(index)).to_be_visible()
        expect(inputs.nth(index)).to_be_enabled()
        expect(inputs.nth(index)).to_have_value(source["name"])
    actual = read_sources(page, current["token"])
    assert actual == expected_sources, (expected_sources, actual)


def _source_b_days(snapshot, digest):
    (source,) = [row[0] for row in snapshot[1] if row[1:3] == (2, SOURCE_B)]
    return [
        day for day, part, file_hash, *_ in snapshot[3]
        if part == source and file_hash == digest
    ]


def _note_source_b_failure(failure, client, generation, file_b):
    # Observe only. A checkout is not a receipt, and never turns the failure into success.
    try:
        detail = client.page.locator("#unifiedImportStatus").text_content(timeout=2000) or ""
        marker = re.search(
            r"\[XLSX-[A-Z-]{1,24}\]|Результат записи неизвестен|Запись подтверждена|"
            r"Не сохранено|Проверьте Excel заново|Данные обновлены|Изменено дней: \d+|"
            r"Проверка завершена|Повторная проверка файла|Сверяем результат|Сохранение отменено",
            detail,
        )
        failure.add_note("F32 B status: " + (marker[0] if marker else "other"))
        native = invoke(client.page, "shared_workspace_status")
        failure.add_note(
            f"F32 B generation {generation} -> {native['generation']}, "
            f"available={native['available']}, pending={native['pending']}"
        )
        days = _source_b_days(stored_report_parts(client), file_b)
        matched = len({FIRST_DAY, SECOND_DAY}.intersection(days))
        failure.add_note(f"F32 B local workbook days: {matched}/2")
    except Exception as error:
        failure.add_note("F32 B observation unavailable: " + type(error).__name__)


def import_book(
    client,
    path,
    native_select,
    *,
    kind,
    start,
    source=None,
    combined=None,
    replace=False,
    changed=None,
    cancel=False,
    record_publication=None,
    expected_warning=False,
    file_b=None,
):
    page = client.page
    navigate(page, "upload")
    page.locator("#unifiedUploadImport").click()
    page.locator("#uploadSourceFile").click()
    page.locator("#excelFile").click()
    native_select(client, path, "xlsx", path.stem)
    wait_for_text(page, "#excelFileStatus", path.name)
    page.locator("#importType").select_option(kind)
    page.locator('#importLayoutChoices [data-layout="legacy"]').click()
    set_calendar_field(page, "importWeek", start)
    if source:
        page.locator("#f32ImportSource").get_by_role("radio", name=source, exact=True).check()
    before = client.state()
    generation = invoke(page, "shared_workspace_status")["generation"]
    page.locator("#inspectFile").click()
    wait_for_text(page, "#unifiedImportStatus", "Проверка завершена", 90_000)
    assert client.state() == before, "Preview changed the checkout"
    preview = page.locator("#importPreview")
    if source:
        expect(preview).to_contain_text("Источник: " + source)
        if expected_warning:
            expect(preview).to_contain_text("Есть замечания к качеству Excel.")
        row = preview.get_by_role("row").filter(has=page.get_by_text(".".join(reversed(start.split("-"))), exact=True))
        assert _number(row.get_by_role("cell").last.inner_text()) == combined
        if replace:
            page.locator("#replaceExisting").check()
    save = page.locator("#saveImport")

    def answer(accept):
        if source is None:
            confirm(client, save, "Повторно проверить Excel и сохранить", accept=accept)
        else:
            save.click()
            answer_parts_import(page, accept=accept)

    if cancel:
        answer(False)
        wait_for_text(page, "#unifiedImportStatus", "Сохранение отменено")
        assert client.state() == before, "Cancelled Excel save changed the checkout"
    answer(True)
    text = (
        "Сохранено отчётов: 1"
        if source is None
        else f"Источник «{source}». Изменено дней: {changed}."
    )
    try:
        wait_for_text(page, "#unifiedImportStatus", text, 90_000)
        assert (
            "Не удалось обновить отображение"
            not in page.locator("#unifiedImportStatus").inner_text()
        )
    except Exception as failure:
        if source == SOURCE_B:
            _note_source_b_failure(failure, client, generation, file_b)
        if record_publication:
            try:
                record_publication(
                    client.state(), invoke(page, "shared_workspace_status")
                )
            except Exception as diagnostic_error:
                logger.debug(
                    "Could not collect weekly publication diagnostics", exc_info=True
                )
                failure.add_note(f"Weekly publication diagnostics: {diagnostic_error}")
        raise
    finished = client.state()
    native = invoke(page, "shared_workspace_status")
    if record_publication:
        record_publication(finished, native)
    expected = generation + (changed != 0)
    assert (
        native["generation"] == expected
        and native["available"]
        and not native["pending"]
    ), (
        generation,
        expected,
        finished,
        {key: native[key] for key in ("generation", "available", "pending", "error")},
    )
    # A successful local import can keep the token. Match the current checkout.
    read_workspace_context(page, native)
    if source == SOURCE_B:
        print(f"F32 B status verified, generation {generation} -> {native['generation']}", flush=True)


def verify_output(client, directory, organization, note):
    page = client.page
    common_period(page, "День", FIRST_DAY)
    choose_data(page, SOURCE_B)
    expect_amount(page, "60,00")
    target = directory / "summary-f32.csv"
    sentinel = directory / f"svodka-{FIRST_DAY}-{FIRST_DAY}.csv"
    sentinel.write_bytes(b"F32-keep")
    before_cancel = {path.name for path in directory.glob("*.csv")}
    csv_button = page.locator("#s1 .data-card button").filter(has_text="CSV")
    expect(csv_button).to_be_visible()
    expect(csv_button).to_be_enabled()
    csv_button.click()
    title = "Сохранить результаты анализа"
    hwnd, owner = client.dialogs.find(title)
    client.dialogs.dismiss(
        hwnd, owner, title, "cancel", client.output / "shared-smb-f32-csv-cancel.png"
    )
    expect(csv_button).to_be_enabled()
    assert sentinel.read_bytes() == b"F32-keep"
    assert {path.name for path in directory.glob("*.csv")} == before_cancel

    # The dialog cancellation and actual Rust file publication are independent.
    # Use the live scope and native bridge for the verified destination.
    request = page.evaluate("""() => ({
      scope:analysisSummary.dailyPair(referenceFilters.scope),
      metric:'amount',percent:0,min_count:0,min_amount:0,kind:'all',
      search:'',sort:'name',page:0
    })""")
    api(page, "nativeDailySummaryCsv", request, str(target))
    with target.open(encoding="utf-8-sig", newline="") as exported:
        rows = list(csv.reader(exported, delimiter=";"))
    assert ["Данные", SOURCE_B] in rows and [
        "Ревизия",
        str(request["scope"]["revision"]),
    ] in rows
    for label, key in [
        ("Сводка доступных данных", "current"),
        ("База сравнения", "base"),
    ]:
        dates = request["scope"][key]
        assert [label, dates["from"], dates["to"]] in rows
    assert _number(next(row[1] for row in rows if row and row[0] == "Итого")) == 60
    note(
        "f32-summary-csv-native-write-and-picker-cancel",
        scope=request["scope"],
        csv=rows,
    )

    page.evaluate(
        "organization => referenceFilters.setOrganizations([organization])",
        organization,
    )
    common_period(page, "День", SECOND_DAY, THIRD_DAY, base=FIRST_DAY, base_end=FIRST_DAY)
    navigate(page, "comparison")
    comparison = page.locator("#comparison")
    expect(comparison.locator(".detail-date-scope")).to_contain_text("База 06.01.2024")
    comparison.get_by_role("button", name="Динамика периодов", exact=True).click()
    comparison.get_by_role("group", name="Линии", exact=True).get_by_role(
        "button", name="Подразделения", exact=True
    ).click()
    comparison.get_by_role("group", name="Показатель динамики").get_by_role(
        "button", name="Сумма", exact=True
    ).click()
    dynamics = comparison.locator(".period-dynamics")
    dynamics.get_by_role("button", name="Таблица точек", exact=True).click()
    totals = dynamics.locator(".period-dynamics-totals table")
    points = dynamics.get_by_role("table").filter(
        has=page.get_by_role("columnheader", name="Значение базы", exact=True)
    )
    expect(points.locator("tbody tr")).to_have_count(2, timeout=90_000)
    exported = _csv_rows(
        dynamics.get_by_role("button", name="Скачать таблицу CSV: Динамика периодов")
    )
    assert ["Данные", SOURCE_B] in exported, exported
    caption = (
        SOURCE_B,
        f"Ревизия {request['scope']['revision']}",
        "06.01.2024",
        "07.01.2024",
        "08.01.2024",
    )
    for is_points, table in [(False, totals), (True, points)]:
        checked = _check_button(
            page,
            dynamics,
            table,
            client.output,
            client.process.pid,
            points=is_points,
            exported=exported,
            caption_parts=caption,
            artifact_stem="shared-smb-f32-print",
        )
        if is_points:
            assert _number(checked[0][5]) == 60 and _number(checked[0][10]) == 0, (
                checked
            )
            assert checked[1][10] == "—" and "Нет отчёта" in checked[1][11], checked
    note("f32-both-print-buttons-match-csv-and-cancel")


def check_saved_source_details(page):
    details = page.locator("#unifiedReportRows")
    records = page.locator("#reports .report-record")
    for day, expected_amount, first_text, second_text in [
        (FIRST_DAY, "190,00", "Сумма: 130,00", "Сумма: 60,00"),
        (SECOND_DAY, "0,00", "Сумма: 0,00", "Сумма: 0,00"),
        (THIRD_DAY, "—", "Сумма неизвестна", "Часть отсутствует"),
    ]:
        record = page.locator(
            f'#reports .report-record[data-start="{day}"][data-end="{day}"]'
        )
        expect(record).to_have_count(1)
        expect(record.locator("td.report-number").nth(1)).to_have_text(expected_amount)
        record.get_by_role("button", name="Открыть", exact=True).click()
        expect(details.get_by_role("heading", name="Источники отчёта")).to_be_visible()
        first = details.get_by_role("listitem").filter(has_text=SOURCE_A)
        second = details.get_by_role("listitem").filter(has_text=SOURCE_B)
        expect(first).to_contain_text(first_text)
        expect(second).to_contain_text(second_text)
        if day == THIRD_DAY:
            expect(second).to_have_text(SOURCE_B + " — Часть отсутствует")
        page.locator("#backBtn").click()
    records.filter(has_text="9\u00a0000,00").get_by_role(
        "button", name="Открыть", exact=True
    ).click()
    expect(details.locator("tbody tr")).not_to_have_count(0)
    expect(details.get_by_role("heading", name="Источники отчёта")).to_have_count(0)
    page.locator("#backBtn").click()


def seed_move_groups(page):
    revision = read_workspace_context(page)["revision"]
    works = api(
        page, "unifiedManagementPage", revision, "works", "Монтаж", None, 0, 50
    )["rows"]
    assert len(works) == 1, works
    saved = api(
        page,
        "unifiedGroupSave",
        revision,
        None,
        MOVED_GROUP,
        "Работы F-32",
        [works[0]["name"]],
    )
    api(
        page,
        "unifiedGroupTreeEdit",
        saved["revision"],
        {"kind": "create", "id": PARENT_GROUP, "name": PARENT_NAME, "parent": None},
    )
    page.evaluate("window.unifiedUI.refresh()")
    read_workspace_context(page)


def stored_report_parts(observer):
    path = observer.private_database_path()
    assert path.is_file(), path
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as database:
        return tuple(
            database.execute(query).fetchall()
            for query in (
                "SELECT * FROM reports ORDER BY id",
                "SELECT * FROM report_data_sources ORDER BY slot",
                "SELECT * FROM composed_report_days ORDER BY day",
                "SELECT * FROM daily_report_parts ORDER BY day,source_id",
                "SELECT * FROM daily_report_part_organizations ORDER BY day,source_id,organization",
                "SELECT * FROM daily_report_part_rows ORDER BY day,source_id,row_no",
                "SELECT * FROM daily_report_part_quality ORDER BY day,source_id",
            )
        )


def expect_first_day_totals(page):
    open_summary(page)
    common_period(page, "День", FIRST_DAY, base=FIRST_DAY)
    for name, amount in [
        (SOURCE_A, "130,00"),
        (SOURCE_B, "60,00"),
        ("Общий итог", "190,00"),
    ]:
        choose_data(page, name)
        scope = page.evaluate("analysisSummary.dailyPair(referenceFilters.scope)")
        exact_day = {"from": FIRST_DAY, "to": FIRST_DAY}
        assert scope["current"] == scope["base"] == exact_day, scope
        expect_amount(page, amount)


def check_installed_structure(page, note):
    open_summary(page)
    page.locator('#analyticsTabs [data-section="structurePanel"]').click()
    common_period(page, "День", FIRST_DAY, base=FIRST_DAY)
    page.locator('#structureScopeButtons [data-value="all"]').click()
    page.locator('#structureMetricButtons [data-value="amount"]').click()
    result = page.locator("#structureResults")
    for name, amount in [
        (SOURCE_A, "130,00"),
        (SOURCE_B, "60,00"),
        ("Общий итог", "190,00"),
    ]:
        choose_data(page, name)
        expect(result).to_be_visible()
        expect(result.locator(":scope > p.small").first).to_have_text(
            re.compile(rf"^(?:Итог|Частичный итог): {re.escape(amount)}$"),
            timeout=90_000,
        )
        expect(
            result.get_by_role("button", name="Скачать CSV", exact=True).first
        ).to_be_visible()
    note("f32-installed-structure-by-source", date=FIRST_DAY, totals=[190, 130, 60])


def check_installed_deviations(page, note):
    open_summary(page)
    page.locator('#analyticsTabs [data-section="usualPanel"]').click()
    common_period(page, "День", FIRST_DAY)
    result = page.locator("#usualResults")
    amounts = result.locator(".metric-table").filter(
        has=page.get_by_role("heading", name="Сумма", exact=True)
    )
    total = (
        amounts.get_by_role("row")
        .filter(has_text="Итого по выбранным работам")
        .locator("td")
        .nth(2)
    )
    coverage = page.locator("#usualCoverage")
    for name, amount in [
        ("Общий итог", "190,00"),
        (SOURCE_A, "130,00"),
        (SOURCE_B, "60,00"),
    ]:
        choose_data(page, name)
        expect(amounts).to_be_visible()
        expect(total).to_have_text(amount, timeout=90_000)
        expect(coverage).to_contain_text("Исторических окон с отчётами:")
    expect(
        result.get_by_role("button", name="Скачать CSV", exact=True).first
    ).to_be_visible()
    expect(
        result.get_by_role("button", name="Печать текущей страницы", exact=True)
    ).not_to_be_visible()
    common_period(page, "День", SECOND_DAY)
    expect(total).to_have_text("0,00", timeout=90_000)
    common_period(page, "День", THIRD_DAY)
    expect(total).to_have_text("—", timeout=90_000)
    expect(coverage).to_contain_text("Анализируемый интервал неполон")
    choose_data(page, "Общий итог")
    note(
        "f32-installed-deviations-by-source",
        date=FIRST_DAY,
        totals=[190, 130, 60],
        source_b_zero=SECOND_DAY,
        source_b_missing=THIRD_DAY,
    )


def check_installed_frequency(page, note):
    open_summary(page)
    page.locator('#analyticsTabs [data-section="regularityPanel"]').click()
    common_period(page, "День", FIRST_DAY, THIRD_DAY, base=FIRST_DAY)
    result = page.locator("#regularityResults")
    group = page.get_by_role("button", name="Работы F-32 (группа)", exact=True)
    row = result.locator("tbody tr").filter(has=group)
    coverage = page.locator("#regularityCoverage")
    for name, observed in [("Общий итог", 3), (SOURCE_A, 3), (SOURCE_B, 2)]:
        choose_data(page, name)
        expect(row.locator("td").nth(1)).to_have_text(str(observed), timeout=90_000)
        expect(row.locator("td").nth(2)).to_have_text("100,0%")
        expect(coverage).to_contain_text(f"Периодов с отчётами: {observed} из 3.")
    expect(coverage).to_contain_text("Анализируемый интервал неполон")
    expect(
        result.get_by_role("button", name="Скачать CSV", exact=True).first
    ).to_be_visible()
    expect(
        result.get_by_role("button", name="Печать текущей страницы", exact=True)
    ).not_to_be_visible()

    common_period(page, "День", SECOND_DAY, base=FIRST_DAY)
    expect(row.locator("td").nth(1)).to_have_text("1", timeout=90_000)
    expect(row.locator("td").nth(2)).to_have_text(
        "100,0%"
    )  # Amount 0 with confirmed work.
    common_period(page, "День", THIRD_DAY, base=FIRST_DAY)
    expect(row.locator("td").nth(1)).to_have_text("—", timeout=90_000)
    expect(row.locator("td").nth(2)).to_have_text("—")
    expect(coverage).to_contain_text("Периодов с отчётами: 0 из 1.")
    choose_data(page, "Общий итог")
    note(
        "f32-installed-frequency-by-source",
        dates=[FIRST_DAY, SECOND_DAY, THIRD_DAY],
        report_days=[3, 3, 2],
        source_b_zero_amount=SECOND_DAY,
        source_b_missing=THIRD_DAY,
    )


def _read_root_groups(page, before):
    roots = api(
        page, "unifiedManagementPage", before["revision"], "group_tree", "", None, 0, 50
    )["rows"]
    assert {row["id"] for row in roots} == {MOVED_GROUP, PARENT_GROUP}, roots
    moved = next(row for row in roots if row["id"] == MOVED_GROUP)
    parent = next(row for row in roots if row["id"] == PARENT_GROUP)
    assert (
        moved["members"] == 1 and moved["group"] is None and parent["children"] == 0
    ), roots
    return moved, parent


def _move_group_to_parent(page):
    group = page.locator(f'#groupList details[data-group-id="{MOVED_GROUP}"]')
    group.locator(":scope > summary").click()
    group.locator(":scope > .group-heading-actions").get_by_role(
        "button", name="Переместить", exact=True
    ).click()
    picker = page.get_by_role("dialog", name="Переместить группу")
    expect(picker).to_be_visible()
    picker.get_by_role("button", name=PARENT_NAME, exact=True).click()
    expect(picker).to_be_hidden()


def _check_moved_group(observer, observer_after, parent, moved):
    observer_roots = api(
        observer.page,
        "unifiedManagementPage",
        observer_after["revision"],
        "group_tree",
        "",
        None,
        0,
        50,
    )["rows"]
    assert len(observer_roots) == 1 and observer_roots[0]["id"] == parent["id"], (
        observer_roots
    )
    observer_parent = observer_roots[0]
    children = api(
        observer.page,
        "unifiedManagementPage",
        observer_after["revision"],
        "group_tree",
        "",
        observer_parent["handle"],
        0,
        50,
    )["rows"]
    assert len(children) == 1, children
    child = children[0]
    assert (child["id"], child["name"], child["members"], child["group"]) == (
        moved["id"],
        moved["name"],
        moved["members"],
        observer_parent["handle"],
    ), child
    return child


def _open_parent_group(page):
    parent_ui = page.locator(f'#groupList details[data-group-id="{PARENT_GROUP}"]')
    expect(parent_ui.locator(":scope > summary")).to_contain_text("Подгрупп: 1")
    if not parent_ui.evaluate("node => node.open"):
        parent_ui.locator(":scope > summary").click()
    expect(
        parent_ui.locator(
            f'.group-children details[data-group-id="{MOVED_GROUP}"] > summary'
        )
    ).to_be_visible()
    return parent_ui


def _check_saved_members(observer, observer_members):
    roots = api(
        observer.page,
        "unifiedManagementPage",
        observer_members["revision"],
        "group_tree",
        "",
        None,
        0,
        50,
    )["rows"]
    assert len(roots) == 1 and roots[0]["id"] == PARENT_GROUP, roots
    children = api(
        observer.page,
        "unifiedManagementPage",
        observer_members["revision"],
        "group_tree",
        "",
        roots[0]["handle"],
        0,
        50,
    )["rows"]
    assert len(children) == 1 and (
        children[0]["id"],
        children[0]["group"],
        children[0]["members"],
    ) == (MOVED_GROUP, roots[0]["handle"], 0), children


def check_installed_group_move(writer, observer, folder, generations, note):
    page = writer.page
    expect_first_day_totals(page)
    navigate(page, "groups")
    before = read_workspace_context(page)
    generation = before["generation"]

    def observe(client, number):
        client.page.wait_for_function(
            """expected => {
            const workspace = window.sharedWorkspace;
            const state = workspace.state;
            const ui = window.unifiedUI;
            return state?.mode === 'shared' && state.available && !state.pending && !workspace.busy
                && state.folder === expected.folder && state.generation === expected.generation
                && Number.isSafeInteger(ui.revision) && ui.snapshot?.revision === ui.revision
                && ui.snapshot.groups === 2;
        }""",
            arg={"folder": before["folder"], "generation": number},
            polling=100,
            timeout=90_000,
        )
        current = read_workspace_context(client.page)
        assert (
            current["folder"] == before["folder"] and current["generation"] == number
        ), current
        return current

    def edit_members(parent_ui, writer_after, published_after):
        child_ui = parent_ui.locator(
            f'.group-children details[data-group-id="{MOVED_GROUP}"]'
        )
        if not child_ui.evaluate("node => node.open"):
            child_ui.locator(":scope > summary").click()
        edit = child_ui.locator(":scope > .group-heading-actions").get_by_role(
            "button", name="Изменить состав", exact=True
        )
        editor = page.get_by_role("dialog", name="Изменить состав")
        for cancel in (True, False):
            edit.click()
            selected = editor.locator("label.work-row input:checked")
            expect(selected).to_have_count(1)
            selected.uncheck()
            if cancel:
                editor.locator("#groupName").press("Escape")
                expect(editor).to_be_hidden()
                expect(edit).to_be_focused()
                assert (
                    observe(writer, generation + 1)["revision"]
                    == writer_after["revision"]
                )
                assert generations(folder) == published_after
            else:
                editor.locator("#saveGroup").click()
                expect(editor).to_be_hidden(timeout=90_000)

    observer_before = observe(observer, generation)
    reports_before = stored_report_parts(observer)
    published_before = generations(folder)
    moved, parent = _read_root_groups(page, before)
    _move_group_to_parent(page)

    # One publication can advance the SQLite revision more than once.
    writer_after = observe(writer, generation + 1)
    assert writer_after["revision"] > before["revision"], (before, writer_after)
    observer_after = observe(observer, generation + 1)
    assert observer_after["revision"] > observer_before["revision"], (
        observer_before,
        observer_after,
    )
    # Handles belong to the checkout's derived index. Match the stable parent ID.
    child = _check_moved_group(observer, observer_after, parent, moved)
    parent_ui = _open_parent_group(page)
    assert stored_report_parts(observer) == reports_before, (
        "The move changed report or source data"
    )
    expect_first_day_totals(observer.page)
    published_after = generations(folder)
    added = f"analiz-generation-{generation + 1:020d}.snapshot"
    assert set(published_after) - set(published_before) == {added}, (
        published_before,
        published_after,
    )
    assert all(
        published_after.get(name) == facts for name, facts in published_before.items()
    )
    note(
        "f32-group-move-published-once-and-observed",
        generation=generation + 1,
        snapshot=published_after[added],
        child=child["id"],
        parent=parent["id"],
        writerRevisions=[before["revision"], writer_after["revision"]],
        observerRevisions=[observer_before["revision"], observer_after["revision"]],
        date=FIRST_DAY,
        totals=[190, 130, 60],
    )

    edit_members(parent_ui, writer_after, published_after)

    writer_members = observe(writer, generation + 2)
    observer_members = observe(observer, generation + 2)
    assert writer_members["revision"] > writer_after["revision"]
    _check_saved_members(observer, observer_members)
    assert stored_report_parts(observer) == reports_before
    expect_first_day_totals(observer.page)
    final = generations(folder)
    assert set(final) - set(published_after) == {
        f"analiz-generation-{generation + 2:020d}.snapshot"
    }
    assert all(final.get(name) == facts for name, facts in published_after.items())
    note(
        "f32-group-members-cancel-and-save",
        generation=generation + 2,
        child=MOVED_GROUP,
        parent=PARENT_GROUP,
        members=0,
        totals=[190, 130, 60],
    )


REPLACEMENT_WORKS = ["Монтаж, м", "Осмотр А/Б", r"Осмотр А\Б"]


def _replacement_group_file(writer):
    group_file = writer.root / "f32-replacement-groups.json"
    group_file.write_text(
        json.dumps(
            {
                "format": "work-groups",
                "version": 2,
                "parents": [],
                "groups": [
                    {
                        "id": "f32-replacement",
                        "name": "Новая группа F-32",
                        "works": REPLACEMENT_WORKS,
                    },
                ],
            },
            ensure_ascii=False,
        ),
        encoding="utf-8",
    )
    return group_file


def _check_replacement_groups(
    observer, previous, original_reports, recovery_root, before_reserves
):
    reserves = set(recovery_root.glob("*/groups.json")) - before_reserves
    assert len(reserves) == 1
    reserve_bytes = next(iter(reserves)).read_bytes()
    assert {row["id"] for row in json.loads(reserve_bytes)["groups"]} == {PARENT_GROUP}
    group_rows = api(
        observer.page,
        "unifiedManagementPage",
        previous["revision"],
        "groups",
        "",
        None,
        0,
        50,
    )["rows"]
    assert {row["id"] for row in group_rows} == {"f32-replacement"}
    assert len(group_rows) == 1 and group_rows[0]["members"] == len(REPLACEMENT_WORKS)
    members = api(
        observer.page,
        "unifiedManagementPage",
        previous["revision"],
        "members",
        "",
        group_rows[0]["handle"],
        0,
        50,
    )["rows"]
    # The UI sorts by Russian collation. Check the exact multiset of titles.
    assert sorted(row["name"] for row in members) == sorted(REPLACEMENT_WORKS)
    assert stored_report_parts(observer) == original_reports
    return reserve_bytes


def _check_remaining_report_parts(observer, original_reports):
    remaining = stored_report_parts(observer)
    target_ids = {row[1] for row in original_reports[2] if row[0] == SECOND_DAY}
    assert len(target_ids) == 1
    assert remaining[0] == [
        row for row in original_reports[0] if row[0] not in target_ids
    ]
    assert remaining[1] == original_reports[1]
    for index in range(2, len(remaining)):
        assert remaining[index] == [
            row for row in original_reports[index] if row[0] != SECOND_DAY
        ]
    expect_first_day_totals(observer.page)


def check_installed_reviewed_changes(
    writer, observer, folder, native_select, generations, note
):
    page = writer.page
    previous = read_workspace_context(page)
    snapshots = generations(folder)

    def observe(client, generation):
        client.page.wait_for_function(
            """expected => {
            const state = sharedWorkspace.state;
            return state?.mode === 'shared' && state.available && !state.pending
                && state.folder === expected.folder && state.generation === expected.generation
                && Number.isSafeInteger(unifiedUI.revision);
        }""",
            arg={"folder": previous["folder"], "generation": generation},
            timeout=90_000,
        )
        return read_workspace_context(client.page)

    def published():
        nonlocal previous, snapshots
        generation = previous["generation"] + 1
        current = observe(writer, generation)
        seen = observe(observer, generation)
        assert (
            current["revision"] > previous["revision"]
            and current["revision"] == seen["revision"]
        ), (current, seen)
        files = generations(folder)
        added = f"analiz-generation-{generation:020d}.snapshot"
        assert set(files) - set(snapshots) == {added}
        assert all(files.get(key) == value for key, value in snapshots.items())
        previous, snapshots = current, files
        return generation

    observe(observer, previous["generation"])
    original_reports = stored_report_parts(observer)

    def remove_group():
        navigate(page, "groups")
        parent = page.locator(f'#groupList details[data-group-id="{PARENT_GROUP}"]')
        if not parent.evaluate("node => node.open"):
            parent.locator(":scope > summary").click()
        leaf = parent.locator(f'.group-children details[data-group-id="{MOVED_GROUP}"]')
        if not leaf.evaluate("node => node.open"):
            leaf.locator(":scope > summary").click()
        remove = leaf.locator(":scope > .group-heading-actions").get_by_role(
            "button", name="Удалить", exact=True
        )
        prompt = "Удалить группу «Работы F-32»? Исходные работы останутся."
        confirm(writer, remove, prompt, accept=False)
        assert (
            read_workspace_context(page) == previous
            and generations(folder) == snapshots
        )
        confirm(writer, remove, prompt)
        group_generation = published()
        expect(leaf).to_have_count(0)
        assert stored_report_parts(observer) == original_reports
        return group_generation

    def replace_groups():
        group_file = _replacement_group_file(writer)
        exchange = page.locator("#groupExchange")
        recovery_root = writer.data / "group-import-backups"
        before_reserves = set(recovery_root.glob("*/groups.json"))
        for accepted in (False, True):
            if not exchange.evaluate("node => node.open"):
                exchange.locator(":scope > summary").click()
            page.locator("#importGroups").locator("xpath=ancestor::label[1]").click()
            native_select(
                writer, group_file, "groups-import", f"f32-groups-import-{accepted}"
            )
            dialog = page.get_by_role("dialog", name="Заменить текущие группы?")
            expect(dialog).to_be_visible()
            expect(dialog).to_contain_text("обновите приложение на всех компьютерах")
            expect(
                dialog.get_by_role(
                    "checkbox", name="Сохранить резервную копию текущих групп"
                )
            ).to_be_checked()
            dialog.get_by_role(
                "button", name="Заменить группы" if accepted else "Отмена", exact=True
            ).click()
            expect(dialog).to_be_hidden()
            if not accepted:
                assert (
                    read_workspace_context(page) == previous
                    and generations(folder) == snapshots
                )
                assert set(recovery_root.glob("*/groups.json")) == before_reserves
        exchange_generation = published()
        reserve_bytes = _check_replacement_groups(
            observer, previous, original_reports, recovery_root, before_reserves
        )
        return exchange_generation, reserve_bytes

    def remove_report():
        navigate(page, "upload")
        page.locator("#unifiedUploadList").click()
        expect(page.locator("#unifiedSavedReports")).to_be_visible()
        row = page.locator(
            f'#reports .report-record[data-start="{SECOND_DAY}"][data-end="{SECOND_DAY}"]'
        )
        expect(row).to_be_visible()
        display_day = ".".join(reversed(SECOND_DAY.split("-")))
        prompt = f"Удалить отчёт {display_day} — {display_day}"
        action = report_delete_action(page, row)
        confirm(writer, action, prompt, accept=False)
        assert (
            read_workspace_context(page) == previous
            and generations(folder) == snapshots
        )
        confirm(writer, action, prompt)
        report_generation = published()
        expect(row).to_have_count(0)
        _check_remaining_report_parts(observer, original_reports)
        return report_generation

    group_generation = remove_group()
    exchange_generation, reserve_bytes = replace_groups()
    report_generation = remove_report()
    note(
        "f32-reviewed-group-and-report-changes",
        generations=[group_generation, exchange_generation, report_generation],
        removedDay=SECOND_DAY,
        retainedDays=[FIRST_DAY, THIRD_DAY],
        totals=[190, 130, 60],
        groupReserveSha256=hashlib.sha256(reserve_bytes).hexdigest(),
    )
    return snapshots


def seed_calendar_warning(client, organizations):
    page = client.page
    workbook_path = client.root / "f32-calendar-legacy-warning.xlsx"
    workbook_path.write_bytes(source_evidence_xlsx())
    options = {
        "year": 2020,
        "sheets": [],
        "mappings": {},
        "organizations": organizations,
    }
    preview = api(page, "nativeWideImportPreview", str(workbook_path), options)
    assert preview["reportCount"] == 1 and preview["rowCount"] == 0, preview
    flags = {"replaceExact": False, "acceptCrossType": False, "acceptQuality": True}
    receipt = api(
        page,
        "nativeWideImportApply",
        str(workbook_path),
        options,
        preview["reviewToken"],
        flags,
    )
    assert receipt["reports"] == 1 and receipt["rows"] == 0, receipt
    page.evaluate("unifiedUI.refresh()")
    headers = api(page, "unifiedCalendar", receipt["revision"], 2020)["days"]
    assert (
        len(headers) == 1
        and headers[0]["date"] == LEGACY_WARNING_DAY
        and headers[0]["day_warned"]
    ), headers


def _calendar_day(page, stamp):
    label = date.fromisoformat(stamp).strftime("%d.%m.%Y")
    button = page.locator(f'#calendarDetails .calendar-day[aria-label^="{label}:"]')
    expect(button).to_have_count(1)
    return button


def check_installed_calendar_quality(page, first, second, note):
    def open_calendar(scope, year, organizations):
        open_summary(page)
        page.evaluate("orgs => referenceFilters.setOrganizations(orgs)", organizations)
        choose_data(page, scope)
        navigate(page, "upload")
        page.locator("#unifiedUploadCalendar").click()
        choose_calendar_date(
            page, page.locator("#referenceReportYear"), f"{year}-01-01"
        )
        grid = page.locator("#reportCalendar")
        expect(grid).to_have_attribute("aria-busy", "false", timeout=90_000)
        expect(grid.locator("[data-month]").first).to_have_attribute(
            "data-month", f"{year}-01"
        )
        expect(grid.locator("[data-month]")).to_have_count(12)
        return grid

    status = page.locator(".calendar-year-status")
    combined = open_calendar("Общий итог", 2020, [second])
    expect(status).to_contain_text("Качество — по всем подразделениям базы")
    february = combined.locator('[data-month="2020-02"]')
    expect(february).to_contain_text("Есть замечания по базе")
    expect(february).to_contain_text("Дней с отчётами: 0")
    february.click()
    legacy = _calendar_day(page, LEGACY_WARNING_DAY)
    expect(legacy).to_have_attribute("aria-label", re.compile("Есть замечания по базе"))
    expect(legacy).not_to_contain_text("Сум.:")
    legacy_text = legacy.get_attribute("aria-label")

    for source in (SOURCE_A, SOURCE_B):
        selected = open_calendar(source, 2020, [first, second])
        expect(status).to_contain_text("Качество по источнику недоступно")
        expect(selected.locator(".calendar-missing")).to_have_count(12)
        expect(selected).not_to_contain_text("Есть замечания по базе")

    combined = open_calendar("Общий итог", 2024, [first, second])
    expect(combined.locator('[data-month="2024-01"]')).to_contain_text(
        "Есть замечания по базе"
    )
    for source, day_text in ((SOURCE_A, "Сум.: —"), (SOURCE_B, "Нет отчёта")):
        selected = open_calendar(source, 2024, [first, second])
        selected.locator('[data-month="2024-01"]').click()
        first_day = _calendar_day(page, FIRST_DAY)
        if source == SOURCE_B:
            expect(first_day).to_have_attribute(
                "aria-label", re.compile("Есть замечания по источнику")
            )
        else:
            expect(first_day).not_to_have_attribute(
                "aria-label", re.compile("Есть замечания")
            )
        zero = _calendar_day(page, SECOND_DAY)
        expect(zero).to_contain_text("Сум.: 0,00")
        day = _calendar_day(page, THIRD_DAY)
        expect(day).to_contain_text(day_text)
    note(
        "f32-calendar-quality-keeps-combined-warning-and-source-coverage-separate",
        legacyWarning=legacy_text,
        sourceA="no B warning, confirmed zero and unknown amount",
        sourceB="own warning after A replacement and restart, confirmed zero and missing report",
    )


class _RetainedShare(NamedTuple):
    generations: dict
    head: int
    control: Path
    control_hash: str
    marker: Path
    marker_hash: str


def _publish_weekly_report(
    client, folder, first, native_select, generations, note, observe_legacy
):
    page, directory = client.page, client.root
    before_weekly = invoke(page, "shared_workspace_status")
    before_files = generations(folder)
    assert (
        before_weekly["generation"] == 0
        and not before_weekly["pending"]
        and before_files == {}
    ), (before_weekly["generation"], before_weekly["pending"], before_files)
    snapshot = folder / "analiz-generation-00000000000000000001.snapshot"

    def record_weekly_publication(rendered, native):
        files = generations(folder)
        pending = [
            str(path.relative_to(client.data))
            for path in (client.data / "shared-runtime" / "shared-cache").rglob(
                "pending"
            )
        ]
        header, payload_sha256 = b"", None
        if snapshot.name in files:
            with snapshot.open("rb") as published:
                header = published.read(40)
                payload_sha256 = hashlib.file_digest(published, "sha256").hexdigest()
        note(
            "f32-weekly-publication-on-save",
            rendered=rendered,
            native={
                key: native[key]
                for key in ("folder", "generation", "available", "pending", "error")
            },
            snapshot=str(snapshot),
            files=files,
            pendingJournals=pending,
            importStatus=page.locator("#unifiedImportStatus").inner_text(),
            magic=header[:8].hex(),
            advertisedSha256=header[8:].hex(),
            payloadSha256=payload_sha256,
        )
        assert set(files) == {snapshot.name}, files
        assert native["folder"] == before_weekly["folder"], native["folder"]
        assert not pending, pending
        assert header[:8] == b"ANALIZ02" and payload_sha256 == header[8:].hex(), (
            header.hex(),
            payload_sha256,
        )

    legacy = workbook(directory / "f32-legacy-week.xlsx", first, [9000])
    import_book(
        client,
        legacy,
        native_select,
        kind="week",
        start="2024-01-01",
        record_publication=record_weekly_publication,
    )
    published = generations(folder)
    observe_legacy(client)
    assert generations(folder) == published, (
        "The fresh observer changed the weekly snapshot"
    )
    page.locator('.upload-outcome[data-kind="saved"]').get_by_role(
        "button", name="Открыть список отчётов", exact=True
    ).click()
    expect(page.locator("#reports")).to_contain_text("9\u00a0000,00", timeout=90_000)
    open_summary(page)
    expect_amount(page, "—")
    open_old_reports_from_summary(page, "Дневных отчётов пока нет")


def _save_local_rule(page, listing, workspace, auto_book):
    assert invoke(page, "native_read_revision", workspace) == listing["revision"]
    file = next(item for item in listing["files"] if item["name"] == auto_book.name)
    assert file["nativeSignature"]
    # Prepare a local SQLite revision for activation and return. The folder editor
    # has its own installed tests and its watcher can invalidate an open selection.
    rule = {"type": "day", "format": "legacy", "start": "2024-02-01", "sheet": ""}
    saved_revision = api(
        page,
        "nativeSetRuleChecked",
        file["name"],
        rule,
        listing["revision"],
        listing["folder"],
        file["nativeSignature"],
    )
    rule_listing = invoke(page, "list_excel", workspace)
    saved_rule = rule_listing["rules"][auto_book.name]
    assert {key: saved_rule[key] for key in rule} == rule, saved_rule
    assert rule_listing["folder"] == listing["folder"]
    assert rule_listing["revision"] == saved_revision > listing["revision"], (
        rule_listing
    )
    return saved_rule, saved_revision


def _prepare_local_rule(client, first, folder, generations, note):
    page, directory = client.page, client.root
    auto_dir = directory / "f32-auto"
    auto_dir.mkdir()
    auto_book = workbook(auto_dir / "new-with-rule.xlsx", first, [16])
    navigate(page, "upload")
    page.locator("#unifiedUploadImport").click()
    listing = set_folder(page, auto_dir, [auto_book.name])
    assert auto_book.name not in listing["rules"]
    before_rule = invoke(page, "shared_workspace_status")
    before_rule_files = generations(folder)
    workspace = {"workspaceToken": before_rule["workspace_token"]}
    saved_rule, saved_revision = _save_local_rule(page, listing, workspace, auto_book)
    assert generations(folder) == before_rule_files, (
        "Saving the local rule changed the published snapshots"
    )

    # Use the same SQLite refresh as the folder editor after a successful save.
    assert page.evaluate("window.nativeWorkspaceRefresh()") is True
    navigate(page, "databases")
    context = read_workspace_context(page)
    assert context["revision"] == saved_revision, context
    assert (context["folder"], context["generation"], context["token"]) == (
        before_rule["folder"],
        before_rule["generation"],
        before_rule["workspace_token"],
    ), context
    assert generations(folder) == before_rule_files, (
        "Refreshing changed the published snapshots"
    )
    note(
        "f32-local-rule-refresh-without-publication",
        revision=context["revision"],
        previousRevision=listing["revision"],
        generation=context["generation"],
    )
    return auto_book, saved_rule, context


def _review_activation(page, context):
    reviewed = invoke(
        page,
        "shared_workspace_parts_activation_preview",
        {"workspaceToken": context["token"]},
    )
    assert (
        reviewed["folder"] == context["folder"]
        and reviewed["generation"] == context["generation"]
    )
    assert reviewed["revision"] == context["revision"] and re.fullmatch(
        r"[0-9a-f]{64}", reviewed["digest"]
    )
    return reviewed


def _activate_sources(client, context, folder, generations):
    page = client.page
    before = client.state()
    retained = generations(folder)
    activate = page.locator("#sharedWorkspaceActivateParts")
    prompt = "Включить источники отчётов для общей базы?"
    confirm(client, activate, prompt, accept=False)
    expect(activate).to_be_enabled()
    assert client.state() == before and generations(folder) == retained
    assert read_workspace_context(page) == context
    confirm(client, activate, prompt)
    wait_for_text(
        page, "#sharedWorkspaceMessage", "Источники отчётов включены.", 90_000
    )
    active = invoke(page, "shared_workspace_status")
    assert active["report_parts"], active
    active_context = read_workspace_context(page, active)
    assert (active_context["folder"], active_context["generation"]) == (
        context["folder"],
        context["generation"] + 1,
    )
    assert active_context["token"] != context["token"], (
        "Activation did not rotate the checkout token"
    )
    return before, retained, active_context


def _verify_activation_backup(client, require_private_database, reviewed):
    page = client.page
    backup_label = page.locator("#sharedPartsActivationBackup")
    expect(backup_label).to_be_visible()
    reported_backup = backup_label.inner_text().split(": ", 1)[1]
    backup = Path(require_private_database(reported_backup, client.data))
    backup = Path(require_private_database(backup.resolve(), client.data.resolve()))
    assert backup.is_file(), backup
    with closing(sqlite3.connect(backup.as_uri() + "?mode=ro", uri=True)) as database:
        assert database.execute("PRAGMA integrity_check").fetchone() == ("ok",)
        reserve_version = database.execute("PRAGMA user_version").fetchone()[0]
        reserve_revision = database.execute(
            "SELECT revision FROM storage_revision WHERE singleton=1"
        ).fetchone()[0]
        assert reserve_version == 4 and reserve_revision == reviewed["revision"]
        assert database.execute(
            "SELECT report_type,period_start FROM reports ORDER BY period_start"
        ).fetchall() == [("day", LEGACY_WARNING_DAY), ("week", "2024-01-01")]
    return backup, reserve_version, reserve_revision


def _check_activation(
    client, folder, context, generations, require_private_database, note
):
    reviewed = _review_activation(client.page, context)
    before, retained, active_context = _activate_sources(
        client, context, folder, generations
    )
    backup, reserve_version, reserve_revision = _verify_activation_backup(
        client, require_private_database, reviewed
    )
    assert client.state()["generation"] == before["generation"] + 1
    assert all(generations(folder).get(key) == value for key, value in retained.items())
    note(
        "f32-activation-by-button-with-verified-legacy-backup",
        state=client.state(),
        reviewedGeneration=reviewed["generation"],
        reviewedRevision=reviewed["revision"],
        activatedRevision=active_context["revision"],
        reviewedSnapshotSha256=reviewed["digest"],
        backup=backup.name,
        backupUserVersion=reserve_version,
        backupRevision=reserve_revision,
        backupSha256=hashlib.sha256(backup.read_bytes()).hexdigest(),
    )
    return reviewed, backup


def _unchanged_daily_parts(snapshot, sources, first, second, amount_a, file_b):
    _, stored_sources, _, parts, organizations, rows, quality = snapshot
    a, b = (source["id"] for source in sources)
    names = [(row[0], row[2]) for row in stored_sources]
    assert names == [(a, SOURCE_A), (b, SOURCE_B)], names
    assert _source_b_days(snapshot, file_b) == [FIRST_DAY, SECOND_DAY]
    daily = [row for row in rows if row[0] in (FIRST_DAY, SECOND_DAY, THIRD_DAY)]
    assert daily == sorted(
        [
            (FIRST_DAY, a, 0, first, "Монтаж, м", 1, amount_a),
            (FIRST_DAY, b, 0, second, "Монтаж, м", 1, 60),
            (SECOND_DAY, a, 0, first, "Монтаж, м", 1, 0),
            (SECOND_DAY, b, 0, second, "Монтаж, м", 1, 0),
            (THIRD_DAY, a, 0, first, "Монтаж, м", 1, None),
        ]
    ), daily
    # Only A on the first day can change, including its file hash and issues.
    return tuple(
        [row for row in table if row[:2] != (FIRST_DAY, a)]
        for table in (parts, organizations, rows, quality)
    )


def _import_daily_parts(client, first, second, native_select):
    page, directory = client.page, client.root
    navigate(page, "storage")
    names = page.locator("#reportPartsNames")
    expect(names.locator("input")).to_have_count(2)
    gaps = names.locator(":scope > div").evaluate_all("""rows => rows.map(row =>
        row.querySelector('button').getBoundingClientRect().top -
        row.querySelector('input').getBoundingClientRect().bottom)""")
    assert len(gaps) == 2 and min(gaps) >= 6, gaps
    source_rows = read_sources(page, read_workspace_context(page)["token"])
    path_a = workbook(directory / "f32-a.xlsx", first, [100, 0, None])
    path_b = workbook(
        directory / "f32-b.xlsx", second, [60, 0], control_amounts=[65, 0]
    )
    file_b = hashlib.sha256(path_b.read_bytes()).digest()
    name_a, _ = (source["name"] for source in source_rows)
    import_book(
        client,
        path_a,
        native_select,
        kind="day",
        start=FIRST_DAY,
        source=name_a,
        combined=100,
        changed=3,
        cancel=True,
    )
    open_summary(page)
    common_period(page, "День", FIRST_DAY)
    expect_amount(page, "100,00")

    renamed = list(source_rows)
    for index, new_name in enumerate([SOURCE_A, SOURCE_B]):
        navigate(page, "storage")
        before_rename = read_workspace_context(page)
        renamed[index] = {**renamed[index], "name": new_name}
        names.locator("input").nth(index).fill(new_name)
        names.locator("button").nth(index).click()
        wait_for_renamed_sources(page, before_rename, renamed)

    # The last rename replaced the checkout. Re-select the report before B.
    assert page.evaluate("window.reportPicker.active === null")
    open_summary(page, day_on_select=FIRST_DAY)
    expect_amount(page, "100,00")

    import_book(
        client,
        path_b,
        native_select,
        kind="day",
        start=FIRST_DAY,
        source=SOURCE_B,
        combined=160,
        changed=2,
        expected_warning=True,
        file_b=file_b,
    )
    open_summary(page, day_on_select=FIRST_DAY)
    expect_amount(page, "160,00")
    previous = stored_report_parts(client)
    preserved = _unchanged_daily_parts(previous, renamed, first, second, 100, file_b)
    print("F32 B: both dates match the original workbook SHA-256, A+B=160", flush=True)
    revision = read_workspace_context(page)["revision"]
    workbook(path_a, first, [130, 0, None])
    for changed in [1, 0]:
        import_book(
            client,
            path_a,
            native_select,
            kind="day",
            start=FIRST_DAY,
            source=SOURCE_A,
            combined=190,
            replace=bool(changed),
            changed=changed,
        )
        open_summary(page, day_on_select=FIRST_DAY)
        expect_amount(page, "190,00")
        current = stored_report_parts(client)
        assert _unchanged_daily_parts(current, renamed, first, second, 130, file_b) == preserved
        revision += changed
        assert read_workspace_context(page)["revision"] == revision
        if not changed:
            assert current == previous, "Repeated import rewrote the checkout"
        previous = current
    return renamed


def _restart_and_check_sources(client, folder, generations, renamed, note):
    before_restart = client.state()
    preserved = generations(folder)
    # One weekly report, the warning fixture and three composed daily reports.
    assert before_restart["reports"] == 5, before_restart
    client.restart(before_restart["reports"], 9242)
    page = client.page
    assert client.state()["generation"] == before_restart["generation"]
    assert generations(folder) == preserved
    assert read_sources(page, read_workspace_context(page)["token"]) == renamed
    common_period(page, "Неделя", "2024-01-01")
    expect_amount(page, "190,00")
    choose_data(page, SOURCE_A)
    expect_amount(page, "130,00")
    choose_data(page, SOURCE_B)
    expect_amount(page, "60,00")
    open_old_reports_from_summary(page, "В выбранном диапазоне есть недельные отчёты")
    check_saved_source_details(page)
    assert generations(folder) == preserved
    note(
        "f32-saved-source-details-after-restart",
        amounts=[190, 130, 60],
        sources=renamed,
    )
    return before_restart, preserved


def _expect_average_card_and_total(page, amount, count, ratio, paired, paired_average):
    summary = page.locator("#s1")
    card = summary.locator('.metrics-grid [data-metric="average"]')
    split = paired != count
    title = "Известная сумма / всё количество —" if split else "Сумма / количество"
    expect(card.locator(".metric-name")).to_have_text(title)
    expect(card.locator(".metric-name")).to_be_visible()
    expect(card.locator(".metric-value")).to_have_text(ratio)
    expect(card.locator(".metric-value")).to_be_visible()
    basis = "По доступным данным"
    if split:
        basis += f" · {amount} / {count}"
        coverage = f"Количество в сопоставимых строках: {paired} из {count}."
        expect(card.get_by_text(coverage, exact=True)).to_be_visible()
        caption = card.get_by_role("strong")
        expect(caption).to_have_text(
            f"Среднее по заполненным строкам — {paired_average}, "
            f"было {paired_average}, 0%"
        )
        expect(caption).to_be_visible()
    else:
        partial = re.compile(
            r"^(Количество в сопоставимых строках:|Среднее по заполненным строкам)"
        )
        expect(card.get_by_text(partial)).to_have_count(0)
    expect(card.get_by_text(basis, exact=True)).to_be_visible()

    # The compact summary hides the footer. Check the paired mean in the full table.
    expand = summary.get_by_role("button", name="К полной сводке", exact=True)
    compact = expand.is_visible()
    if compact:
        expand.click()
    info = (
        "Данные заполнены частично"
        if split
        else "Известная сумма / всё известное количество"
    )
    expect(card.locator(".metric-info")).to_have_text(info)
    expect(card.locator(".metric-info")).to_be_visible()
    if not split:
        previous = f"Было по сопоставимым строкам {paired_average}"
        expect(card.get_by_text(previous, exact=True)).to_be_visible()

    table = summary.get_by_role(
        "table", name="Распределение по подразделениям", exact=True
    )
    expect(table.get_by_role("columnheader").nth(4)).to_have_accessible_name(
        "Сумма / количество"
    )
    footer = table.locator("tfoot").get_by_role("row")
    expect(footer.get_by_role("cell")).to_have_text(
        ["Итого", amount, count, "100,0%", paired_average, "0,00"]
    )
    expect(footer.get_by_role("cell").nth(4)).to_be_visible()
    if compact:
        summary.get_by_role("button", name="Компактная сводка", exact=True).click()


def _check_scoped_averages(page, first, second, note):
    open_summary(page)
    common_period(page, "День", SECOND_DAY)
    expect_amount(page, "0,00")
    common_period(page, "День", THIRD_DAY)
    expect_amount(page, "—")
    notice = page.locator("#s1 .quality-notice")
    expect(notice).to_be_visible()
    expect(notice).to_contain_text("нет дневных отчётов от выбранного источника")
    choose_data(page, SOURCE_A)
    expect_amount(page, "—")
    quantity = page.locator("#s1 .metrics-grid .metric-value").nth(1)
    expect(quantity).to_be_visible()
    expect(quantity).to_have_text("1")

    page.evaluate("orgs => referenceFilters.setOrganizations(orgs)", [first, second])
    common_period(page, "День", FIRST_DAY, end=THIRD_DAY, base=FIRST_DAY)
    metrics = page.locator("#s1 .metrics-grid .metric-value")
    for name, amount, count, ratio, paired, paired_average in [
        (SOURCE_A, "130,00", "3", "43,33", "2", "65,00"),
        (SOURCE_B, "60,00", "2", "30,00", "2", "30,00"),
        ("Общий итог", "190,00", "5", "38,00", "4", "47,50"),
    ]:
        choose_data(page, name)
        expect(metrics).to_have_text([amount, count, ratio], timeout=90_000)
        _expect_average_card_and_total(page, amount, count, ratio, paired, paired_average)
    note("f32-installed-overall-average-by-source", values=[43.33, 30, 38])


def _check_autoimport_disabled(
    client, folder, first, auto_book, saved_rule, generations, preserved
):
    page = client.page
    navigate(page, "upload")
    page.locator("#unifiedUploadImport").click()
    page.locator("#uploadSourceFolder").click()
    expect(page.locator("#sourceAutoImport")).to_be_disabled()
    expect(page.locator("#sourceAutoImport")).not_to_be_checked()
    expect(page.locator("#sourceAutoStatus")).to_contain_text("Автоимпорт недоступен")
    workbook(auto_book, first, [17])
    page.locator("#sourceFolderRefresh").click()
    expect(page.locator("#sourceFolderRefresh")).to_be_enabled()
    expect(page.locator("#sourceFolderRows")).to_contain_text(auto_book.name)
    before_auto = client.state()
    assert_rejected(
        lambda: api(page, "nativeFolderImportSession", True),
        "F-32 granted an unsupported autoimport lease",
        "автоимпорт недоступен",
    )
    assert api(page, "list")["rules"][auto_book.name] == saved_rule
    assert client.state() == before_auto and generations(folder) == preserved


def _check_retention(client, folder, reviewed, preserved, generations, note):
    page = client.page
    navigate(page, "databases")
    retention = page.locator("#sharedSnapshotRetention")
    expect(retention).to_be_enabled()
    confirm(client, retention, "Включить автоочистку снимков в папке")
    expect(retention).to_have_text("Выключить очистку снимков")
    pruned = generations(folder)
    initial, activation = reviewed["generation"], reviewed["generation"] + 1
    head = client.state()["generation"]
    kept = {initial, activation, head - 2, head - 1, head}
    for name, entry in pruned.items():
        assert preserved[name] == entry
    for number in kept:
        assert f"analiz-generation-{number:020}.snapshot" in pruned
    assert len(pruned) < len(preserved), (pruned, preserved)
    control = folder / ".analiz-parts-retention-control"
    marker = folder / "analiz-generation-format.snapshot"
    control_hash = hashlib.sha256(control.read_bytes()).hexdigest()
    marker_hash = hashlib.sha256(marker.read_bytes()).hexdigest()
    note(
        "f32-managed-retention-keeps-anchor-and-control",
        generations=pruned,
        controlSha256=control_hash,
        markerSha256=marker_hash,
    )
    return _RetainedShare(pruned, head, control, control_hash, marker, marker_hash)


def _return_to_separate_folder(
    client, folder, backup, retained, native_select, generations
):
    page = client.page
    target = folder.parent / "f32-returned-v4"
    target.mkdir()
    return_button = page.locator("#sharedWorkspaceReturnToV4")
    expect(return_button).to_be_enabled()
    for accepted in (False, True):
        suffix = "confirm" if accepted else "cancel"
        return_button.click()
        native_select(
            client, backup, "return-backup", f"f32-return-backup-{suffix}", chains=True
        )
        native_select(
            client, target, "return-folder", f"f32-return-folder-{suffix}", chains=True
        )
        prompt = "Восстановить v4 в отдельной общей папке?"
        dialog, owner = client.confirmations.find_dialog(prompt)
        client.confirmations.answer(dialog, owner, prompt, 1 if accepted else 2)
        expect(return_button).to_be_enabled()
        assert generations(folder) == retained.generations
        assert (
            hashlib.sha256(retained.control.read_bytes()).hexdigest()
            == retained.control_hash
        )
        assert (
            hashlib.sha256(retained.marker.read_bytes()).hexdigest()
            == retained.marker_hash
        )
        if not accepted:
            assert not list(target.iterdir())
    return target


def _verify_latest_backup(client, require_private_database):
    page = client.page
    wait_for_text(
        page,
        "#sharedWorkspaceMessage",
        "База v4 проверена и сохранена в отдельной папке",
        90_000,
    )
    message = page.locator("#sharedWorkspaceMessage").inner_text()
    reported = message.split("Резерв текущей v6: ", 1)[1].split(". Для работы с v4", 1)[
        0
    ]
    latest = Path(require_private_database(reported, client.data))
    assert latest.resolve().is_relative_to(client.data.resolve()) and latest.is_file()
    with closing(sqlite3.connect(latest.as_uri() + "?mode=ro", uri=True)) as sealed:
        assert sealed.execute("PRAGMA integrity_check").fetchone() == ("ok",)
        assert sealed.execute("PRAGMA user_version").fetchone() == (6,)
        assert (
            sealed.execute("""SELECT s.slot, sum(r.amount) FROM daily_report_part_rows r
            JOIN report_data_sources s ON s.id=r.source_id GROUP BY s.slot ORDER BY s.slot""").fetchall()
            == [(1, 130), (2, 60)]
        )
    return latest


def _disconnect_and_check_personal(client, folder, generations, preserved, note):
    page = client.page
    navigate(page, "databases")
    confirm(
        client,
        page.locator("#sharedWorkspaceDisconnect"),
        "Перейти в личную базу на этом компьютере?",
    )
    wait_for_app_state(
        page,
        "sharedWorkspace.state?.mode==='personal' && !sharedWorkspace.busy "
        "&& unifiedUI.snapshot?.reports===0",
        "F-32 switch to the private personal database",
    )
    assert (
        Path(api(page, "info")["dataFile"]).resolve() == client.personal_file.resolve()
    )
    expect(page.locator("#referenceData")).to_have_text("Общий итог")
    expect(page.locator("#referenceData")).to_be_disabled()
    assert generations(folder) == preserved
    note("f32-switch-to-personal-preserves-shared-generations")


def check_f32_share(
    client,
    observer,
    folder,
    connect_shared,
    native_select,
    generations,
    note,
    observe_legacy,
    require_private_database,
):
    page, directory = client.page, client.root
    organizations = api(page, "nativeSettingsBootstrap")["org_names"]
    first, second = organizations[:2]
    expect(page.locator("#referenceData")).to_be_disabled()
    connect_shared(client, folder)
    expect(page.locator("#sharedWorkspaceActivateParts")).to_be_visible()
    open_summary(page)
    expect(common_filters(page).locator("#referenceData")).to_have_text("Общий итог")
    expect(page.locator("#referenceData")).to_be_disabled()

    _publish_weekly_report(
        client, folder, first, native_select, generations, note, observe_legacy
    )
    seed_calendar_warning(client, organizations)
    seed_move_groups(page)
    auto_book, saved_rule, context = _prepare_local_rule(
        client, first, folder, generations, note
    )
    reviewed, backup = _check_activation(
        client, folder, context, generations, require_private_database, note
    )

    renamed = _import_daily_parts(client, first, second, native_select)
    check_installed_structure(page, note)
    check_installed_deviations(page, note)
    check_installed_frequency(page, note)
    check_installed_group_move(client, observer, folder, generations, note)
    before_restart, preserved = _restart_and_check_sources(
        client, folder, generations, renamed, note
    )
    page = client.page
    _check_scoped_averages(page, first, second, note)
    _check_autoimport_disabled(
        client, folder, first, auto_book, saved_rule, generations, preserved
    )
    note(
        "f32-ordinary-import-restart-and-scoped-summary",
        amounts=[100, 160, 190, 190],
        filters=[190, 130, 60],
        sources=renamed,
        generation=before_restart["generation"],
    )
    open_summary(page)
    verify_output(client, directory, second, note)
    check_installed_calendar_quality(page, first, second, note)
    assert generations(folder) == preserved

    preserved = check_installed_reviewed_changes(
        client, observer, folder, native_select, generations, note
    )

    retained = _check_retention(client, folder, reviewed, preserved, generations, note)
    target = _return_to_separate_folder(
        client, folder, backup, retained, native_select, generations
    )
    latest = _verify_latest_backup(client, require_private_database)
    assert client.state()["generation"] == retained.head
    connect_shared(observer, target, reports=2)
    assert observer.state()["generation"] == 1
    assert not invoke(observer.page, "shared_workspace_status")["report_parts"]
    assert generations(folder) == retained.generations
    note(
        "f32-return-publishes-separate-v4-and-retains-fresh-v6",
        sourceGeneration=retained.head,
        returned=observer.state(),
        snapshots=generations(target),
        latestV6Sha256=hashlib.sha256(latest.read_bytes()).hexdigest(),
        retainedV4Sha256=hashlib.sha256(backup.read_bytes()).hexdigest(),
    )
    _disconnect_and_check_personal(
        client, folder, generations, retained.generations, note
    )
