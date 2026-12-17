"""Reference parity on small real XLSX fixtures. Not a whole-app/Windows claim."""

import argparse
import io
import json
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
import zipfile
from pathlib import Path

from playwright.sync_api import sync_playwright

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tests"))
from browser_source import browser_source
from test_daily_wide import wide_xlsx

ROOT = Path(__file__).resolve().parents[1]


def report_records(records, report_id, kind):
    return [
        item["data"]
        for item in records
        if item["record"] == kind and item.get("reportId") == report_id
    ]


def _use_1904_dates(parts, *, explicit_style):
    book = ET.fromstring(parts["xl/workbook.xml"])
    book.insert(0, ET.Element("workbookPr", {"date1904": "true"}))
    parts["xl/workbook.xml"] = ET.tostring(book)
    parts["xl/styles.xml"] = (
        b'<styleSheet><cellXfs count="2"><xf/><xf numFmtId="14"/></cellXfs></styleSheet>'
        if explicit_style
        else b'<styleSheet><cellXfs count="1"><xf numFmtId="14"/></cellXfs></styleSheet>'
    )
    for name in parts:
        if not name.startswith("xl/worksheets/"):
            continue
        sheet = ET.fromstring(parts[name])
        for cell in sheet.findall(".//{*}row[@r='18']/{*}c"):
            value = cell.find("{*}v")
            if value is not None:
                # The two Excel date systems are 1,462 days apart.
                value.text = str(int(value.text) - 1462)
                if explicit_style:
                    cell.attrib["s"] = "1"
        parts[name] = ET.tostring(sheet)


def _change_header(sheet, kind):
    row = next(r for r in sheet.findall(".//{*}row") if r.attrib.get("r") == "17")
    label = row.find(".//{*}t")
    if kind == "ambiguous-year":
        label.text = "Отчёт за 2024 2025 годы"
        return
    if kind == "tail-boundary":
        label.text, suffix = "aQ1 " + "x" * 60, "next"
    else:
        label.text, suffix = "Q", "1"
    cell = ET.SubElement(row, "c", r="B17", t="inlineStr")
    ET.SubElement(ET.SubElement(cell, "is"), "t").text = suffix


def _change_day_labels(sheet, kind):
    row = next(r for r in sheet.findall(".//{*}row") if r.attrib.get("r") == "18")
    if kind == "duplicate":
        texts = [c.find(".//{*}t") for c in row.findall("{*}c")]
        texts[2].text = texts[1].text
        return
    for t in row.findall(".//{*}t"):
        if t.text and t.text.startswith("2024-"):
            year, month, day = t.text.split("-")
            t.text = f"{int(day)}.{int(month)}.{year}\ufeffг."


def _use_shared_strings(sheet, parts):
    strings = []
    for c in sheet.findall(".//{*}c"):
        t = c.find(".//{*}t")
        if t is not None:
            value = t.text or ""
            strings.append(value)
            ref = c.attrib["r"]
            c.clear()
            c.attrib.update({"r": ref, "t": "s"})
            ET.SubElement(c, "v").text = str(len(strings) - 1)
    sst = ET.Element("sst")
    for text in strings:
        ET.SubElement(ET.SubElement(sst, "si"), "t").text = text
    parts["xl/sharedStrings.xml"] = ET.tostring(sst)


def _put_formula(sheet, cached):
    for cell in sheet.findall(".//{*}c[@r='B21']"):
        cell.insert(0, ET.Element("f"))
        cell[0].text = "1/2"
        if not cached:
            value = cell.find("{*}v")
            if value is not None:
                cell.remove(value)


def _change_total(sheet):
    row = next(r for r in sheet.findall(".//{*}row") if r.attrib.get("r") == "20")
    v = row.findall("{*}c")[-2].find("{*}v")
    v.text = str(float(v.text) + 1)


def _alter_first_sheet(parts, kind):
    if kind in {"duplicate", "suffix-space"}:
        edit, args = _change_day_labels, (kind,)
    elif kind in {"tail-boundary", "split-quarter", "ambiguous-year"}:
        edit, args = _change_header, (kind,)
    elif kind == "bad-total":
        edit, args = _change_total, ()
    elif kind == "shared":
        edit, args = _use_shared_strings, (parts,)
    elif kind in {"formula", "uncached"}:
        edit, args = _put_formula, (kind == "formula",)
    else:
        return
    name = "xl/worksheets/sheet1.xml"
    sheet = ET.fromstring(parts[name])
    edit(sheet, *args)
    parts[name] = ET.tostring(sheet)


def altered(payload, kind):
    with zipfile.ZipFile(io.BytesIO(payload)) as z:
        parts = {i.filename: z.read(i.filename) for i in z.infolist()}
    if kind in {"1904", "1904-style1"}:
        _use_1904_dates(parts, explicit_style=kind == "1904-style1")
    else:
        _alter_first_sheet(parts, kind)
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        for n, v in parts.items():
            z.writestr(n, v)
    return out.getvalue()


def native_cells(issue):
    return sorted(
        v
        for v in (
            issue.get("work_cell"),
            issue.get("count_cell"),
            issue.get("amount_cell"),
        )
        if v
    )


def _wide_cases():
    return [
        ("year ISO", wide_xlsx(2024), {}),
        ("four quarters", wide_xlsx(2024, quarter_sheets=True), {}),
        ("numeric dates", wide_xlsx(2025, serial=True), {}),
        ("1904 default date style", altered(wide_xlsx(1904, serial=True), "1904"), {}),
        (
            "1904 style after default xf",
            altered(wide_xlsx(1904, serial=True), "1904-style1"),
            {},
        ),
        (
            "short year explicit",
            wide_xlsx(2024, short=True, include_year=False),
            {"year": 2024},
        ),
        (
            "adjacent ambiguous header years",
            altered(wide_xlsx(2024, short=True, include_year=False), "ambiguous-year"),
            {},
        ),
        ("uncached formula", altered(wide_xlsx(2024), "uncached"), {}),
        ("ambiguous year", wide_xlsx(2024, short=True, include_year=False), {}),
        ("blank historical day", wide_xlsx(2024, blank_day="2024-02-05"), {}),
        ("source totals", altered(wide_xlsx(2024), "bad-total"), {}),
        ("duplicate days", altered(wide_xlsx(2024), "duplicate"), {}),
        ("shared strings", altered(wide_xlsx(2024), "shared"), {}),
        ("cached formula", altered(wide_xlsx(2024), "formula"), {}),
        (
            "sheet subset",
            wide_xlsx(2024, quarter_sheets=True),
            {"sheets": ["Q3", "Q1"]},
        ),
        ("cropped tail boundary", altered(wide_xlsx(2024), "tail-boundary"), {}),
        ("split quarter cells", altered(wide_xlsx(2024), "split-quarter"), {}),
        ("year suffix FEFF", altered(wide_xlsx(2024), "suffix-space"), {}),
        (
            "manual columns",
            wide_xlsx(2024),
            {
                "sheets": ["Лист"],
                "mappings": {
                    "Лист": {
                        "work_col": 1,
                        "header_row": 19,
                        "first_day_col": 2,
                        "total_count_col": 734,
                        "total_amount_col": 735,
                    }
                },
            },
        ),
    ]


def _legacy_options(options):
    legacy_options = dict(options)
    if "mappings" in options:
        names = {
            "work_col": "workCol",
            "header_row": "headerRow",
            "first_day_col": "firstDayCol",
            "total_count_col": "totalCountCol",
            "total_amount_col": "totalAmountCol",
        }
        legacy_options["mappings"] = {
            sheet: {
                names[k]: v - 1 if v is not None else None for k, v in mapping.items()
            }
            for sheet, mapping in options["mappings"].items()
        }
    return legacy_options


def _parse_reference(page, options):
    return page.evaluate(
        """async options=>{try{const buffer=await(await fetch('/input.xlsx')).arrayBuffer();const out=parseDailyWorkbook(XLSX.read(new Uint8Array(buffer)),{...options,fileName:'fixture'});return {ok:true,reports:out.reports.map(r=>({start:r.start,end:r.end,count:r.count,amount:r.amount,rows:r.rows,totals:r.totals,issues:r.issues,hasMismatch:r.hasMismatch,explicitZero:!!r.explicitZero,sourceControlDate:r.sourceControlDate||null,coverage:r.sourceCoverage,sheetName:r.sheetName})),sheets:out.sheets};}catch(e){return {ok:false,error:e.message}}}""",
        _legacy_options(options),
    )


def _stage_workbook(binary, tmp, payload, options):
    source = Path(tmp) / "fixture.xlsx"
    source.write_bytes(payload)
    return subprocess.run(
        [
            binary,
            str(source),
            str(Path(tmp) / "stage"),
            "wide",
            json.dumps(options),
        ],
        check=False,
        text=True,
        capture_output=True,
    )


def _check_amounts_and_source(name, records, r, expected):
    rows = [
        {k: x[k] for k in ["organization", "work", "count", "amount"]}
        for x in report_records(records, r["id"], "row")
    ]
    assert (
        r["start"],
        r["end"],
        r["count"],
        r["amount"],
        r["has_mismatch"],
        rows,
    ) == (
        expected["start"],
        expected["end"],
        expected["count"],
        expected["amount"],
        expected["hasMismatch"],
        expected["rows"],
    ), (name, r["start"], "financial mismatch")
    prov = report_records(records, r["id"], "provenance")[0]
    assert (
        prov["explicit_zero"],
        prov["coverage"],
        prov["source_control_date"],
        prov["sheet_name"],
    ) == (
        expected["explicitZero"],
        expected["coverage"],
        expected["sourceControlDate"],
        expected["sheetName"],
    ), (name, "provenance", prov, expected)


def _check_totals_and_issues(name, records, r, expected):
    totals = [
        (
            t["kind"],
            t["organization"],
            t["source_row"],
            t["count"],
            t["amount"],
        )
        for t in report_records(records, r["id"], "total")
    ]
    wanted = [
        (t["type"], t.get("name"), t["row"], t["count"], t["amount"])
        for t in expected["totals"]
    ]
    assert totals == wanted, (name, "controls", totals, wanted)
    actual = [
        (i["kind"], i["source_row"], i["organization"], native_cells(i))
        for i in report_records(records, r["id"], "issue")
    ]
    wanted = [
        (i["type"], i["row"], i.get("organization"), sorted(i["cells"]))
        for i in expected["issues"]
    ]
    assert actual == wanted, (
        name,
        r["start"],
        "diagnostics",
        actual,
        wanted,
    )


def _check_source_issues(name, records, sheets):
    source_issues = [x["data"] for x in records if x["record"] == "sourceIssue"]
    for sheet in sheets:
        # Sheet-wide diagnostics omit the date key when they apply to no single day.
        actual = [
            (
                i["kind"],
                i.get("date"),
                i["source_row"],
                i["organization"],
                native_cells(i),
            )
            for i in source_issues
            if i["sheet"] == sheet["name"]
        ]
        expected = [
            (
                i["type"],
                i.get("date"),
                i["row"],
                i.get("organization"),
                sorted(i["cells"]),
            )
            for i in sheet["issues"]
        ]
        assert actual == expected, (
            name,
            "source diagnostics",
            actual,
            expected,
        )


def _compare_reports(name, result, old):
    assert result.returncode == 0, (name, result.stderr)
    records = [json.loads(line) for line in result.stdout.split("\n") if line]
    reports = [r["data"] for r in records if r["record"] == "report"]
    assert len(reports) == len(old["reports"]), (
        name,
        len(reports),
        len(old["reports"]),
    )
    for r, expected in zip(reports, old["reports"], strict=True):
        _check_amounts_and_source(name, records, r, expected)
        _check_totals_and_issues(name, records, r, expected)
    _check_source_issues(name, records, old["sheets"])
    print(
        "PASS",
        name,
        len(reports),
        "days; rows, quantities, sums, controls, provenance and diagnostics",
    )


def run():
    p = argparse.ArgumentParser()
    p.add_argument("--binary", required=True)
    p.add_argument("--case")
    a = p.parse_args()
    cases = _wide_cases()
    with tempfile.TemporaryDirectory() as tmp, sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path="/usr/bin/chromium", headless=True)
        page = browser.new_page()
        page.route(
            "https://wide-reference.test/",
            lambda r: r.fulfill(
                content_type="text/html", body=browser_source(ROOT / "index.html")
            ),
        )
        page.goto("https://wide-reference.test/")
        page.wait_for_function("state.db!==null")
        payload = b""
        page.route(
            "https://wide-reference.test/input.xlsx",
            lambda r: r.fulfill(body=payload, content_type="application/octet-stream"),
        )
        for name, payload, options in cases:
            if a.case and a.case not in name:
                continue
            old = _parse_reference(page, options)
            result = _stage_workbook(a.binary, tmp, payload, options)
            if not old["ok"]:
                assert result.returncode != 0, (
                    name,
                    "native accepted invalid book",
                    old,
                )
                print("PASS", name, "both reject")
                continue
            _compare_reports(name, result, old)
        browser.close()


if __name__ == "__main__":
    run()
