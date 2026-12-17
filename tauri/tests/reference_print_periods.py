"""Check actual WebView2 print-button previews on a private four-day SQLite fixture."""

import csv
import io
import json
from datetime import date
from math import isclose
from pathlib import Path

from playwright.sync_api import expect
from reference_analytics_text import check_analytics_text
from reference_data_smoke import apply_filter_edits, choose_calendar_date
from reference_print_probe import probe_reference_print
from shared_period_controls import common_filters, common_period


def period_print_workbooks(organizations):
    first, second, third, fourth = organizations
    for day, a_amount, b_amount in [
        (1, 20000, 15000),
        (2, 20000, 0),
        (3, 20000, None),
        (4, 24000, 0),
    ]:
        rows = [
            ["Работа", "Количество", "Сумма"],
            [first, 14, a_amount],
            ["A", 10, a_amount],
            ["A", 4, None],
        ]
        if b_amount is not None:
            rows.extend([[second, 5, b_amount], ["B", 5, b_amount]])
        c_third = 400 * (day + 1)
        c_fourth = 400 * (day + 4)
        rows.extend(
            [
                [third, 2, c_third],
                ["Контрольная работа", 2, c_third],
                [fourth, 4, c_fourth],
                ["Контрольная работа", 4, c_fourth],
            ]
        )
        yield f"2024-01-0{day}", rows


def _csv_rows(button):
    # Read the actual exported Blob and cancel its exact link before download.
    # This observer is scoped to the CSV click and removed before opening print.
    source = button.evaluate("""async button => {
      const create = URL.createObjectURL;
      let blob, url, downloads=0;
      function intercept(event) {
        const node=event.target;
        if (node instanceof HTMLAnchorElement && node.download && node.href===url) {
          event.preventDefault(); downloads++;
        }
      }
      URL.createObjectURL = function(value) {
        const result=create.call(URL,value);
        if(value.type==='text/csv;charset=utf-8'){blob=value;url=result;}
        return result;
      };
      document.addEventListener('click',intercept,true);
      try {
        button.click();
        if(!blob || downloads!==1) throw Error('Expected exactly one intercepted CSV download');
        return await blob.text();
      } finally {
        document.removeEventListener('click',intercept,true);
        URL.createObjectURL=create;
      }
    }""")
    return list(csv.reader(io.StringIO(source.lstrip("\ufeff")), delimiter=";"))


def _number(value):
    if value in ("", "—"):
        return None
    return float(
        "".join(value.split()).replace("−", "-").replace(",", ".").removesuffix("%")
    )


def _verify_csv(visible, exported, *, points):
    header, *rows = visible
    start = exported.index(header) + 1
    csv_rows = exported[start : start + len(rows)]
    assert len(csv_rows) == len(rows), csv_rows
    numeric = (4, 5, 9, 10) if points else (1, 3, 5, 6)
    dates = (2, 3, 7, 8) if points else ()
    for on_screen, raw in zip(rows, csv_rows, strict=True):
        assert len(on_screen) == len(raw) == len(header), (on_screen, raw)
        for index, (cell, exported_cell) in enumerate(zip(on_screen, raw, strict=True)):
            if index in numeric:
                rendered, expected = _number(cell), _number(exported_cell)
                assert (
                    rendered is expected
                    if expected is None
                    else rendered is not None
                    and isclose(rendered, expected, abs_tol=0.0051)
                ), (cell, exported_cell)
            elif index in dates:
                expected = (
                    date.fromisoformat(exported_cell).strftime("%d.%m.%Y")
                    if exported_cell
                    else "—"
                )
                assert cell == expected, (cell, exported_cell)
            else:
                assert cell == exported_cell, (cell, exported_cell)


def _check_button(
    page,
    host,
    table,
    output,
    pid,
    *,
    points,
    exported=None,
    caption_parts=("01.01.2024", "02.01.2024", "03.01.2024", "04.01.2024"),
    artifact_stem="reference-print-period",
):
    button_name, title, kind = (
        ("Печать страницы", "Точки динамики периодов", "points")
        if points
        else ("Печать итогов", "Итоги двух интервалов", "totals")
    )
    trigger = host.get_by_role("button", name=button_name, exact=True)
    expect(trigger).to_be_visible()
    expect(trigger).to_be_enabled()
    rows = table.evaluate("""table => Array.from(table.rows, row =>
        Array.from(row.cells, cell => cell.textContent.trim()))""")
    if exported is None:
        exported = _csv_rows(
            host.get_by_role("button", name="Скачать таблицу CSV: Динамика периодов")
        )
    _verify_csv(rows, exported, points=points)
    trigger.evaluate("""button => {
        window.periodPrintEvidence = {activations:[], contents:[]};
        const capture=window.periodPrintEvidence;
        button.addEventListener('click',event=>capture.activations.push({
            label:button.textContent.trim(),trusted:event.isTrusted
        }),{capture:true,once:true});
        addEventListener('beforeprint',function inspect() {
            const report=document.getElementById('printReport'),table=report.querySelector('table');
            capture.contents.push({
                title:report.querySelector('h1')?.textContent,
                caption:report.querySelector('p')?.textContent,
                classes:table?.className,
                rows:table?Array.from(table.rows,row=>Array.from(row.cells,cell=>cell.textContent.trim())):[]
            });
        },{once:true});
    }""")
    prefix = artifact_stem + "-" + kind
    probe = probe_reference_print(
        page, output, pid, trigger=trigger, artifact_prefix=prefix
    )
    assert probe["status"] == "observed-button-cancel" and probe["cancel_observed"], (
        probe["status"]
    )
    captured = page.evaluate("window.periodPrintEvidence")
    (output / f"{prefix}-content.json").write_text(
        json.dumps(
            {
                "button": button_name,
                "visible": rows,
                "csv": exported,
                "beforeprint": captured,
                "preview": probe["status"],
            },
            ensure_ascii=False,
            indent=2,
        ),
        encoding="utf-8",
    )
    assert captured["activations"] == [{"label": button_name, "trusted": True}], (
        captured
    )
    assert len(captured["contents"]) == 1, captured
    printed = captured["contents"][0]
    assert printed["title"] == title, printed
    assert set(printed["classes"].split()) == {
        "period-dynamics-print",
        "period-dynamics-print-" + kind,
    }, printed
    assert all(part in printed["caption"] for part in caption_parts), printed
    assert printed["rows"] == rows, printed
    expect(trigger).to_be_visible()
    return rows[1:]


def _open_unequal_periods(page, comparison, organizations, group):
    # Reuse the four imported reports. January 5 has no report in any division.
    page.evaluate(
        """async ({organizations, group}) => {
      await referenceFilters.setOrganizations(organizations);
      await referenceFilters.setWorks(false, [[group.key, group]]);
    }""",
        {"organizations": organizations, "group": group},
    )
    common_period(page, "День", "2024-01-03", "2024-01-05", base="2024-01-01")
    comparison.locator("#refComparisonDates [data-edit-base]").click()
    choose_calendar_date(
        page, comparison.locator('[data-compare-date="1"]'), "2024-01-02"
    )
    expect(comparison.locator("#refComparisonDates [data-lengths]")).to_have_text(
        "Дней в базе: 2 · в анализируемом периоде: 3 · Интервалы разной длительности."
    )
    expect(comparison.get_by_label("Состав показателя")).to_have_value("selected")
    dynamics = comparison.locator(".period-dynamics")
    table_toggle = dynamics.get_by_role("button", name="Таблица точек", exact=True)
    if table_toggle.get_attribute("aria-pressed") != "true":
        table_toggle.click()
    totals_table = dynamics.locator(".period-dynamics-totals table")
    points_table = dynamics.get_by_role("table").filter(
        has=page.get_by_role("columnheader", name="Значение базы", exact=True)
    )
    expect(totals_table.locator("tbody tr")).to_have_count(3, timeout=90_000)
    expect(points_table.locator("tbody tr")).to_have_count(9, timeout=90_000)
    return dynamics, totals_table, points_table


def _check_period_conditions(exported, organizations_text):
    assert ["Подразделения", organizations_text] in exported and [
        "Состав",
        "G",
    ] in exported, exported
    periods = (
        "01.01.2024 — 02.01.2024 (2 дн.)",
        "03.01.2024 — 05.01.2024 (3 дн.)",
        "Интервалы разной длины",
        "Сумма / количество",
        "Шаг: день",
    )
    conditions = next(
        row[1] for row in exported if len(row) == 2 and row[0] == "Условия"
    )
    assert all(part in conditions for part in periods), conditions
    return periods


def _period_csv_offsets(exported):
    totals_start = next(
        index + 1 for index, row in enumerate(exported) if row and row[0] == "Объект"
    )
    points_start = next(
        index + 1
        for index, row in enumerate(exported)
        if row and row[0] == "Шаг" and len(row) == 12
    )
    return totals_start, points_start


def _check_unequal_csv_rows(exported):
    totals_start, points_start = _period_csv_offsets(exported)
    assert points_start - totals_start == 5 and len(exported[points_start:]) == 9, (
        exported
    )
    assert exported[points_start - 2] in ([], [""]), exported
    for row in exported[points_start:]:
        if row[0] == "День 3":
            assert row[2:7] == ["", "", "", "", "Вне интервала"], row
            assert row[7:11] == ["2024-01-05", "2024-01-05", "1", ""], row


def _check_unequal_totals(totals, organizations):
    assert [row[0] for row in totals] == organizations, totals
    second_total = totals[1]
    assert _number(second_total[3]) == 0 and "пропусков: 2" in second_total[4], (
        second_total
    )


def _check_missing_and_zero(by_point, second):
    missing = by_point["День 1", second]
    assert missing[2:4] == ["01.01.2024"] * 2 and missing[7:9] == ["03.01.2024"] * 2, (
        missing
    )
    assert missing[10] == "—" and missing[11] == "Нет отчёта · пропусков: 1", missing
    zero = by_point["День 2", second]
    assert zero[2:4] == ["02.01.2024"] * 2 and zero[7:9] == ["04.01.2024"] * 2, zero
    assert _number(zero[10]) == 0 and zero[11] == "Полные данные", zero


def _check_unequal_points(points, organizations):
    by_point = {(row[0], row[1]): row for row in points}
    assert set(by_point) == {
        (f"День {day}", org) for day in range(1, 4) for org in organizations
    }, points
    _check_missing_and_zero(by_point, organizations[1])
    for org in organizations:
        outside = by_point["День 3", org]
        assert outside[2:7] == ["—", "—", "—", "—", "Вне интервала"], outside
        assert outside[7:] == [
            "05.01.2024",
            "05.01.2024",
            "1",
            "—",
            "Нет отчёта · пропусков: 1",
        ], outside


def _check_unequal_periods(page, comparison, output, pid, organizations, group):
    dynamics, totals_table, points_table = _open_unequal_periods(
        page, comparison, organizations, group
    )
    exported = _csv_rows(
        dynamics.get_by_role("button", name="Скачать таблицу CSV: Динамика периодов")
    )
    organizations_text = ", ".join(organizations)
    periods = _check_period_conditions(exported, organizations_text)
    _check_unequal_csv_rows(exported)

    caption_parts = (
        *periods,
        f"Подразделения: {organizations_text} · Состав: G (группа)",
    )
    options = {
        "exported": exported,
        "caption_parts": caption_parts,
        "artifact_stem": "reference-print-unequal-period",
    }
    totals = _check_button(
        page, dynamics, totals_table, output, pid, points=False, **options
    )
    points = _check_button(
        page, dynamics, points_table, output, pid, points=True, **options
    )
    _check_unequal_totals(totals, organizations)
    _check_unequal_points(points, organizations)


def check_period_comparison_print(
    page, temporary, output, pid, api, make_workbook, navigate
):
    assert (
        Path(api(page, "info")["dataFile"]).resolve()
        == (temporary / "reports.sqlite3").resolve()
    )
    initial = api(page, "nativeSettingsBootstrap")
    assert initial["reports"] == initial["groups"] == 0, initial
    organizations = initial["org_names"]
    assert len(organizations) == 4, organizations
    for stamp, rows in period_print_workbooks(organizations):
        source = temporary / f"period-print-{stamp}.xlsx"
        source.write_bytes(make_workbook(rows))
        options = {
            "sheet": "xl/worksheets/sheet1.xml",
            "kind": "day",
            "start": stamp,
            "organizations": organizations,
        }
        preview = api(page, "nativeLegacyImportPreview", str(source), options)
        assert (
            preview["reportCount"] == 1 and preview["conflicts"]["new_reports"] == 1
        ), preview
        saved = api(
            page,
            "nativeLegacyImportApply",
            str(source),
            options,
            preview["reviewToken"],
            {"replaceExact": False, "acceptCrossType": False, "acceptQuality": True},
        )
        assert saved["reports"] == 1, saved

    before_group = api(page, "nativeSettingsBootstrap")
    api(
        page,
        "unifiedGroupSave",
        before_group["revision"],
        None,
        "period-print-group",
        "G",
        ["A", "B"],
    )
    snapshot = page.evaluate("window.unifiedUI.refresh()")
    assert snapshot["reports"] == 4 and snapshot["groups"] == 1, snapshot
    choices = api(page, "unifiedNameOptions", snapshot["revision"], "", None, 50)[
        "rows"
    ]
    selection = [
        entry
        for entry in choices
        if (entry["name"], entry["kind"])
        in [("G", "group"), ("Контрольная работа", "work")]
    ]
    assert len(selection) == 2, choices
    await_scope = """async ({organizations,selection}) => {
      await referenceFilters.setOrganizations(organizations);
      await referenceFilters.setWorks(false,new Map(selection.map(entry=>[entry.key,entry])));
    }"""
    page.evaluate(await_scope, {"organizations": organizations, "selection": selection})
    common_period(page, "День", "2024-01-03", "2024-01-04", base="2024-01-01")
    navigate(page, "comparison")
    comparison = page.locator("#comparison")
    comparison.get_by_role("button", name="Динамика периодов", exact=True).click()
    comparison.get_by_role("group", name="Показатель динамики").get_by_role(
        "button", name="Сумма / количество", exact=True
    ).click()
    dynamics = comparison.locator(".period-dynamics")
    totals_table = dynamics.locator(".period-dynamics-totals table")
    group = totals_table.get_by_role("row").filter(has_text="G (группа)")
    expect(group.get_by_role("cell").nth(1)).to_have_text(
        "1\u00a0833,33", timeout=90_000
    )
    expect(group.get_by_role("cell").nth(3)).to_have_text("1\u00a0760,00")
    expect(group.get_by_role("cell").nth(5)).to_have_text("—")
    _check_button(page, dynamics, totals_table, output, pid, points=False)

    comparison.get_by_role("group", name="Линии", exact=True).get_by_role(
        "button", name="Подразделения", exact=True
    ).click()
    comparison.get_by_label("Состав показателя").select_option("selected")
    dynamics.get_by_role("button", name="Таблица точек", exact=True).click()
    points_table = dynamics.get_by_role("table").filter(
        has=page.get_by_role("columnheader", name="Значение базы", exact=True)
    )
    second = organizations[1]
    missing = (
        points_table.get_by_role("row")
        .filter(has=page.get_by_role("cell", name=second, exact=True))
        .filter(has_text="День 1")
    )
    expect(missing).to_contain_text("Нет отчёта", timeout=90_000)
    points = _check_button(page, dynamics, points_table, output, pid, points=True)
    missing, zero = [row for row in points if row[1] == second]
    assert (
        missing[0] == "День 1" and missing[10] == "—" and "Нет отчёта" in missing[11]
    ), missing
    assert zero[0] == "День 2" and _number(zero[5]) == _number(zero[10]) == 0, zero
    _check_unequal_periods(
        page,
        comparison,
        output,
        pid,
        organizations[:3],
        next(entry for entry in selection if entry["kind"] == "group"),
    )
    check_analytics_text(page, output)
    final = api(page, "nativeSettingsBootstrap")
    assert final["revision"] == snapshot["revision"] and final["reports"] == 4, final


def check_same_name_comparison(page, temporary, output, api, make_workbook):
    # Add the identity controls after the print checks so January 5 remains a gap.
    organizations = api(page, "nativeSettingsBootstrap")["org_names"]
    organization = organizations[0]
    name, member, stamp = "Одноимённая позиция", "Работа внутри группы", "2024-01-06"
    source = temporary / "same-name.xlsx"
    source.write_bytes(
        make_workbook(
            [
                ["Работа", "Количество", "Сумма"],
                [organization, 8, 80],
                [member, 1, 10],
                [name, 7, 70],
            ]
        )
    )
    options = {
        "sheet": "xl/worksheets/sheet1.xml",
        "kind": "day",
        "start": stamp,
        "organizations": organizations,
    }
    preview = api(page, "nativeLegacyImportPreview", str(source), options)
    assert preview["reportCount"] == preview["conflicts"]["new_reports"] == 1, preview
    saved = api(
        page,
        "nativeLegacyImportApply",
        str(source),
        options,
        preview["reviewToken"],
        {"replaceExact": False, "acceptCrossType": False, "acceptQuality": True},
    )
    assert saved["reports"] == 1, saved

    revision = api(page, "nativeSettingsBootstrap")["revision"]
    created = api(
        page,
        "unifiedGroupTreeEdit",
        revision,
        {"kind": "create", "id": "same-name-group", "name": name, "parent": None},
    )
    groups = api(
        page, "unifiedManagementPage", created["revision"], "groups", name, None, 0, 50
    )["rows"]
    (group,) = [row for row in groups if row["name"] == name]
    api(page, "unifiedWorksAssign", created["revision"], [member], group["handle"])
    snapshot = page.evaluate("window.unifiedUI.refresh()")
    assert snapshot["reports"] == 5 and snapshot["work_group_hierarchy"], snapshot
    catalog = api(
        page, "unifiedNameOptionsAtPage", snapshot["revision"], "", 0, 50, True
    )["rows"]
    labels = {("group", f"{name} (группа)"), ("work", f"{name} (работа)")}
    identities = [row for row in catalog if (row["kind"], row["name"]) in labels]
    assert (
        len(identities) == 2
        and {(row["kind"], row["name"]) for row in identities} == labels
    ), catalog
    keys = [row["key"] for row in identities]
    assert len(set(keys)) == 2, identities
    series = api(
        page,
        "nativeWorkTimelines",
        snapshot["revision"],
        "day",
        stamp,
        stamp,
        [organization],
        keys,
        "day",
        [],
    )
    assert [(row["key"], row["kind"]) for row in series] == [
        (row["key"], row["kind"]) for row in identities
    ], series
    values = {
        row["kind"]: [
            (p["start"], p["missing"], p["total"]["count"], p["total"]["amount"])
            for p in row["points"]
        ]
        for row in series
    }
    assert values == {"group": [(stamp, 0, 1, 10)], "work": [(stamp, 0, 7, 70)]}, series

    page.evaluate(
        "organization => referenceFilters.setOrganizations([organization])",
        organization,
    )
    common_period(page, "День", stamp, base="2024-01-01")
    common_filters(page).locator('[data-pick="works"]').click()
    picker = page.get_by_role("dialog", name="Работы и группы")
    picker.get_by_role("button", name="Снять выбор", exact=True).click()
    picker.get_by_role("searchbox", name="Найти работу").fill(name)
    group_option = picker.get_by_role("checkbox", name=f"{name} (группа)", exact=True)
    expect(group_option).to_be_visible()
    expect(picker.get_by_role("checkbox", name=name, exact=True)).to_have_count(0)
    group_option.check()
    picker.get_by_role("button", name="Готово", exact=True).click()
    apply_filter_edits(page)

    comparison = page.locator("#comparison")
    comparison.get_by_role("group", name="Линии", exact=True).get_by_role(
        "button", name="Работы и группы", exact=True
    ).click()
    comparison.get_by_role("group", name="Показатель динамики").get_by_role(
        "button", name="Сумма", exact=True
    ).click()
    totals = comparison.locator(".period-dynamics-totals tbody tr")
    expect(totals.locator("td:first-child")).to_have_text(
        ["Итого по выбранным работам", f"{name} (группа)"], timeout=90_000
    )
    amount = page.evaluate('unifiedUI.fmt(10, "amount")')
    expect(totals.locator("td:nth-child(4)")).to_have_text(
        [amount, amount], timeout=90_000
    )
    (output / "same-name-comparison.json").write_text(
        json.dumps(
            {
                "date": stamp,
                "organization": organization,
                "identities": identities,
                "series": series,
                "visible_totals": totals.evaluate_all(
                    "rows => rows.map(row => [...row.cells].map(cell => cell.textContent))"
                ),
            },
            ensure_ascii=False,
            indent=2,
        ),
        encoding="utf-8",
    )
