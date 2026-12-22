"""Exercise Preview 2.x with native IPC, disposable SQLite and synthetic books."""

import argparse
import json
import os
import socket
import subprocess
import tempfile
import time
import urllib.request
from contextlib import contextmanager
from pathlib import Path

from playwright.sync_api import sync_playwright
import preview_k20
from reference_f32_smb import workbook
from windows_smoke import api, wait_for_app_state, wait_for_text, wait_for_webview_page

DAY = "2024-01-06"
NEXT = "2024-01-07"
CONFIG = Path(__file__).resolve().parents[1] / "src-tauri/tauri.preview.conf.json"


def connection(pw, port, process):
    address = f"http://127.0.0.1:{port}"
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    deadline = time.monotonic() + 60
    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError(f"Preview exited with {process.returncode}")
        try:
            with opener.open(address + "/json/list", timeout=1) as response:
                if any(
                    "tauri.localhost" in x.get("url", "") for x in json.load(response)
                ):
                    return pw.chromium.connect_over_cdp(address)
        except OSError:
            pass
        time.sleep(0.2)
    raise TimeoutError("No isolated WebView2 endpoint")


@contextmanager
def launch(pw, binary, root):
    with socket.socket() as local:
        local.bind(("127.0.0.1", 0))
        port = local.getsockname()[1]
    env = dict(
        os.environ,
        ANALIZ_SMOKE_DATA_ROOT=str(root),
        ANALIZ_SMOKE_CDP_PORT=str(port),
        WEBVIEW2_USER_DATA_FOLDER=tempfile.mkdtemp(dir=root),
    )
    env.pop("ANALIZ_SMOKE_PERSONAL_V2", None)
    env.pop("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", None)
    process = subprocess.Popen([binary], cwd=binary.parent, env=env)
    try:
        browser = connection(pw, port, process)
        page = wait_for_webview_page(browser)
        errors = []
        page.on("pageerror", lambda error: errors.append(str(error)))
        wait_for_app_state(
            page, "window.appReady && window.sharedWorkspace?.state", "Preview"
        )
        page.evaluate("window.appReady")
        state = page.evaluate("sharedWorkspace.state")
        database = Path(state["personal_database_path"]).resolve()
        assert state["parts_only"] and database.samefile(root / "reports.sqlite3"), (
            state
        )
        assert page.evaluate("window.__TAURI__.core.invoke('updater_configured')") is False
        # The deliberately unkeyed diagnostic build still has a usable manual control.
        # A delayed status must also work under the installed page's strict CSP.
        wait_for_app_state(
            page,
            "document.getElementById('checkAppUpdate') && "
            "document.getElementById('appUpdateStatus')?.textContent.includes('Preview')",
            "Preview manual control",
        )
        page.locator("#checkAppUpdate").evaluate("button => button.click()")
        wait_for_text(page, "#appUpdateStatus", "не настроено")
        assert page.locator("#installAppUpdate").evaluate("button => button.hidden")
        assert (
            page.evaluate("window.__TAURI__.app.getVersion()")
            == json.loads(CONFIG.read_text(encoding="utf-8"))["version"]
        )
        yield page
        assert not errors, errors
        browser.close()
    finally:
        if process.poll() is None:
            process.terminate()
        process.wait(timeout=20)


def parts(page):
    token = page.evaluate("sharedWorkspace.state.workspace_token")
    sources = api(page, "nativePartsImportSources", token)
    assert len(sources) == 2 and sources[0]["id"] != sources[1]["id"]
    return token, sources


def save(page, temp, index, amounts):
    orgs = api(page, "nativeSettingsBootstrap")["org_names"]
    file = workbook(temp / f"book-{index}.xlsx", orgs[0], amounts)
    import_book(page, file, orgs, index, [DAY, NEXT])


def import_book(page, file, orgs, index, dates, *, accept_quality=False):
    token, sources = parts(page)
    mappings = [
        {"header_row": 1, "work_col": i, "count_col": i + 1, "amount_col": i + 2}
        for i in range(1, 3 * len(dates), 3)
    ]
    options = {
        "sheet": "xl/worksheets/sheet1.xml",
        "kind": "day",
        "start": dates[0],
        "organizations": orgs,
        "periodDates": dates,
        "mappings": mappings,
    }
    request = {
        "source": str(file),
        "sourceId": sources[index]["id"],
        "workspaceToken": token,
        "options": {"kind": "legacy", "options": options},
    }
    review = api(page, "nativePartsImportPreview", request)
    assert review["reportCount"] == len(dates) and review["replacementCount"] == 0, review
    request["reviewToken"] = review["reviewToken"]
    request["confirmation"] = {
        "replacePart": False,
        "acceptOtherSource": True,
        "acceptQuality": accept_quality,
    }
    api(page, "nativePartsImportApply", request)


def check(page):
    state = api(page, "nativeSettingsBootstrap")
    assert state["reports"] == 2, state
    _, sources = parts(page)
    for scope, previous, amount, count in (
        ({"source_id": sources[0]["id"]}, 30, 130, 1),
        ({"source_id": sources[1]["id"]}, 20, 60, 1),
        ({}, 50, 190, 2),
    ):
        request = {
            "revision": state["revision"],
            "data": scope,
            "organizations": state["org_names"],
            "base": {"from": DAY, "to": DAY},
            "current": {"from": NEXT, "to": NEXT},
        }
        summary = api(page, "nativeDailyAnalysisSummary", request)
        for span, expected in (("base", previous), ("current", amount)):
            total = summary[span]["available_total"]
            assert (total["amount"], total["count"]) == (expected, count), total
        key = "work:Монтаж, м"
        trends = {
            "revision": state["revision"],
            "data": scope,
            "organizations": state["org_names"],
            "range": {"from": DAY, "to": NEXT},
            "grouping": "day",
            "target": {"kind": "works", "keys": [key]},
        }
        result = api(page, "nativeDailyAnalysisTrends", {"request": trends})
        assert result["kind"] == "works", result
        (line,) = result["timelines"]
        assert line["key"] == key, line
        points = [point["available_total"] for point in line["points"]]
        assert [(p["amount"], p["count"]) for p in points] == [
            (previous, count),
            (amount, count),
        ], points
    print("WebView2 Preview A=130 B=60 combined=190, two dates", flush=True)


def exercise(binary, root):
    if binary.name != "analiz-rabot-preview.exe" or not __debug__:
        raise ValueError(
            "Use the dedicated ci-webview2 Preview binary and enabled assertions"
        )
    if b"ANALIZ_SMOKE_DATA_ROOT" not in binary.read_bytes():
        raise ValueError(
            "Only the diagnostic ci-webview2 build supports isolated profiles"
        )
    with sync_playwright() as pw:
        with launch(pw, binary, root) as page:
            assert api(page, "nativeSettingsBootstrap")["reports"] == 0
            save(page, root, 0, [30, 130])
            save(page, root, 1, [20, 60])
            check(page)
        with launch(pw, binary, root) as page:
            check(page)

        # Keep the two-source/restart control independent of the partial rows.
        controls = root / "k20"
        controls.mkdir()
        with launch(pw, binary, controls) as page:
            state = api(page, "nativeSettingsBootstrap")
            assert state["reports"] == 0
            orgs = state["org_names"]
            file = preview_k20.workbook(controls, orgs[0])
            import_book(page, file, orgs, 0, preview_k20.DAYS, accept_quality=True)
        with launch(pw, binary, controls) as page:
            _, sources = parts(page)
            preview_k20.check_installed(page, controls, orgs[0], sources[0]["id"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    directory = tempfile.TemporaryDirectory(prefix="preview-qa-")
    try:
        exercise(args.binary.resolve(), Path(directory.name).resolve())
    finally:
        # Child WebView2 processes can hold metrics and cache files briefly after exit.
        deadline = time.monotonic() + 20
        while True:
            try:
                directory.cleanup()
                break
            except OSError:
                if time.monotonic() >= deadline:
                    raise
                time.sleep(0.25)
