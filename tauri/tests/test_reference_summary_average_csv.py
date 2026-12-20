"""Check a D-022 summary export against independently supplied expectations.

Call check_summary_csv(path, expected) on a newly exported file. Discovery runs
only synthetic checks of the reader. No desktop, database or Rust is invoked.
"""

import codecs
import csv
import io
import math
import re
import unittest
from dataclasses import dataclass, replace
from decimal import Decimal
from pathlib import Path

PAIRED = "Среднее по заполненным строкам"
KNOWN = "Известная сумма / всё количество"
COMPARISON = ("Показатель", "Было", "Стало", "Изменение", "Изменение, %")
SECTION = ("Сравнение по доступным отчётам · все работы",)
OBSERVED = (
    "Наблюдаемые итоги анализируемого интервала",
    "Все выбранные подразделения",
    "Доли от суммы заполненных ячеек",
)
NUMBER = re.compile(r"-?(?:0|[1-9][0-9]*)(?:,[0-9]+)?(?:e[+-][0-9]+)?")
Value = int | float | Decimal | None
Change = tuple[Value, Value, Value, Value]


@dataclass(frozen=True)
class Division:
    name: str
    amount: Value
    count: Value
    share: Value
    average: Value
    state: str
    delta: Value


@dataclass(frozen=True)
class Expected:
    # All service rows before SECTION, in export order. Use the selected
    # scope and coverage fixture, never metadata copied from the file under test.
    context: tuple[tuple[str, ...], ...]
    amount: Change
    count: Change
    paired: Change
    known: Value
    divisions: tuple[Division, ...]
    total_share: Value
    total_state: str
    metric: str = "Сумма"


def _require(condition, field):
    if not condition:
        raise AssertionError(field)


def _number(text, expected, field):
    if expected is None:
        _require(text == "", field + " must be empty")
        return
    _require(NUMBER.fullmatch(text), field + " numeric syntax")
    try:
        value = Decimal(text.replace(",", "."))
    except ArithmeticError as error:
        raise AssertionError(field + " range") from error
    # Keep missing, true zero and underflow distinct. The writer serializes f64,
    # not the rounded screen values. Allow only floating-point noise.
    binary = float(value)
    _require(math.isfinite(binary) and (value == 0 or binary != 0), field + " range")
    target = Decimal(str(expected))
    _require(
        abs(value - target) <= abs(target) * Decimal("1e-14"),
        field + " value",
    )


def _records(raw):
    _require(raw.startswith(codecs.BOM_UTF8), "UTF-8 BOM")
    try:
        text = raw.decode("utf-8-sig", errors="strict")
        rows = list(csv.reader(io.StringIO(text, newline=""), delimiter=";", strict=True))
    except (UnicodeError, csv.Error) as error:
        raise AssertionError("UTF-8 or CSV syntax") from error
    # Round-trip *parsed records*, including an actual empty record. This
    # distinguishes missing quotes, LF-only records and a quoted empty field.
    output = io.StringIO(newline="")
    csv.writer(output, delimiter=";", quoting=csv.QUOTE_ALL, lineterminator="\r\n").writerows(rows)
    _require(output.getvalue() == text, "quotes or CRLF")
    return [tuple(row) for row in rows]


def _safe_text(text):
    first = re.sub(
        r"^[\x00-\x20\xa0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000\ufeff]+",
        "",
        text,
    )
    return "'" + text if first.startswith(("=", "+", "-", "@")) else text


def check_summary_bytes(raw: bytes, expected: Expected):
    """Validate every position against the selected case, returning decoded records."""
    rows = _records(raw)
    _require(expected.metric in ("Сумма", "Количество"), "metric")
    _require(expected.context and expected.divisions, "empty fixture")
    n = len(expected.context)
    _require(tuple(rows[:n]) == expected.context, "scope or service rows")
    _require(rows[n:n + 2] == [SECTION, COMPARISON], "comparison headers")
    start = n + 2
    changes = (
        ("Сумма", expected.amount),
        ("Количество", expected.count),
        (PAIRED, expected.paired),
        (KNOWN, (None, expected.known, None, None)),
    )
    for i, (label, values) in enumerate(changes):
        field = f"comparison {i + 1}"
        _require(start + i < len(rows), field + " missing")
        row = rows[start + i]
        _require(len(row) == 5 and row[0] == label, field + " position or width")
        for name, cell, value in zip(COMPARISON[1:], row[1:], values, strict=True):
            _number(cell, value, f"{field} {name}")

    header = (
        "Подразделение", "Сумма", "Количество", "Доля суммы, %",
        PAIRED, "Состояние", "Изменение · " + expected.metric,
    )
    pos = start + 4
    _require(rows[pos:pos + 3] == [(), OBSERVED, header], "separator or division headers")
    data = rows[pos + 3:]
    _require(len(data) == len(expected.divisions) + 1, "division count or trailing rows")
    delta = expected.amount[2] if expected.metric == "Сумма" else expected.count[2]
    total = Division(
        "Итого", expected.amount[1], expected.count[1], expected.total_share,
        expected.paired[1], expected.total_state, delta,
    )
    for i, (row, item) in enumerate(zip(data, (*expected.divisions, total), strict=True)):
        field = "footer" if i == len(expected.divisions) else f"division {i + 1}"
        _require(len(row) == len(header), field + " width")
        _require(row[0] == _safe_text(item.name), field + " name or order")
        _require(row[5] == item.state, field + " basis")
        for col, value in ((1, item.amount), (2, item.count), (3, item.share),
                           (4, item.average), (6, item.delta)):
            _number(row[col], value, f"{field} {header[col]}")
    return rows


def check_summary_csv(path: Path, expected: Expected):
    """Read original bytes before any spreadsheet or newline normalization."""
    return check_summary_bytes(Path(path).read_bytes(), expected)


# Synthetic controls for the validator. The state wording is fixture-specific.
_CONTEXT = (
    ("Сводка доступных данных", "2024-01-02", "2024-01-02"),
    ("База сравнения", "2024-01-01", "2024-01-01"),
    ("Тип исходных отчётов", "day"),
    ("Данные", "Общий итог"),
    ("Ревизия", "7"),
    ("Область работ", "Все работы"),
    ("Выбранные подразделения", "Север"),
)
_PARTIAL = "частичные данные, есть строки без суммы"
_BASIS = "По заполненным строкам"
_K20 = Expected(
    _CONTEXT, (16, 20, 4, 25), (2, 4, 2, 100), (8, 10, 2, 25), 5,
    (Division("Север", 20, 4, 100, 10, _PARTIAL, 4),), 100, _BASIS,
)


def _sample(comparisons, divisions, *, context=_CONTEXT, metric="Сумма"):
    """Serialize literal test rows only. No aggregation or product calls."""
    out = io.StringIO(newline="")
    writer = csv.writer(out, delimiter=";", quoting=csv.QUOTE_ALL, lineterminator="\r\n")
    writer.writerows(context)
    writer.writerow(SECTION)
    writer.writerow(COMPARISON)
    writer.writerows(comparisons)
    writer.writerow([])
    writer.writerow(OBSERVED)
    writer.writerow(("Подразделение", "Сумма", "Количество", "Доля суммы, %",
                     "Среднее по заполненным строкам", "Состояние", "Изменение · " + metric))
    writer.writerows(divisions)
    return out.getvalue().encode("utf-8-sig")


_CONTROL = _sample(
    [("Сумма", 16, 20, 4, 25), ("Количество", 2, 4, 2, 100),
     ("Среднее по заполненным строкам", 8, "10,00", 2, 25),
     ("Известная сумма / всё количество", "", "5,0", "", "")],
    [("Север", 20, 4, 100, 10, _PARTIAL, 4), ("Итого", 20, 4, 100, 10, _BASIS, 4)],
)


class SummaryCsvReaderTests(unittest.TestCase):
    def test_k20(self):
        check_summary_bytes(_CONTROL, _K20)

    def reject(self, old, new, reason):
        self.assertEqual(_CONTROL.count(old.encode()), 1)
        with self.assertRaisesRegex(AssertionError, reason):
            check_summary_bytes(_CONTROL.replace(old.encode(), new.encode()), _K20)

    def test_wrong_paired_footer(self):
        self.reject('"Итого";"20";"4";"100";"10"', '"Итого";"20";"4";"100";"5"',
                    "footer Среднее по заполненным строкам value")

    def test_percent_on_known_ratio(self):
        self.reject('"5,0";"";""', '"5,0";"";"25"', "comparison 4 Изменение, % must be empty")

    def test_missing_fourth_record(self):
        self.reject(f'"{KNOWN}";"";"5,0";"";""\r\n', "", "comparison 4 position")

    def test_positions_and_scope(self):
        for old, new, reason in (
            ('"Ревизия";"7"', '"Ревизия";"8"', "scope"),
            ('"Было";"Стало"', '"Стало";"Было"', "comparison headers"),
            ('"Количество";"Доля суммы, %"', '"Доля суммы, %";"Количество"', "division headers"),
            ('"Доля суммы, %";"' + PAIRED + '"', '"Доля суммы, %";"Сумма / количество"', "division headers"),
            ('"10,00";"2";"25"', '"10,00";"25";"2"', "comparison 3 Изменение value"),
            ('"";"5,0"', '"8";"5,0"', "comparison 4 Было must be empty"),
            ('"5,0";"";""', '"5,0";"2";""', "comparison 4 Изменение must be empty"),
            ('\r\n\r\n', '\r\n""\r\n', "separator"),
            ('"Итого"', '"Другой"', "footer name"),
            ('"Север";"20"', '"Юг";"20"', "division 1 name"),
            ('"По заполненным строкам";"4"', '"По заполненным строкам";"2"', "footer Изменение"),
            ('"По заполненным строкам";"4"', '"По заполненным строкам";"4";""', "footer width"),
        ):
            with self.subTest(old=old, new=new):
                self.reject(old, new, reason)

    def test_file_encoding_and_shape(self):
        for label, raw in (
            ("missing BOM", _CONTROL[3:]), ("second BOM", codecs.BOM_UTF8 + _CONTROL),
            ("bad UTF-8", _CONTROL[:3] + b"\xff" + _CONTROL[4:]),
            ("LF", _CONTROL.replace(b"\r\n", b"\n")), ("cut", _CONTROL[:-2]),
            ("delimiter", _CONTROL.replace(b";", b",")), ("extra", _CONTROL + b"\r\n"),
            ("unquoted", _CONTROL.replace(b'"10,00"', b"10,00")),
            ("unclosed", _CONTROL[:-3] + b"\r\n"),
        ):
            with self.subTest(label=label), self.assertRaises(AssertionError):
                check_summary_bytes(raw, _K20)

    def test_number_syntax_and_missing(self):
        for bad in ("", "0", "10.00", "10%", "10 руб.", "+10", " 10", "1 0",
                    "=10", "NaN", "inf", "-Infinity", "1e+999", "1e-999", "１０"):
            with self.subTest(bad=bad):
                self.reject('"10,00"', f'"{bad}"', "comparison 3 Стало")
        self.reject('"";"5,0"', '"0";"5,0"', "comparison 4 Было must be empty")

    def test_k24_count_delta_and_only_sum_extra(self):
        # In the second case 20/2 is paired, but another 4 has no quantity.
        for count, average, delta, growth, known, metric, last in (
            (4, 12, 4, 50, 6, "Количество", 2),
            (2, 10, 2, 25, 12, "Сумма", 8),
        ):
            state = _PARTIAL if count == 4 else "частичные данные, есть строки без количества"
            expected = Expected(
                _CONTEXT, (16, 24, 8, 50), (2, count, count - 2, (count - 2) * 50),
                (8, average, delta, growth), known,
                (Division("Север", 24, count, 100, average, state, last),), 100, _BASIS, metric,
            )
            raw = _sample(
                [("Сумма", 16, 24, 8, 50), ("Количество", 2, count, count - 2, (count - 2) * 50),
                 (PAIRED, 8, average, delta, growth), (KNOWN, "", known, "", "")],
                [("Север", 24, count, 100, average, state, last),
                 ("Итого", 24, count, 100, average, _BASIS, last)], metric=metric,
            )
            check_summary_bytes(raw, expected)
            if growth == 25:
                with self.assertRaisesRegex(AssertionError, "comparison 3 Изменение, %"):
                    check_summary_bytes(raw.replace(b'"2";"25"', b'"2";"50"'), expected)

    def test_source_selection_and_a_replacement(self):
        # A supplies the priced pair. B has only a quantity and no baseline.
        for value, mean, growth, revision, combined in ((20, 10, 25, "7", 5), (24, 12, 50, "8", 6)):
            for source in ("А", "Б", "Общий итог"):
                with self.subTest(source=source, revision=revision):
                    ctx = (*_CONTEXT[:3], ("Данные", source), ("Ревизия", revision), *_CONTEXT[5:])
                    if source == "Б":
                        amount = pair = (None, None, None, None)
                        count = (None, 2, None, None)
                        known = share = None
                    else:
                        amount = (16, value, value - 16, growth)
                        count = (2, 2, 0, 0) if source == "А" else (2, 4, 2, 100)
                        pair = (8, mean, mean - 8, growth)
                        known = value / count[1]
                        share = 100
                    state = "полные периоды" if source == "А" else _PARTIAL
                    basis = "" if source == "Б" else _BASIS
                    group = Division("Север", amount[1], count[1], share, pair[1], state, amount[2])
                    expected = Expected(ctx, amount, count, pair, known, (group,), share, basis)
                    changes = [
                        ("Сумма", *amount), ("Количество", *count), (PAIRED, *pair),
                        (KNOWN, "", {"А": mean, "Б": None, "Общий итог": combined}[source], "", ""),
                    ]
                    rows = [
                        (name, amount[1], count[1], share, pair[1], note, amount[2])
                        for name, note in (("Север", state), ("Итого", basis))
                    ]
                    raw = _sample(changes, rows, context=ctx)
                    check_summary_bytes(raw, expected)
                    for field in ("Данные", "Ревизия", "База сравнения", "Область работ"):
                        other = tuple((field, "чужая область") if x[0] == field else x for x in ctx)
                        with self.assertRaisesRegex(AssertionError, "scope"):
                            check_summary_bytes(raw, replace(expected, context=other))

    def test_d014_zero_quantity_is_present(self):
        # (10, 100), (5, NULL), (0, 60): the last amount belongs to both sums.
        ctx = _CONTEXT[:3] + (_CONTEXT[5], ("Выбранные подразделения", "A"))
        expected = Expected(
            ctx, (None, 160, None, None), (None, 15, None, None),
            (None, 160 / 10, None, None), 160 / 15,
            (Division("A", 160, 15, 100, 16, _PARTIAL, None),), 100, _BASIS,
        )
        raw = _sample(
            [("Сумма", "", 160, "", ""), ("Количество", "", 15, "", ""),
             (PAIRED, "", 16, "", ""), (KNOWN, "", "10,666666666666666", "", "")],
            [("A", 160, 15, 100, 16, _PARTIAL, ""),
             ("Итого", 160, 15, 100, 16, _BASIS, "")], context=ctx,
        )
        check_summary_bytes(raw, expected)
        with self.assertRaisesRegex(AssertionError, "comparison 4 Стало"):
            check_summary_bytes(raw.replace(b"10,666666666666666", b"10,67"), expected)

    def test_mixed_order_and_weighted_total(self):
        ctx = _CONTEXT[:-1] + (("Выбранные подразделения", "Юг, Север, Запад"),)
        state = "полные периоды"
        expected = Expected(
            ctx, (None, 35000, None, None), (None, 19, None, None),
            (None, 35000 / 15, None, None), 35000 / 19,
            (Division("Юг", 15000, 5, 300 / 7, 3000, state, None),
             Division("Север", 20000, 10, 400 / 7, 2000, state, None),
             Division("Запад", None, 4, None, None, _PARTIAL, None)), 100, _BASIS,
        )
        changes = [
            ("Сумма", "", 35000, "", ""), ("Количество", "", 19, "", ""),
            (PAIRED, "", "2333,3333333333335", "", ""),
            (KNOWN, "", "1842,1052631578948", "", ""),
        ]
        rows = [
            ("Юг", 15000, 5, "42,857142857142854", 3000, state, ""),
            ("Север", 20000, 10, "57,142857142857146", 2000, state, ""),
            ("Запад", "", 4, "", "", _PARTIAL, ""),
            ("Итого", 35000, 19, 100, "2333,3333333333335", _BASIS, ""),
        ]
        check_summary_bytes(_sample(changes, rows, context=ctx), expected)
        rows[0], rows[1] = rows[1], rows[0]
        with self.assertRaisesRegex(AssertionError, "division 1 name or order"):
            check_summary_bytes(_sample(changes, rows, context=ctx), expected)

    def test_empty_zero_nonpositive_and_incompatible_units(self):
        for amount, count, average, share, state in (
            (None, 2, None, None, _PARTIAL),
            (0, 2, 0, None, "полные периоды"),
            (7, 0, None, 100, "полные периоды"),
            (7, -2, None, 100, "полные периоды"),
            (24, 4, None, 100, "несовместимые единицы"),
        ):
            with self.subTest(amount=amount, count=count):
                expected = Expected(
                    _CONTEXT, (None, amount, None, None), (None, count, None, None),
                    (None, average, None, None), average,
                    (Division("Север", amount, count, share, average, state, None),),
                    share, "",
                )
                changes = [
                    ("Сумма", "", amount, "", ""), ("Количество", "", count, "", ""),
                    (PAIRED, "", average, "", ""), (KNOWN, "", average, "", ""),
                ]
                rows = [
                    ("Север", amount, count, share, average, state, ""),
                    ("Итого", amount, count, share, average, "", ""),
                ]
                check_summary_bytes(_sample(changes, rows), expected)
                changes[2] = (PAIRED, "", 0 if average is None else "", "", "")
                with self.assertRaisesRegex(AssertionError, "comparison 3 Стало"):
                    check_summary_bytes(_sample(changes, rows), expected)

    def test_zero_base_and_formula_protection(self):
        name = ' =x;"y"'
        ctx = _CONTEXT[:-1] + (("Выбранные подразделения", "'" + name),)
        expected = replace(
            _K20, context=ctx, amount=(0, 20, 20, None), paired=(0, 10, 10, None),
            divisions=(replace(_K20.divisions[0], name=name, delta=20),),
        )
        changes = [
            ("Сумма", 0, 20, 20, ""), ("Количество", 2, 4, 2, 100),
            (PAIRED, 0, 10, 10, ""), (KNOWN, "", 5, "", ""),
        ]
        rows = [("'" + name, 20, 4, 100, 10, _PARTIAL, 20),
                ("Итого", 20, 4, 100, 10, _BASIS, 20)]
        check_summary_bytes(_sample(changes, rows, context=ctx), expected)
        with self.assertRaisesRegex(AssertionError, "division 1 name"):
            unsafe = [(name, *rows[0][1:]), rows[1]]
            check_summary_bytes(_sample(changes, unsafe, context=ctx), expected)
        changes[2] = (PAIRED, 0, 10, 10, 100)
        with self.assertRaisesRegex(AssertionError, "comparison 3 Изменение, %"):
            check_summary_bytes(_sample(changes, rows, context=ctx), expected)


if __name__ == "__main__":
    unittest.main()
