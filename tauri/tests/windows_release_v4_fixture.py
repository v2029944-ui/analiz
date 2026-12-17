"""Operate only on the app-created v4 under the already checked disposable profile."""

import argparse
import hashlib
import json
import os
import sqlite3
from contextlib import closing
from pathlib import Path

REPORT_ID = "f32-windows-upgrade-synthetic-day"
WORK = "Синтетическая работа проверки Windows"
ORG = "СМУ16"
REPORT = {
    "id": REPORT_ID,
    "type": "day",
    "start": "2024-01-06",
    "end": "2024-01-06",
    "rows": [
        {"organization": ORG, "work": WORK, "count": 10, "amount": 100},
        {"organization": ORG, "work": "Неизвестная сумма", "count": 5, "amount": None},
        {"organization": ORG, "work": "Подтверждённый ноль", "count": 0, "amount": 0},
    ],
}
SETTINGS = {
    "orgNames": [ORG, "Синтетический сектор", "ТРАК", "ЦЕНТР"],
    "groups": [
        {
            "id": "f32-windows-upgrade-group",
            "name": "Синтетическая группа",
            "works": [WORK],
        }
    ],
    "catalog": [{"organization": ORG, "work": "Синтетическая услуга справочника"}],
}


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def checked_database(profile):
    require(
        profile.is_absolute() and profile.is_dir() and profile.resolve() == profile,
        "The fixture profile must be the canonical application directory",
    )
    db = profile / "reports.sqlite3"
    lock = profile / ".analiz-app-running.lock"
    for file in (db, lock):
        require(
            file.is_file()
            and not file.is_symlink()
            and file.resolve() == file
            and file.stat().st_nlink == 1,
            f"Unexpected fixture file: {file.name}",
        )
    require(
        not (profile / ".analiz-restore-pending.json").exists()
        and not any(profile.glob(".analiz-personal-*.sqlite3")),
        "A restore or personal activation is present",
    )
    return db


def control_state(conn):
    require(
        conn.execute("PRAGMA user_version").fetchone() == (4,),
        "Expected native SQLite v4",
    )
    require(
        conn.execute("PRAGMA journal_mode").fetchone() == ("wal",), "Expected WAL mode"
    )
    require(
        conn.execute("PRAGMA integrity_check").fetchall() == [("ok",)],
        "SQLite integrity check failed",
    )
    require(
        conn.execute("PRAGMA foreign_key_check").fetchall() == [],
        "SQLite foreign keys are invalid",
    )
    require(
        conn.execute(
            "SELECT name FROM sqlite_master WHERE type='table' AND name IN "
            "('report_data_sources','daily_report_parts')"
        ).fetchall()
        == [],
        "Unexpected activated personal format",
    )
    reports = [
        [report_id, kind, start, end, json.loads(value)]
        for report_id, kind, start, end, value in conn.execute(
            "SELECT id,report_type,period_start,period_end,json FROM reports ORDER BY id"
        )
    ]
    row = conn.execute("SELECT json FROM kv WHERE name='settings'").fetchone()
    settings = json.loads(row[0]) if row else None
    (revision,) = conn.execute(
        "SELECT revision FROM storage_revision WHERE singleton=1"
    ).fetchone()
    return {
        "schema": 4,
        "journalMode": "wal",
        "reports": reports,
        "settings": settings,
        "revision": revision,
    }


def expected(data):
    require(
        data["reports"]
        == [[REPORT_ID, REPORT["type"], REPORT["start"], REPORT["end"], REPORT]],
        "Synthetic report content differs",
    )
    require(
        data["settings"] == SETTINGS, "Synthetic settings, group, or catalog differ"
    )


def seed(db, evidence):
    with closing(sqlite3.connect(db.as_uri() + "?mode=rw", uri=True)) as conn:
        before = control_state(conn)
        require(not before["reports"], "Old app must have created an empty v4")
        main_digest = hashlib.sha256(db.read_bytes()).hexdigest()
        conn.execute("PRAGMA wal_autocheckpoint=0")
        conn.execute("BEGIN IMMEDIATE")
        conn.execute(
            "INSERT INTO reports(id,report_type,period_start,period_end,source_name,json) VALUES(?,?,?,?,?,?)",
            (
                REPORT_ID,
                REPORT["type"],
                REPORT["start"],
                REPORT["end"],
                "fixture.xlsx",
                json.dumps(REPORT, ensure_ascii=False),
            ),
        )
        for index, row in enumerate(REPORT["rows"]):
            conn.execute(
                "INSERT INTO report_rows VALUES(?,?,?,?,?,?)",
                (
                    REPORT_ID,
                    index,
                    row["organization"],
                    row["work"],
                    row["count"],
                    row["amount"],
                ),
            )
        conn.execute(
            "INSERT INTO report_row_index VALUES(?,?)", (REPORT_ID, len(REPORT["rows"]))
        )
        conn.execute(
            "INSERT INTO kv(name,json) VALUES('settings',?) "
            "ON CONFLICT(name) DO UPDATE SET json=excluded.json",
            (json.dumps(SETTINGS, ensure_ascii=False),),
        )
        conn.commit()
        data = control_state(conn)
        expected(data)
        wal = db.with_name(db.name + "-wal")
        wal_size = wal.stat().st_size
        require(
            wal_size > 32
            and hashlib.sha256(db.read_bytes()).hexdigest() == main_digest,
            "Committed fixture was not left solely in WAL",
        )
        with evidence.open("x", encoding="utf-8") as out:
            json.dump(
                {
                    "source": data,
                    "committedWalBytes": wal_size,
                    "mainSha256BeforeFixture": main_digest,
                },
                out,
                ensure_ascii=False,
                indent=2,
            )
            out.flush()
            os.fsync(out.fileno())
        # Exit after commit without closing the last connection and checkpointing.
        # The isolated process simulates committed WAL left by an interrupted session.
        os._exit(0)


def verify(db, evidence):
    prior = json.loads(evidence.read_text(encoding="utf-8"))
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as conn:
        after = control_state(conn)
        expected(after)
        require(
            after == prior["source"],
            "Candidate changed the v4 report, settings or revision",
        )
        rows = conn.execute(
            "SELECT count,amount FROM report_rows WHERE report_id=? ORDER BY row_index",
            (REPORT_ID,),
        ).fetchall()
        require(
            rows == [(10, 100), (5, None), (0, 0)],
            "Candidate changed normalized rows, NULL or zero",
        )
    print(
        json.dumps(
            {"after": after, "normalizedRows": rows, "integrity": "ok"},
            ensure_ascii=True,
        )
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("mode", choices=["seed", "verify"])
    parser.add_argument("profile", type=Path)
    parser.add_argument("evidence", type=Path)
    args = parser.parse_args()
    database = checked_database(args.profile)
    (seed if args.mode == "seed" else verify)(database, args.evidence)
