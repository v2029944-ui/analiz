"""Installed source-name acceptance in the confirmed disposable personal profile."""

import sqlite3
from contextlib import closing

from playwright.sync_api import expect
from reference_personal_excel import DAY, saved_parts

NAME = "Личная бригада — проверка переименования"


def part_snapshot(database):
    with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as conn:
        return tuple(
            conn.execute(query).fetchall()
            for query in (
                "SELECT * FROM composed_report_days ORDER BY day",
                "SELECT * FROM daily_report_parts ORDER BY day,source_id",
                "SELECT * FROM daily_report_part_organizations ORDER BY day,source_id,organization",
                "SELECT * FROM daily_report_part_rows ORDER BY day,source_id,row_no",
                "SELECT * FROM daily_report_part_quality ORDER BY day,source_id",
            )
        )


def summary(page):
    page.locator("#sharedHeader .main-nav").get_by_role(
        "button", name="Сводка", exact=True
    ).click()
    expect(page.locator("#s1")).to_be_visible()


def expect_summary_amount(page, amount):
    expected = f"{amount:.2f}".replace(".", ",")
    expect(page.locator("#s1 .metric-value").first).to_have_text(
        expected, timeout=90_000
    )


def choose_source(page, name, amount):
    from reference_data_smoke import apply_filter_edits
    from shared_period_controls import common_filters

    button = common_filters(page).locator("#referenceData")
    expect(button).to_be_enabled()
    button.click()
    page.locator("#sheet").get_by_role("button", name=name, exact=True).click()
    apply_filter_edits(page)
    expect(button).to_have_text(name)
    expect_summary_amount(page, amount)


def check_personal_source_rename(page, profile, database, confirmations, sources):
    from reference_file_dialogs import OwnedFileDialogs
    from shared_period_controls import common_filters, common_period
    from windows_smoke import (
        assert_rejected,
        invoke,
        navigate,
        set_calendar_field,
        wait_for_text,
    )

    a, b = [source_id for _, source_id, _ in sources]
    old_name, b_name = [name for _, _, name in sources]
    before = part_snapshot(database)
    saved = saved_parts(database, a, b)
    assert saved[:3] == (15, 190, 130) and saved[3][:2] == (None, 60)
    workspace = invoke(page, "shared_workspace_status")
    assert (
        workspace["diagnostic_personal_excel"]
        and workspace["daily_source_filters"]
        and workspace["generation"] is None
    )
    token = workspace["workspace_token"]
    revision = confirmations.revision()

    summary(page)
    common_period(page, "День", DAY)
    choose_source(page, old_name, 130)

    navigate(page, "upload")
    page.locator("#unifiedUploadImport").click()
    page.locator("#uploadSourceFile").click()
    page.locator("#excelFile").click()
    dialogs = OwnedFileDialogs(confirmations)
    title = "Выберите XLSX для нативного импорта"
    hwnd, owner = dialogs.find(title)
    dialogs.open_file_for_preview(
        hwnd,
        owner,
        title,
        profile / "a-replacement.xlsx",
        profile / "rename-source.png",
    )
    wait_for_text(page, "#excelFileStatus", "a-replacement.xlsx")
    page.locator("#importType").select_option("day")
    page.locator('#importLayoutChoices [data-layout="legacy"]').click()
    set_calendar_field(page, "importWeek", DAY)
    picker = page.locator("#f32ImportSource")
    picker.locator(f'input[value="{a}"]').check()
    page.locator("#inspectFile").click()
    expect(page.locator("#importPreview")).to_contain_text(old_name, timeout=90_000)

    navigate(page, "storage")
    settings = page.locator("#reportPartsSettings")
    expect(settings).to_be_visible()
    inputs = settings.get_by_role("textbox")
    expect(inputs.nth(0)).to_have_value(old_name)
    expect(inputs.nth(1)).to_have_value(b_name)
    inputs.nth(0).fill(NAME)
    settings.get_by_role("button", name="Сохранить название").first.click()
    expect(settings.locator("#reportPartsSettingsStatus")).to_have_text(
        "Название источника сохранено."
    )
    expect(inputs.nth(0)).to_have_value(NAME)
    expect(inputs.nth(1)).to_have_value(b_name)
    assert confirmations.revision() == revision + 1
    assert invoke(page, "shared_workspace_status")["workspace_token"] == token

    args = {
        "workspaceToken": token,
        "revision": revision + 1,
        "sourceId": a,
        "name": NAME,
    }
    identical = invoke(page, "smoke_personal_rename_source", args)
    assert identical == {
        "revision": revision + 1,
        "sources": [{"id": a, "name": NAME}, {"id": b, "name": b_name}],
    }
    for invalid in (
        {"workspaceToken": "stale"},
        {"revision": revision},
        {"name": ""},
        {"name": b_name},
    ):
        assert_rejected(
            lambda invalid=invalid: invoke(
                page, "smoke_personal_rename_source", {**args, **invalid}
            ),
            "Accepted stale or invalid personal source rename",
        )

    navigate(page, "upload")
    expect(picker).to_be_visible()
    expect(picker.locator("input:checked")).to_have_value(a)
    expect(picker.get_by_role("radio", name=NAME, exact=True)).to_be_checked()
    expect(page.locator("#importPreview")).to_be_empty()
    expect(page.locator("#saveImport")).to_be_disabled()

    summary(page)
    expect(common_filters(page).locator("#referenceData")).to_have_text(NAME)
    expect_summary_amount(page, 130)
    choose_source(page, b_name, 60)
    choose_source(page, "Общий итог", 190)
    assert (
        confirmations.revision() == revision + 1 and part_snapshot(database) == before
    )
    assert saved_parts(database, a, b) == saved
    return [(sources[0][0], a, NAME), sources[1]]
