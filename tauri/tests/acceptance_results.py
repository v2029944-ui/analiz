"""Local, read-only completeness check: python acceptance_results.py PLAN REPORT.

Supply a trusted plan fixed before the run. Both UTF-8 JSON objects have
sha, profile, mode, attempt, package_sha256 (null for source checks), checks.
Plan checks map ID to {kind, expected}: unittest lists full test IDs, automatic
and manual use exact expected observations. Report checks map ID to status,
log (UTF-8 filename beside the report), log_sha256 and either exit_codes or
confirmed_by. Non-unittest records also give observed, automatic ones give n.
Use 'context' inside expected for required conditions (e.g. actual SMB).
One attempt per report. Never infer expectations or retry approval from output.
See test_acceptance_results.py for examples. No CI or release decision is made.
"""

import argparse
import hashlib
import json
import re
import sys
from collections import Counter
from pathlib import Path


IDENTITY = {"sha", "profile", "mode", "attempt", "package_sha256"}
PASS, FAILED, UNVERIFIED = 0, 1, 2


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def label(value):
    return isinstance(value, str) and value.strip() == value and bool(value)


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, f"duplicate key: {key}")
        result[key] = value
    return result


def read_document(path):
    doc = json.loads(path.read_text(encoding="utf-8-sig"), object_pairs_hook=unique_object)
    require(isinstance(doc, dict) and doc.keys() == IDENTITY | {"checks"}, "invalid envelope")
    for key in ("profile", "mode", "attempt"):
        require(label(doc[key]), f"invalid {key}")
    for key, size in (("sha", 40), ("package_sha256", 64)):
        value = doc[key]
        if key == "package_sha256" and value is None:
            continue
        require(label(value) and re.fullmatch(f"[0-9a-f]{{{size}}}", value)
                and value != "0" * size, f"invalid {key}")
    checks = doc["checks"]
    require(isinstance(checks, dict) and all(map(label, checks)), "invalid checks")
    return doc


def check_discovery(expected, log, codes):
    """Accept only complete, ordinary Python 3.12 unittest -v blocks."""
    require(isinstance(expected, list) and expected and all(map(label, expected))
            and len(set(expected)) == len(expected), "invalid expected test IDs")
    found = Counter()
    require(log.rstrip().endswith("\nOK"), "missing final OK")
    blocks = log.rstrip().removesuffix("\nOK").split("\nOK\n")
    require(len(blocks) == len(codes), "exit code count differs from discovery blocks")
    for block in blocks:
        lines = block.splitlines()
        require(len(lines) >= 4, "incomplete unittest block")
        total = re.fullmatch(r"Ran (\d+) tests? in \d+\.\d+s", lines[-1])
        require(total and lines[-2] == "-" * 70 and lines[-3] == "", "invalid unittest summary")
        require(int(total[1]) == len(lines) - 3 > 0, "zero or inconsistent test count")
        for line in lines[:-3]:
            match = re.fullmatch(r"(\w+) \(([\w.]+)\) \.\.\. ok", line)
            require(match and match[2].endswith("." + match[1]), f"not an exact pass: {line}")
            found[match[2]] += 1
    missing = sorted(set(expected) - found.keys())
    extra = sorted(found.keys() - set(expected))
    repeated = sorted(name for name, count in found.items() if count > 1)
    require(not (missing or extra or repeated),
            f"missing={missing}, unexpected={extra}, duplicate={repeated}")


def check_record(key, rule, record, folder):
    require(isinstance(rule, dict) and rule.keys() == {"kind", "expected"}, "invalid rule")
    kind, expected = rule["kind"], rule["expected"]
    require(isinstance(record, dict), "missing record")
    if key == "02.03":
        require(kind == "excluded" and expected == "D-016"
                and record == {"status": "excluded", "decision": "D-016"}, "D-016 required")
        return "excluded D-016"
    require(kind in ("manual", "automatic", "unittest"), "invalid kind or exclusion")
    status = record.get("status")
    require(status in ("passed", "failed"), f"not completed: {status}")
    name = record.get("log")
    require(label(name) and Path(name).name == name and ":" not in name, "invalid log name")
    path = folder / name
    require(not path.is_reserved() and not path.is_symlink() and path.is_file(),
            f"missing log: {name}")
    raw = path.read_bytes()
    require(hashlib.sha256(raw).hexdigest() == record.get("log_sha256"), "wrong log digest")
    log = raw.decode("utf-8-sig").replace("\r\n", "\n")
    require(log.strip(), "empty log")
    fields = {"status", "log", "log_sha256"}
    if kind == "manual":
        fields.add("confirmed_by")
        require(label(record.get("confirmed_by")), "missing manual confirmation")
    else:
        fields.add("exit_codes")
        codes = record.get("exit_codes")
        require(isinstance(codes, list) and codes and all(type(c) is int for c in codes),
                "missing or invalid exit codes")
        if status == "passed":
            require(not any(codes), f"unsuccessful process: {codes}")
    if status == "failed":
        return "failed"
    if kind == "unittest":
        check_discovery(expected, log, codes)
    else:
        fields.add("observed")
        if kind == "automatic":
            fields.add("n")
            require(type(record.get("n")) is int and record["n"] > 0, "no executions")
        require(isinstance(expected, dict) and expected, "empty expectation")
        actual = record.get("observed")
        require(isinstance(actual, dict) and expected.keys() == actual.keys(),
                "incomplete or unexpected observations")
        # Keep boolean false distinct from numeric zero in counters.
        def canonical(value):
            return json.dumps(value, sort_keys=True, allow_nan=False)

        require(canonical(expected.get("context")) == canonical(actual.get("context")),
                "wrong execution context")
        if canonical(expected) != canonical(actual):
            return "failed"
    require(record.keys() == fields, "unexpected or missing fields")
    return f"passed ({kind})"


def verify(plan_path, report_path):
    try:
        plan = read_document(plan_path)
        report = read_document(report_path)
        rules, records = plan["checks"], report["checks"]
        require(rules.keys() - {"02.03"}, "empty mandatory plan")
        for key in sorted(IDENTITY):
            require(plan[key] == report[key], f"wrong {key}")
    except (OSError, ValueError, RecursionError) as error:
        print(f"UNVERIFIED {plan_path} / {report_path}: {error}")
        return UNVERIFIED

    result = PASS
    for key in sorted(rules.keys() | records.keys()):
        record = records.get(key)
        name = record.get("log") if isinstance(record, dict) else None
        where = f"{report_path} / {name or key}"
        try:
            require(key in rules, "unexpected ID")
            outcome = check_record(key, rules[key], record, report_path.parent)
        except (OSError, ValueError, RecursionError) as error:
            print(f"UNVERIFIED {key}: {error} [{where}]")
            if result != FAILED:
                result = UNVERIFIED
        else:
            if outcome == "failed":
                print(f"FAILED {key}: reported failure or observation mismatch [{where}]")
                result = FAILED
            else:
                print(f"{key}: {outcome} [{where}]")
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("plan", type=Path)
    parser.add_argument("report", type=Path)
    args = parser.parse_args()
    sys.exit(verify(args.plan, args.report))
