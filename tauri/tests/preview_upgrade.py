"""Exercise the ordinary Preview installer on a disposable Windows runner only."""

import hashlib
import json
import os
import re
import shutil
import sqlite3
import subprocess
from contextlib import closing
from pathlib import Path

from preview_webview import CONFIG
from windows_smoke import NativeConfirmations

PREVIOUS = "2.0.0-preview.7"
PIN = "9737e436e7361343fdf0503e3fd201a444068a99e6a3b54a409fc4691ba6513e"
REPO = "v2029944-ui/analiz"
FILE = "Analiz-rabot-Preview-Windows-x64-setup.exe"


def powershell(script):
    return subprocess.check_output(
        ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command",
         "$ErrorActionPreference='Stop'; [Console]::OutputEncoding=[Text.Encoding]::UTF8; " + script],
        encoding="utf-8-sig", timeout=250,
    ).strip()


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def install(package, dest, expected):
    assert digest(package) == expected.lower()
    subprocess.run([package, "/S", f"/D={dest}"], check=True, timeout=180)
    assert digest(package) == expected.lower()


def fixture(root, mode):
    # Produce and recheck only synthetic data with the actual Rust storage engine.
    result = subprocess.run(
        ["cargo", "test", "--locked", "--manifest-path", "tauri/storage-core/Cargo.toml",
         "--lib", "preview_upgrade_two_books_and_settings", "--", "--nocapture"],
        env=dict(os.environ, ANALIZ_UPGRADE_FIXTURE=mode, TMP=str(root), TEMP=str(root),
                 CARGO_PROFILE_TEST_DEBUG="0", CARGO_INCREMENTAL="0"),
        stdout=subprocess.PIPE, encoding="utf8", timeout=900,
    )
    print(result.stdout, flush=True)
    result.check_returncode()
    assert "1 passed; 0 failed" in result.stdout
    return int(re.search(r"Preview upgrade verified A=130 B=60 total=190 revision=(\d+)",
                         result.stdout)[1])


def verify(root, db, revision):
    backup = root / "analiz-upgrade-fixture/check.sqlite3"
    assert not backup.exists()
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as source:
        assert source.execute("PRAGMA integrity_check").fetchall() == [("ok",)]
        with closing(sqlite3.connect(backup)) as copy:
            source.backup(copy)
    assert fixture(root, "check") == revision
    backup.unlink()


def controls(pid, command):
    script = Path(__file__).with_name("preview_controls.ps1").read_text("utf8")
    powershell(
        f"$app=Get-Process -Id {pid};\n"
        r'if ($app.Path -ne "$env:RUNNER_TEMP\preview-upgrade\analiz-rabot-preview.exe") '
        "{ throw 'Unexpected Preview process' }\n"
        f"{script}\n{command}"
    )


def installed_window():
    # Match only the process in our installation directory. NSIS can return
    # well before WebView2 has rendered, so verify the UI separately.
    pid = powershell(r"""
    $until = (Get-Date).AddSeconds(180)
    do {
      Start-Sleep -Milliseconds 500
      $instances = @(Get-Process -Name analiz-rabot-preview -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -eq "$env:RUNNER_TEMP\preview-upgrade\analiz-rabot-preview.exe" })
      if ($instances.Count -gt 1) { throw 'More than one installed Preview process' }
      if ($instances.Count -eq 1 -and $instances[0].MainWindowHandle -ne [IntPtr]::Zero) {
        return $instances[0].Id
      }
    } while ((Get-Date) -lt $until)
    throw 'No installed Preview window'
    """)
    return int(pid)


def check_window(pid, version, set_size=False):
    assert re.fullmatch(r"2\.\d+\.\d+-preview\.\d+", version)
    action = "$true" if set_size else "$false"
    controls(pid, f"Test-PreviewSettings '{version}' {action}")
    print(f"Installed UI reports {version}, scale 90%", flush=True)


def launch(exe, version, set_size=False):
    process = subprocess.Popen([exe], cwd=exe.parent)
    assert installed_window() == process.pid
    check_window(process.pid, version, set_size)
    return process


def close(process):
    controls(process.pid, "Close-PreviewWindow")
    assert process.wait(timeout=30) == 0


def channel_upgrade(process, db, version):
    confirmation = NativeConfirmations(process.pid, db)
    controls(process.pid, f"Test-PreviewOffer 'Доступна версия {version} (установлена {PREVIOUS}).' $true")
    prompt = f"Скачать и установить версию {version}?"
    hwnd, owner = confirmation.find_dialog(prompt)
    confirmation.answer(hwnd, owner, prompt, 1)
    assert process.wait(timeout=180) == 0
    print("Native download, signature check and handoff completed", flush=True)
    # The updater owns the new instance. Confirm its identity, rendered
    # version and saved preference before the independent launch below.
    restarted = installed_window()
    assert restarted != process.pid
    check_window(restarted, version)
    controls(restarted, "Close-PreviewWindow")
    print("Automatic restart and normal exit 0 verified", flush=True)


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
    previous = root / f"published-{PREVIOUS}.exe"
    docs = Path(powershell("[Environment]::GetFolderPath('MyDocuments')"))
    db = docs / "Анализ работ 2.0 Preview AB" / "reports.sqlite3"
    assert docs.is_absolute() and not dest.exists() and not previous.exists()
    if not channel:
        # Keep the preceding disposable Preview 5 fixture intact.
        with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as conn:
            probe = conn.execute("SELECT json FROM kv WHERE name='preview-upgrade-probe'")
            assert probe.fetchone() == ("12345",)
        db.parent.rename(docs / "completed-preview5-test")
    db.parent.mkdir(exist_ok=False)
    exchange = root / "analiz-upgrade-fixture"
    exchange.mkdir()
    revision = fixture(root, "seed")
    assert not db.exists()
    shutil.copyfile(exchange / "seed.sqlite3", db)
    subprocess.run(["curl.exe", "--fail", "--location", "--retry", "3", "--max-time", "90",
                    "--output", previous, f"https://github.com/{REPO}/releases/download/tauri-preview-v{PREVIOUS}/{FILE}"],
                   check=True)
    install(previous, dest, PIN)
    original_hash = digest(exe)
    close(launch(exe, PREVIOUS, set_size=True))
    verify(root, db, revision)
    if channel:
        channel_upgrade(launch(exe, PREVIOUS), db, version)
    else:
        install(root / "preview-unsigned/setup.exe", dest, os.environ["PREVIEW_HASH"])
    installed = digest(exe)
    assert installed != original_hash
    if channel:
        assert installed == os.environ["EXPECTED_APP_HASH"].lower()
    process = launch(exe, version)
    if channel:
        controls(process.pid, "Test-PreviewOffer 'Установлена актуальная версия.' $false")
    close(process)
    verify(root, db, revision)
    print(f"{PREVIOUS} to {version}, channel={channel}, installed SHA256={installed}, "
          "two reports, A/B 130/60/190, group, member, settings, integrity OK", flush=True)
    if not channel:
        subprocess.run([dest / "uninstall.exe", "/S", f"_?={dest}"], check=True, timeout=180)
        assert not exe.exists()


if __name__ == "__main__":
    main()
