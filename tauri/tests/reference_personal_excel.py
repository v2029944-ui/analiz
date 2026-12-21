"""Manual native Excel on the existing disposable personal-v6 WebView2 fixture."""

import json
import sqlite3
from contextlib import closing
from xml.sax.saxutils import escape
from zipfile import ZipFile

from playwright.sync_api import expect

DAY = "2024-01-06"
PROMPT = "Применить проверенный Excel в диагностической личной v6?"


def workbook(path, rows):
    cells = ["<worksheet><sheetData>"]
    for line, row in enumerate([("Работа", "Количество", "Сумма"), *rows], 1):
        cells.append(f'<row r="{line}">')
        for column, value in zip("ABC", row, strict=True):
            if value:
                cells.append(
                    f'<c r="{column}{line}" t="inlineStr"><is><t>{escape(value)}</t></is></c>'
                )
        cells.append("</row>")
    cells.append("</sheetData></worksheet>")
    with ZipFile(path, "w") as package:
        package.writestr("xl/worksheets/sheet1.xml", "".join(cells))
        package.writestr(
            "xl/workbook.xml",
            '<workbook xmlns:r="r"><sheets><sheet name="Отчёт" r:id="r1"/></sheets></workbook>',
        )
        package.writestr(
            "xl/_rels/workbook.xml.rels",
            '<Relationships><Relationship Id="r1" Target="worksheets/sheet1.xml"/></Relationships>',
        )


def saved_parts(database, source_a, source_b):
    with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as db:
        count, amount = db.execute(
            "SELECT sum(count),sum(amount) FROM daily_report_part_rows WHERE day=?",
            (DAY,),
        ).fetchone()
        a_amount = db.execute(
            "SELECT sum(amount) FROM daily_report_part_rows WHERE day=? AND source_id=?",
            (DAY, source_a),
        ).fetchone()[0]
        b_row = db.execute(
            """SELECT count,amount,issues,hex(content_sha256) FROM daily_report_part_rows
            JOIN daily_report_part_quality USING(day,source_id) JOIN daily_report_parts USING(day,source_id)
            WHERE day=? AND source_id=?""",
            (DAY, source_b),
        ).fetchone()
    return count, amount, a_amount, b_row


def confirm_excel(page, confirmations, request, accept, expected_error=None):
    page.evaluate(
        """request => {
      let button = document.querySelector('#smokePersonalExcelApply');
      if (!button) {
        button = document.createElement('button');
        button.id = 'smokePersonalExcelApply';
        button.type = 'button';
        button.textContent = 'Применить синтетический Excel';
        document.querySelector('#importBackup').closest('section').append(button);
      }
      button.onclick = async () => {
        button.dataset.result = 'pending';
        try {
          const result = await window.__TAURI__.core.invoke('smoke_personal_excel', {
            request, workspaceToken: window.sharedWorkspace.state.workspace_token});
          button.dataset.result = JSON.stringify({result});
        } catch (error) {
          button.dataset.result = JSON.stringify({error: String(error)});
        }
      };
    }""",
        request,
    )
    trigger = page.locator("#smokePersonalExcelApply")
    before = confirmations.revision()
    trigger.click()
    try:
        dialog, owner = confirmations.find_dialog(PROMPT)
    except AssertionError as error:
        error.add_note(
            f"Excel Apply IPC response: {trigger.get_attribute('data-result')}"
        )
        raise
    assert confirmations.revision() == before
    confirmations.answer(dialog, owner, PROMPT, 1 if accept else 2)
    expect(trigger).not_to_have_attribute("data-result", "pending")
    response = json.loads(trigger.get_attribute("data-result"))
    if expected_error:
        assert expected_error in response.get("error", ""), response
        return None
    assert "result" in response, response
    return response["result"]


def review_excel(page, confirmations, file, source, orgs):
    options = {
        "kind": "legacy",
        "options": {
            "sheet": "xl/worksheets/sheet1.xml",
            "kind": "day",
            "start": DAY,
            "organizations": orgs,
            "periodDates": [DAY],
            "mappings": [
                {"header_row": 1, "work_col": 1, "count_col": 2, "amount_col": 3}
            ],
        },
    }
    request = {"file": file, "options": options, "source_id": source}
    before = confirmations.revision()
    reply = page.evaluate(
        """request => window.__TAURI__.core.invoke('smoke_personal_excel', {
      request, workspaceToken: window.sharedWorkspace.state.workspace_token})""",
        request,
    )
    assert confirmations.revision() == before
    assert reply["source"]["id"] == source and reply["changedCount"] == 1
    request["confirmed"] = {
        "review_token": reply["reviewToken"],
        "acknowledgments": {
            "replacePart": True,
            "acceptOtherSource": False,
            "acceptQuality": True,
        },
    }
    return request


def check_personal_excel(page, profile, database, confirmations, sources, orgs):
    from reference_file_dialogs import OwnedFileDialogs
    from windows_smoke import navigate, set_calendar_field, wait_for_text

    a, b = [source_id for _, source_id, _ in sources]
    org = orgs[0]
    workbook(
        profile / "a.xlsx",
        [(org, "15", ""), ("Монтаж", "10", "100"), ("Монтаж", "5", "")],
    )
    workbook(profile / "b.xlsx", [(org, "0", "60"), ("Монтаж", "", "60")])
    workbook(
        profile / "a-replacement.xlsx",
        [(org, "15", "130"), ("Монтаж", "10", "130"), ("Монтаж", "5", "")],
    )

    dialogs = OwnedFileDialogs(confirmations)
    title = "Выберите XLSX для нативного импорта"

    def inspect(
        file, source, expected_source_amount, expected_known_total, *, replacement=False
    ):
        navigate(page, "upload")
        page.locator("#unifiedUploadImport").click()
        page.locator("#uploadSourceFile").click()
        page.locator("#excelFile").click()
        hwnd, owner = dialogs.find(title)
        dialogs.open_file_for_preview(
            hwnd, owner, title, profile / file, profile / (file + ".png")
        )
        wait_for_text(page, "#excelFileStatus", file)
        page.locator("#importType").select_option("day")
        page.locator('#importLayoutChoices [data-layout="legacy"]').click()
        set_calendar_field(page, "importWeek", DAY)
        picker = page.locator("#f32ImportSource")
        expect(picker).to_be_visible()
        expect(picker.get_by_role("radio")).to_have_count(len(sources))
        picker.locator(f'input[value="{source}"]').check()
        expect(picker.locator("input:checked")).to_have_value(source)
        before = confirmations.revision()
        page.locator("#inspectFile").click()
        wait_for_text(page, "#unifiedImportStatus", "Проверка завершена", 90_000)
        assert confirmations.revision() == before
        preview = page.locator("#importPreview")
        row = preview.get_by_role("row").filter(has=page.get_by_text(".".join(reversed(DAY.split("-"))), exact=True))
        expect(row.get_by_role("cell").nth(2)).to_have_text(expected_source_amount)
        expect(row.get_by_role("cell").last).to_have_text(
            f"— (известная сумма: {expected_known_total},00, данные неполные)"
        )
        if replacement:
            page.locator("#replaceExisting").check()
        return next(name for _, source_id, name in sources if source_id == source)

    def save(name, changed, *, accept=True):
        prompt = "Повторно проверить Excel и сохранить"
        page.locator("#saveImport").click()
        dialog, owner = confirmations.find_dialog(prompt)
        confirmations.answer(dialog, owner, prompt, 1 if accept else 2)
        expected = (
            f"Источник «{name}». Изменено дней: {changed}."
            if accept
            else "Сохранение отменено"
        )
        wait_for_text(page, "#unifiedImportStatus", expected, 90_000)

    first = inspect("a.xlsx", a, "— (известная сумма: 100,00, данные неполные)", 100)
    save(first, 0, accept=False)
    assert saved_parts(database, a, b) == (None, None, None, None)
    save(first, 1)
    assert saved_parts(database, a, b) == (15, 100, 100, None)

    second = inspect("b.xlsx", b, "60,00", 160)
    expect(page.locator("#importPreview")).to_contain_text(
        "Есть замечания к качеству Excel."
    )
    save(second, 1)
    with_b = saved_parts(database, a, b)
    assert with_b[:3] == (15, 160, 100)
    assert (
        with_b[3][:2] == (None, 60)
        and "Количество не указано: сумма учтена" in with_b[3][2]
    )

    replaced_name = inspect(
        "a-replacement.xlsx",
        a,
        "— (известная сумма: 130,00, данные неполные)",
        190,
        replacement=True,
    )
    save(replaced_name, 1)
    replaced = saved_parts(database, a, b)
    assert replaced == (15, 190, 130, with_b[3])
    before_repeat = confirmations.revision()
    save(
        inspect(
            "a-replacement.xlsx", a, "— (известная сумма: 130,00, данные неполные)", 190
        ),
        0,
    )
    assert confirmations.revision() == before_repeat
    assert saved_parts(database, a, b) == replaced
    return with_b, replaced
