"""Exercise real desktop commands in two synthetic profiles without generation grants."""

import json
import os
import shutil
import sqlite3
import subprocess
from contextlib import closing
from pathlib import Path

import preview_webview as web


def prepare(root):
    run = subprocess.run(
        ["cargo", "test", "--locked", "--manifest-path", "tauri/storage-core/Cargo.toml",
         "--lib", "desktop_export_previous_shared_selection", "--", "--nocapture"],
        env=dict(os.environ, ANALIZ_UPGRADE_FIXTURE="shared", TMP=str(root), TEMP=str(root),
                 CARGO_PROFILE_TEST_DEBUG="0", CARGO_INCREMENTAL="0"),
        stdout=subprocess.PIPE, encoding="utf8", timeout=900, check=True,
    )
    assert "1 passed; 0 failed" in run.stdout
    return root / "analiz-upgrade-fixture/before/cache/shared-workspace.json"


def verify(page, expected):
    state = page.evaluate("sharedWorkspace.state")
    assert state["available"] and state["mode"] == "shared" and not state["pending"], state.get("error")
    data = web.api(page, "nativeSettingsBootstrap")
    assert data["reports"] == 2
    _, sources = web.parts(page)
    for index, total, neighbor in [(0, expected, 40), (1, 60, 20), (None, expected + 60, 60)]:
        scope = {} if index is None else {"source_id": sources[index]["id"]}
        request = {
            "revision": data["revision"], "data": scope, "organizations": data["org_names"],
            "base": {"from": web.DAY, "to": web.DAY},
            "current": {"from": web.NEXT, "to": web.NEXT},
        }
        result = web.api(page, "nativeDailyAnalysisSummary", request)
        assert result["base"]["available_total"]["amount"] == total, result
        assert result["current"]["available_total"]["amount"] == neighbor, result
    return data["org_names"]


def exercise(binary, exchange):
    assert not os.getenv("ANALIZ_GENERATION_PIN")
    profiles = [exchange / "author", exchange / "observer"]
    for home in profiles:
        cache = home / "shared-runtime"
        cache.mkdir(parents=True, exist_ok=False)
        shutil.copyfile(exchange / "before/cache/shared-workspace.json", cache / "shared-workspace.json")
    author, observer = profiles
    with web.sync_playwright() as driver:
        with web.launch(driver, binary, observer) as page:
            verify(page, 100)
        with web.launch(driver, binary, author) as page:
            orgs = verify(page, 100)
            token, sources = web.parts(page)
            request = {
                "source": str(web.workbook(exchange / "change.xlsx", orgs[0], [130])),
                "sourceId": sources[0]["id"], "workspaceToken": token,
                "options": {"kind": "legacy", "options": {
                    "sheet": "xl/worksheets/sheet1.xml", "kind": "day", "start": web.DAY,
                    "organizations": orgs, "periodDates": [web.DAY],
                    "mappings": [{"header_row": 1, "work_col": 1, "count_col": 2, "amount_col": 3}],
                }},
            }
            review = web.api(page, "nativePartsImportPreview", request)
            assert review["replacementCount"] == review["reportCount"] == 1
            request.update(reviewToken=review["reviewToken"], confirmation={
                "replacePart": True, "acceptOtherSource": True, "acceptQuality": True,
            })
            web.api(page, "nativePartsImportApply", request)
        for home in profiles:
            with web.launch(driver, binary, home) as page:
                verify(page, 130)
            cache = home / "shared-runtime"
            state = json.loads((cache / "shared-workspace.json").read_text("utf8"))
            assert state["highest_digest"].startswith("p9:")
            (local,) = cache.glob("shared-cache/*/local-parts-v9/reports.sqlite3")
            with closing(sqlite3.connect(local.as_uri() + "?mode=ro", uri=True)) as db:
                assert db.execute("PRAGMA integrity_check").fetchall() == [("ok",)]
                assert db.execute("SELECT count(*) FROM daily_report_part_rows").fetchone() == (4,)
    print("Desktop IPC, 2 profiles: 100+60 -> 130+60, neighbor 40+20 preserved", flush=True)
