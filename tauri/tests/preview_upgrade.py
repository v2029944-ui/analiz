"""Exercise the ordinary Preview installer on a disposable Windows runner only."""

import ctypes
import hashlib
import time
from statistics import median
import json
import os
import re
import shutil
import sqlite3
import subprocess
from contextlib import ExitStack, closing
from pathlib import Path

from preview_webview import CONFIG
import preview_desktop
from preview_generation import share
from windows_smoke import NativeConfirmations

LEGACY = "2.0.0-preview.8"
LEGACY_PIN = "b2af80495ddd561e7e935d121d549d55befb61deee2016c354e1feb903638463"
PREVIOUS = "2.0.0-preview.12"
PIN = "f7a00f4f75a08369145517bf2a0f168829f0d05c571c194f33578b2836854b3a"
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


def previous_shared(root):
    # The same serializer and transport used by 8. Only the selection is
    # installed in the disposable local profile. Preview 8 opens the share
    # itself before the upgrade. No extra arguments to either app.
    saved = preview_desktop.prepare(root)
    remote = Path(r"\\localhost\analiz-upgrade-fixture\legacy")
    workspace = Path(os.environ["LOCALAPPDATA"]) / json.loads(
        CONFIG.read_text(encoding="utf8"))["identifier"] / "shared-runtime"
    workspace.mkdir(parents=True, exist_ok=True)
    selection = workspace / "shared-workspace.json"
    assert not selection.exists()
    shutil.copyfile(saved, selection)
    info = json.loads(selection.read_text(encoding="utf8"))
    assert Path(info["folder"]).samefile(remote)
    original = remote / f"analiz-generation-{info['highest_generation']:020d}.snapshot"
    return selection, original, digest(original)


def verify_shared(stand, upgraded):
    selection, original, fingerprint = stand
    assert fingerprint == digest(original)
    state = json.loads(selection.read_text(encoding="utf8"))
    assert state["parts_checkout"] and Path(state["folder"]).samefile(original.parent)
    active = original.parent / "analiz-generation-live.snapshot"
    assert active.is_dir() == upgraded
    if not upgraded:
        assert not state["highest_digest"].startswith("p9:")
        assert list(selection.parent.glob("shared-cache/*/workspace.json"))
        return None
    assert state["highest_digest"].startswith("p9:")
    assert digest(active / "preview8-original.snapshot") == fingerprint
    (local,) = selection.parent.glob("shared-cache/*/local-parts-v9/reports.sqlite3")
    with closing(sqlite3.connect(local.as_uri() + "?mode=ro", uri=True)) as db:
        assert db.execute("PRAGMA integrity_check").fetchall() == [("ok",)]
        assert not db.execute("PRAGMA foreign_key_check").fetchall()
        rows = db.execute("SELECT day,slot,amount FROM daily_report_part_rows "
                          "JOIN report_data_sources ON source_id=id ORDER BY day,slot,row_no").fetchall()
        assert rows == [("2024-01-06", 1, 100), ("2024-01-06", 2, 60),
                        ("2024-01-07", 1, 40), ("2024-01-07", 2, 20)], rows
        assert db.execute("SELECT count(*) FROM state WHERE pending IS NULL").fetchone() == (1,)
        identity = db.execute(
            "SELECT r.day, r.source_id, r.row_no, r.organization, r.work, r.count, r.amount, d.report_id "
            "FROM daily_report_part_rows r JOIN composed_report_days d ON d.day=r.day "
            "ORDER BY r.day,r.source_id,r.row_no"
        ).fetchall()
        assert len(identity) == len(rows)
        indexed = db.execute(
            "SELECT d.day, count(*), sum(r.amount) FROM report_rows r "
            "JOIN composed_report_days d ON d.report_id=r.report_id GROUP BY d.day ORDER BY d.day"
        ).fetchall()
        assert indexed == [("2024-01-06", 2, 160), ("2024-01-07", 2, 60)], indexed
    return (state["highest_digest"], identity, (active / "activation").stat().st_mtime_ns,
            digest(active / "activation"), digest(active / "store/analiz-generation-root.snapshot"))


def repeat_installed(exe, version, shared, baseline):
    # A successful open is impossible via either the old snapshots or any
    # P (payload) object. The app must refresh its trusted binding to prove
    # it did not merely display an unavailable or offline workspace.
    from ctypes import wintypes
    selection, original, _ = shared
    root = original.parent / "analiz-generation-live.snapshot"
    payload = list((root / "store/analiz-v2").glob("P-*"))
    assert len(payload) > 4
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.CreateFileW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD,
                                   wintypes.LPVOID, wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE]
    kernel.CreateFileW.restype = wintypes.HANDLE
    kernel.CloseHandle.argtypes = [wintypes.HANDLE]
    times = []
    (cache,) = selection.parent.glob("shared-cache/*/local-parts-v9/reports.sqlite3")
    identity = cache.stat().st_ino
    with ExitStack() as stack:
        for path in [original, root / "preview8-original.snapshot", *payload]:
            handle = kernel.CreateFileW(str(path), 0x80000000, 0, None, 3, 0x80, None)
            if handle == ctypes.c_void_p(-1).value:
                raise ctypes.WinError(ctypes.get_last_error())
            stack.callback(kernel.CloseHandle, handle)
        for n in range(100):
            stamp = selection.stat().st_mtime_ns
            start = time.perf_counter()
            process = subprocess.Popen([exe], cwd=exe.parent)
            try:
                controls(process.pid, f"Test-PreviewSettings '{version}' $false\nClose-PreviewWindow")
                assert process.wait(timeout=20) == 0
            finally:
                if process.poll() is None:
                    process.terminate()
                    process.wait(timeout=20)
            times.append((time.perf_counter() - start)*1000)
            assert selection.stat().st_mtime_ns > stamp, f"Workspace was not verified at {n}"
            assert json.loads(selection.read_text(encoding="utf8"))["highest_digest"] == baseline[0]
            assert cache.stat().st_ino == identity and identity
            if n % 10 == 9:
                print(f"Ordinary Preview: {n+1}/100 SMB restarts with payload locked", flush=True)
    assert verify_shared(shared, True) == baseline
    print(f"100 ordinary SMB processes incl UI automation and exit, ms median={median(times):.2f} "
          f"p95={sorted(times)[94]:.2f}; {len(payload)} data objects denied throughout", flush=True)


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
    legacy = root / f"published-{LEGACY}.exe"
    previous = root / f"published-{PREVIOUS}.exe"
    docs = Path(powershell("[Environment]::GetFolderPath('MyDocuments')"))
    db = docs / "Анализ работ 2.0 Preview AB" / "reports.sqlite3"
    assert docs.is_absolute() and not dest.exists() and not previous.exists() and not legacy.exists()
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
    for path, release in ((legacy, LEGACY), (previous, PREVIOUS)):
        subprocess.run(["curl.exe", "--fail", "--location", "--retry", "3", "--max-time", "90",
                        "--output", path, f"https://github.com/{REPO}/releases/download/tauri-preview-v{release}/{FILE}"],
                       check=True)
    install(legacy, dest, LEGACY_PIN)
    (exchange / "transport").mkdir()
    share(exchange, True)
    try:
        upgrade(root, db, revision, exe, dest, version, channel, previous)
    finally:
        share(exchange, False)


def check_work_labels(root, selection, exe, version):
    """On the disposable runner, open a stale cache against a newer writer.

    Keep the main upgrade fixture intact, including its already active share.
    The two launches use the very same ordinary installed application.
    """
    fixture_root = root / "analiz-work-label-fixture"
    if version == PREVIOUS:
        stage = subprocess.run(
            ["cargo", "test", "--locked", "--manifest-path", "tauri/storage-core/Cargo.toml",
             "--lib", "manual_work_labels_exact_in_wide_book_and_peer_cache"],
            env=dict(os.environ, ANALIZ_UPGRADE_FIXTURE="work-labels", TMP=str(root), TEMP=str(root),
                     CARGO_PROFILE_TEST_DEBUG="0", CARGO_INCREMENTAL="0"),
            stdout=subprocess.PIPE, encoding="utf8", check=True, timeout=900,
        )
        assert "1 passed; 0 failed" in stage.stdout
    workspace = selection.parent
    assert workspace.name == "shared-runtime" and selection.is_file()
    saved = workspace.with_name("saved-upgrade-workspace")
    cache = fixture_root / "older/cache"
    before = json.loads((cache / selection.name).read_text("utf8"))
    newer = json.loads((fixture_root / "writer/cache" / selection.name).read_text("utf8"))
    share_root = fixture_root / "empty"
    assert Path(before["folder"]).samefile(share_root)
    assert newer["highest_generation"] == before["highest_generation"] + 1
    head = share_root / "analiz-generation-live.snapshot/store/analiz-generation-root.snapshot"
    original = digest(head)
    assert not saved.exists()
    workspace.rename(saved)
    try:
        previous_cache = workspace.with_name("checked-labels-" + PREVIOUS)
        if version == PREVIOUS:
            # The marker binds the cache to the original profile. Let the
            # installed desktop create its own against the earlier generation.
            workspace.mkdir()
            # Seed only the folder choice. A pinned digest requires the
            # original local database, which this new profile doesn't have.
            selection.write_text(json.dumps(dict(before, highest_generation=0,
                                                 highest_digest=None)), "utf8")
            later = fixture_root / "later"
            share_root.rename(later)
            try:
                (fixture_root / "prior").rename(share_root)
                close(launch(exe, version))
                assert json.loads(selection.read_text("utf8")) == before
                assert list(workspace.glob("shared-cache/*/local-parts-v9/reports.sqlite3"))
            finally:
                if share_root.exists():
                    share_root.rename(fixture_root / "used-prior")
                later.rename(share_root)
        else:
            previous_cache.rename(workspace)
        close(launch(exe, version))
        state = json.loads(selection.read_text("utf8"))
        assert state["parts_checkout"] and Path(state["folder"]).samefile(share_root)
        assert digest(head) == original
        old = version == "2.0.0-preview.12"
        reference = before if old else newer
        assert state["highest_generation"] == reference["highest_generation"]
        assert state["highest_digest"] == reference["highest_digest"]
        (local,) = workspace.glob("shared-cache/*/local-parts-v9/reports.sqlite3")
        with closing(sqlite3.connect(local.as_uri() + "?mode=ro", uri=True)) as db:
            assert db.execute("PRAGMA integrity_check").fetchall() == [("ok",)]
            assert db.execute("SELECT count(*) FROM state WHERE pending IS NULL").fetchone() == (1,)
            rows = db.execute("SELECT work,amount FROM daily_report_part_rows ORDER BY day").fetchall()
            expected = [(name, amount) for name in (r"Монтаж\демонтаж", "Монтаж/демонтаж")
                        for amount in (21, 130)]
            assert rows == ([] if old else expected), rows
        print(f"Installed {version}: separate label fixture, rows={len(rows)}, "
              f"generation={state['highest_generation']}, unchanged shared head", flush=True)
    finally:
        if workspace.exists():
            workspace.rename(workspace.with_name("checked-labels-" + version))
        saved.rename(workspace)


def upgrade(root, db, revision, exe, dest, version, channel, previous):
    # Verify the original with Preview 8, then use the last published
    # installer to activate the share before upgrading to the candidate.
    shared = previous_shared(root)
    close(launch(exe, LEGACY, set_size=True))
    verify_shared(shared, False)
    verify(root, db, revision)
    legacy_hash = digest(exe)
    install(previous, dest, PIN)
    original_hash = digest(exe)
    assert original_hash != legacy_hash
    close(launch(exe, PREVIOUS))
    activated = verify_shared(shared, True)
    check_work_labels(root, shared[0], exe, PREVIOUS)
    assert activated == verify_shared(shared, True)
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
    first = verify_shared(shared, True)
    assert first == activated, "The upgrade replaced the already active shared database"
    close(launch(exe, version))
    assert first == verify_shared(shared, True), "Repeated shared database migration"
    check_work_labels(root, shared[0], exe, version)
    assert first == verify_shared(shared, True)
    print("Ordinary desktop migrated A/B once, original + backup + 160/60 verified", flush=True)
    if not channel:
        repeat_installed(exe, version, shared, first)
    verify(root, db, revision)
    print(f"{PREVIOUS} to {version}, channel={channel}, installed SHA256={installed}, "
          "two reports, A/B 130/60/190, group, member, settings, integrity OK", flush=True)
    if not channel:
        subprocess.run([dest / "uninstall.exe", "/S", f"_?={dest}"], check=True, timeout=180)
        assert not exe.exists()


if __name__ == "__main__":
    main()
