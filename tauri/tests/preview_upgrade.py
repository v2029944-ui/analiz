"""Exercise the ordinary Preview installer on a disposable Windows runner only."""

import hashlib
import json
import os
import socket
import sqlite3
import subprocess
import time
from pathlib import Path

from playwright.sync_api import expect, sync_playwright
from preview_webview import CONFIG, check, connection, save
from windows_smoke import (
    NativeConfirmations, api, navigate, wait_for_app_state, wait_for_text, wait_for_webview_page,
)

PREVIOUS = "2.0.0-preview.6"
PIN = "18c44d892b24907194be3149a71d26c3755ac8ac8757fc5c036fd8b45fb73247"
REPO = "v2029944-ui/analiz"
FILE = "Analiz-rabot-Preview-Windows-x64-setup.exe"


def powershell(script):
    return subprocess.check_output(
        ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command",
         "$ErrorActionPreference='Stop'; [Console]::OutputEncoding=[Text.Encoding]::UTF8; " + script],
        encoding="utf-8-sig",
    ).strip()


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def install(package, dest, expected):
    assert digest(package) == expected.lower()
    subprocess.run([package, "/S", f"/D={dest}"], check=True, timeout=180)


def browser_environment(root):
    # The ordinary install / Preview 5 checks on this runner already used
    # the default WebView2 browser. Keep one fresh persistent profile for the
    # complete 6 -> 7 path, including both restarts, and never attach to it
    # from the preceding tests. SQLite still lives in the real Preview folder.
    profile = root / "upgrade-webview"
    profile.mkdir()
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    return port, dict(
        os.environ,
        WEBVIEW2_USER_DATA_FOLDER=str(profile),
        WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=(
            f"--remote-debugging-address=127.0.0.1 --remote-debugging-port={port}"
        ),
    )


def open_preview(pw, exe, database, version, browser_env):
    port, env = browser_env
    process = subprocess.Popen([exe], cwd=exe.parent, env=env)
    try:
        browser = connection(pw, port, process)
    except TimeoutError:
        # Facts about this synthetic test only, no environment or command lines.
        print("No page for", version, "profile initialized:",
              any(Path(env["WEBVIEW2_USER_DATA_FOLDER"]).iterdir()),
              "listening:", powershell(
                  f"[bool](Get-NetTCPConnection -State Listen -LocalPort {port} "
                  "-ErrorAction SilentlyContinue)"), flush=True)
        raise
    page = wait_for_webview_page(browser)
    wait_for_app_state(page, "window.appReady && window.sharedWorkspace?.state", "Preview startup")
    page.evaluate("window.appReady")
    assert page.evaluate("window.__TAURI__.app.getVersion()") == version
    assert page.evaluate("window.__TAURI__.core.invoke('updater_configured')") is True
    state = page.evaluate("sharedWorkspace.state")
    assert state["mode"] == "personal" and state["parts_only"]
    assert Path(state["personal_database_path"]).samefile(database)
    wait_for_text(page, "#appUpdateStatus", "Preview")
    return process, page


def close(process):
    assert powershell(f"(Get-Process -Id {process.pid}).CloseMainWindow()") == "True"
    assert process.wait(timeout=30) == 0


def seed(page, root):
    state = api(page, "nativeSettingsBootstrap")
    assert state["reports"] == 0 and state["groups"] == 0
    save(page, root, 0, [30, 130])
    save(page, root, 1, [20, 60])
    check(page)
    revision = api(page, "nativeSettingsBootstrap")["revision"]
    work, = api(page, "unifiedManagementPage", revision, "works", "Монтаж", None, 0, 50)["rows"]
    api(page, "unifiedGroupSave", revision, None, "upgrade", "Монтажные работы", [work["name"]])
    page.evaluate("window.unifiedUI.refresh()")
    navigate(page, "storage")
    page.locator('input[name="appearanceSizeChoice"][value="90"]').check()
    expect(page.locator("#refRoot")).to_have_attribute("data-ui-size", "90")
    return api(page, "nativeSettingsBootstrap")


def verify(page, before):
    check(page)
    after = api(page, "nativeSettingsBootstrap")
    assert after["groups"] == after["memberships"] == 1
    for key in ("org_names", "groups", "memberships", "reports", "revision"):
        assert before[key] == after[key], key
    expect(page.locator("#refRoot")).to_have_attribute("data-ui-size", "90")
    navigate(page, "storage")
    expect(page.locator('input[name="appearanceSizeChoice"][value="90"]')).to_be_checked()


def channel_upgrade(page, process, database, version):
    page.locator("#checkAppUpdate").click()
    wait_for_text(page, "#appUpdateStatus", "Доступна версия " + version, 45_000)
    wait_for_app_state(page, "!tauriOperations.reads && !tauriOperations.saves && !sharedWorkspace.busy",
                       "ready to update")
    confirmation = NativeConfirmations(process.pid, database)
    page.locator("#installAppUpdate").click()
    prompt = f"Скачать и установить версию {version}?"
    hwnd, owner = confirmation.find_dialog(prompt)
    confirmation.answer(hwnd, owner, prompt, 1)
    assert process.wait(timeout=180) == 0
    print("Native download, signature check and handoff completed", flush=True)


def main():
    if (not __debug__ or os.name != "nt" or os.getenv("GITHUB_REPOSITORY") != REPO
            or os.getenv("RUNNER_ENVIRONMENT") != "github-hosted"
            or os.getenv("GITHUB_ACTIONS") != "true" or os.getenv("WEBVIEW2_USER_DATA_FOLDER")):
        raise RuntimeError("Requires an isolated Windows hosted runner")
    channel = os.environ["GITHUB_EVENT_NAME"] == "workflow_dispatch" and os.getenv("TEST_CHANNEL") == "1"
    if channel:
        assert os.environ["GITHUB_REF"] == "refs/heads/main"
    root = Path(os.environ["RUNNER_TEMP"]).resolve()
    version = json.loads(CONFIG.read_text(encoding="utf8"))["version"]
    dest = root / "preview-upgrade"
    exe = dest / "analiz-rabot-preview.exe"
    previous = root / "published-six.exe"
    docs = Path(powershell("[Environment]::GetFolderPath('MyDocuments')"))
    db = docs / "Анализ работ 2.0 Preview AB" / "reports.sqlite3"
    assert docs.is_absolute() and not dest.exists() and not previous.exists()
    if channel:
        assert not db.parent.exists()
    subprocess.run(["curl.exe", "--fail", "--location", "--retry", "3", "--max-time", "90",
                    "--output", previous, f"https://github.com/{REPO}/releases/download/tauri-preview-v{PREVIOUS}/{FILE}"],
                   check=True)
    install(previous, dest, PIN)
    browser_env = browser_environment(root)
    with sync_playwright() as pw:
        process, page = open_preview(pw, exe, db, PREVIOUS, browser_env)
        before = seed(page, root)
        original_hash = digest(exe)
        if channel:
            channel_upgrade(page, process, db, version)
            # The updater restarts the new executable. Wait for the NSIS child
            # before closing that instance and verifying an independent launch.
            powershell(r"""
            $until = (Get-Date).AddSeconds(180)
            do {
              Start-Sleep -Milliseconds 500
              $p = Get-Process -Name analiz-rabot-preview -ErrorAction SilentlyContinue |
                Where-Object { $_.Path -eq "$env:RUNNER_TEMP\preview-upgrade\analiz-rabot-preview.exe" }
              if ($p -and $p.MainWindowHandle -ne [IntPtr]::Zero) {
                Start-Sleep -Seconds 5
                if (!$p.CloseMainWindow() -or !$p.WaitForExit(30000) -or $p.ExitCode -ne 0) {throw 'Restart failed'}
                return
              }
            } while ((Get-Date) -lt $until)
            throw 'No restarted Preview window'
            """)
        else:
            close(process)
            install(root / "preview-unsigned/setup.exe", dest, os.environ["PREVIEW_HASH"])
        installed = digest(exe)
        assert installed != original_hash
        if channel:
            assert installed == os.environ["EXPECTED_APP_HASH"].lower()
        process, page = open_preview(pw, exe, db, version, browser_env)
        verify(page, before)
        if channel:
            page.locator("#checkAppUpdate").click()
            wait_for_text(page, "#appUpdateStatus", "Установлена актуальная версия", 45_000)
            expect(page.locator("#installAppUpdate")).to_be_hidden()
        close(process)
    with sqlite3.connect(db.as_uri() + "?mode=ro", uri=True) as conn:
        assert conn.execute("PRAGMA integrity_check").fetchall() == [("ok",)]
    print(f"{PREVIOUS} to {version}, channel={channel}, installed SHA256={installed}, "
          "two reports, A/B 130/60/190, group, member, settings, integrity OK", flush=True)
    if not channel:
        subprocess.run([dest / "uninstall.exe", "/S", f"_?={dest}"], check=True, timeout=180)
        assert not exe.exists()


if __name__ == "__main__":
    main()
