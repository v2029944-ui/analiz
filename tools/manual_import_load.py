"""Offline XLSX fixture for manual daily import. No application paths or settings."""
import argparse
import hashlib
import json
import shutil
import sys
import time
import traceback
import zipfile
from pathlib import Path
from xml.parsers import expat
from xml.sax.saxutils import escape

SHEET = "xl/worksheets/sheet1.xml"
NS = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
PKG = "http://schemas.openxmlformats.org/package/2006/relationships"
META = {
    "[Content_Types].xml": '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
    '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
    '<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>'
    '<Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>',
    "_rels/.rels": f'<Relationships xmlns="{PKG}"><Relationship Id="r1" Type="{REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>',
    "xl/workbook.xml": f'<workbook xmlns="{NS}" xmlns:r="{REL}"><sheets><sheet name="Data" sheetId="1" r:id="r1"/></sheets></workbook>',
    "xl/_rels/workbook.xml.rels": f'<Relationships xmlns="{PKG}"><Relationship Id="r1" Type="{REL}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>',
}


def column(n):
    label = ""
    while n:
        n, d = divmod(n - 1, 26)
        label = chr(65 + d) + label
    return label


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def info(name):
    spec = zipfile.ZipInfo(name, (2020, 1, 1, 0, 0, 0))
    spec.compress_type = zipfile.ZIP_DEFLATED
    return spec


def generate(path, rows, dense, delta, orgs, width=10000, seconds=120, budget=160 << 20):
    """Stream one private workbook, then inspect the resulting bytes independently."""
    require(0 < rows <= 30000 and rows % 4 == 0 and len(orgs) == 4, "four equal sections")
    require(width in (2048, 2049, 3000, 10000, 10001), "unsupported fixture width")
    require(0 <= delta <= 100, "delta")
    started = time.monotonic()
    cells = rows * (width if dense else 6)
    require(cells * 16 <= budget, "sheet exceeds generation budget even at 16 bytes per cell")
    require(shutil.disk_usage(path.parent).free > budget + (512 << 20), "disk reserve")
    labels = [""] + [column(i) for i in range(1, width + 1)]
    fields = (2049, 2500 if width == 3000 else 5000, width) if width > 2049 else (1, 2, width)
    checks = {1, min(2048, width), min(2049, width), *fields}
    section = rows // 4
    created = False
    try:
        with path.open("xb") as dest:
            created = True
            with zipfile.ZipFile(dest, "w", allowZip64=True) as z:
                for name, xml in META.items():
                    z.writestr(info(name), xml.encode())
                with z.open(info(SHEET), "w", force_zip64=(cells * 80 > zipfile.ZIP64_LIMIT)) as stream:
                    written = 0

                    def emit(chunk):
                        nonlocal written
                        require(time.monotonic() - started <= seconds, "generation timeout")
                        require(written + len(chunk) <= budget, "sheet byte budget")
                        written += len(chunk)
                        stream.write(chunk)

                    def row(r, columns):
                        line = [f'<row r="{r}">']
                        for c, value in columns:
                            addr = labels[c] + str(r)
                            if isinstance(value, int):
                                line.append(f'<c r="{addr}"><v>{value}</v></c>')
                            else:
                                line.append(f'<c r="{addr}" t="inlineStr"><is><t>{escape(value)}</t></is></c>')
                        line.append("</row>")
                        emit("".join(line).encode())

                    emit(f'<worksheet xmlns="{NS}"><sheetData>'.encode())
                    row(1, zip(fields, ("Работа", "Количество", "Сумма")))
                    for g, org in enumerate(orgs):
                        row(2 + g * (section + 1), zip(fields, (org, section, 2 * section + (delta if g == 3 else 0))))
                        for k in range(1, section + 1):
                            i = g * section + k
                            selected = {fields[0]: f"Вид {k}, м", fields[1]: 1,
                                        fields[2]: 2 + (delta if i == rows else 0)}
                            cols = range(1, width + 1) if dense else sorted(checks | {1 + (i - 1) % width})
                            row(i + 2 + g, ((c, selected.get(c, i * 10001 + c)) for c in cols))
                    emit(b"</sheetData></worksheet>")
        return inspect(path, rows, dense, delta, orgs, width, started + seconds)
    except BaseException:
        if created:
            path.unlink(missing_ok=True)
        raise


def inspect(path, rows, dense, delta, orgs, width, deadline):
    # Count physical cell references, including all gaps and section boundaries.
    # No use of the worksheet dimension or calculation based on ZIP metadata.
    parser = expat.ParserCreate()
    state = {"row": 0, "cells": 0, "facts": 0, "qty": 0, "amount": 0}
    seen = set()
    marks = {}
    row = {}
    buf = []
    field = (2049, 2500, 3000) if width == 3000 else ((2049, 5000, width) if width > 2049 else (1, 2, width))

    def start(tag, attrs):
        if tag == "row":
            state["row"] += 1
            require(int(attrs["r"]) == state["row"], "row order")
            row.clear()
        if tag == "c":
            ref = attrs["r"]
            col = 0
            for ch in ref:
                if not "A" <= ch <= "Z":
                    break
                col = col * 26 + ord(ch) - 64
            require(ref == column(col) + str(state["row"]) and 1 <= col <= width and col not in row, "address")
            state["column"] = col
            buf.clear()

    def end(tag):
        if tag == "c":
            value = "".join(buf)
            require(value.strip(), "empty cell")
            row[state["column"]] = value
            state["cells"] += 1
        if tag != "row":
            return
        values = tuple(row[c] for c in field)
        r = state["row"]
        if r == 1:
            require(values == ("Работа", "Количество", "Сумма") and len(row) == 3, "labels")
            return
        g, pos = divmod(r - 2, rows // 4 + 1)
        if pos == 0:
            require(values == (orgs[g], str(rows // 4), str(rows // 2 + delta * (g == 3))) and len(row) == 3, "section")
            return
        i = r - 2 - g
        require(values == (f"Вид {pos}, м", "1", str(2 + delta * (i == rows))), "selected fields")
        if dense:
            require(len(row) == width, "missing dense cell")
        else:
            require(set(row) == {1, min(width, 2048), min(width, 2049), *field, (i - 1) % width + 1}, "sparse layout")
        for c, value in row.items():
            if c not in field:
                require(int(value) == i * 10001 + c, "control value")
        if i == rows:
            marks.update({column(c) + str(r): row[c] for c in sorted(set(field) | {min(width, 2048)})})
        seen.update(row)
        state["facts"] += 1
        state["qty"] += int(values[1])
        state["amount"] += int(values[2])

    parser.StartElementHandler = start
    parser.EndElementHandler = end
    parser.CharacterDataHandler = buf.append
    archive = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 18), b""):
            archive.update(chunk)
    unzipped = sheet = 0
    with zipfile.ZipFile(path) as z:
        for item in z.infolist():
            with z.open(item) as member:
                for chunk in iter(lambda: member.read(1 << 17), b""):
                    require(time.monotonic() <= deadline, "inspection timeout")
                    unzipped += len(chunk)
                    if item.filename == SHEET:
                        parser.Parse(chunk, False)
                        sheet += len(chunk)
    parser.Parse(b"", True)
    require(state["row"] == rows + 5 and state["facts"] == state["qty"] == rows, "wrong height")
    require(state["amount"] == rows * 2 + delta and max(seen) == width, "wrong total or width")
    data = state["cells"] - 15
    return dict(profile="dense" if dense else "sparse", rows=rows, columns=width, populatedColumns=len(seen),
                dataCells=data, serviceCells=15, density=data / (rows * width), quantity=state["qty"],
                amount=state["amount"], selected=rows * 3, last=marks, xlsx=path.stat().st_size,
                xml=sheet, uncompressed=unzipped, sha256=archive.hexdigest())


def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("output", type=Path)
    args.add_argument("--dense", action="store_true")
    args.add_argument("--rows", type=int, default=30000)
    args.add_argument("--width", type=int, choices=(2048, 2049, 3000, 10000, 10001))
    args.add_argument("--delta", type=int, default=1)
    args.add_argument("--seconds", type=int, default=120)
    args.add_argument("--budget-mib", type=int, default=160)
    a = args.parse_args()
    print(json.dumps(generate(a.output, a.rows, a.dense, a.delta, ["СМУ16", "АВТО", "ТРАК", "ЦЕНТР"],
                              width=a.width or (3000 if a.dense else 10000), seconds=a.seconds, budget=a.budget_mib << 20), ensure_ascii=False))


if __name__ == "__main__":
    try:
        main()
    except Exception:
        traceback.print_exc()
        sys.exit(1)
