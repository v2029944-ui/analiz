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
from contextlib import ExitStack, closing, contextmanager
from pathlib import Path
from typing import NamedTuple

from preview_webview import CONFIG
import preview_desktop
from preview_generation import desktop_share, share
from reference_file_dialogs import OwnedFileDialogs, windows_input_type
from windows_smoke import NativeConfirmations

LEGACY = "2.0.0-preview.8"
LEGACY_PIN = "b2af80495ddd561e7e935d121d549d55befb61deee2016c354e1feb903638463"
SLASH_BASE = "2.0.0-preview.12"
SLASH_PIN = "f7a00f4f75a08369145517bf2a0f168829f0d05c571c194f33578b2836854b3a"
PREVIOUS = "2.0.0-preview.13"
BRIDGE = "2.0.0-preview.15"
# Published Preview 16, verified by the Preview v2 channel run 52487950355.
CHANNEL_PREVIOUS = "2.0.0-preview.16"
CHANNEL_SETUP_PIN = "2e97b0b5bcedda36e9b36693910ff6ff5f4a947e924afb6b23dc3a33cad2fc4b"
CHANNEL_APP_PIN = "f0d2081cc8cad5c9b3c186fee9205e51563bb1eb638752b6aab7f3660108dc0a"
PIN = "17d84f2db920902f3885e8fe227094aeca625f192dc6fe95e0ddea9ca2c0aa46"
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


def verify(root, db, revision, keep=None):
    backup = root / "analiz-upgrade-fixture/check.sqlite3"
    assert not backup.exists()
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as source:
        assert source.execute("PRAGMA integrity_check").fetchall() == [("ok",)]
        assert not source.execute("PRAGMA foreign_key_check").fetchall()
        with closing(sqlite3.connect(backup)) as copy:
            source.backup(copy)
            assert copy.execute("PRAGMA integrity_check").fetchall() == [("ok",)]
    assert fixture(root, "check") == revision
    if keep is None:
        backup.unlink()
    else:
        assert not keep.exists()
        backup.rename(keep)


def controls(pid, command):
    script = Path(__file__).with_name("preview_controls.ps1").read_text("utf8")
    return powershell(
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


def start(exe):
    process = subprocess.Popen([exe], cwd=exe.parent)
    assert installed_window() == process.pid
    return process


def launch(exe, version, set_size=False):
    process = start(exe)
    check_window(process.pid, version, set_size)
    return process


def close(process):
    controls(process.pid, "Close-PreviewWindow")
    assert process.wait(timeout=30) == 0


@contextmanager
def desktop(exe, expected):
    # The Settings page hides the main navigation. Start a fresh process of
    # the same installed binary whose version and scale were already checked.
    assert digest(exe) == expected
    process = start(exe)
    try:
        yield process.pid
    except BaseException:
        if process.poll() is None:
            process.terminate()
            process.wait(timeout=20)
        raise
    else:
        close(process)
        assert digest(exe) == expected


def channel_upgrade(process, db, version, source=BRIDGE):
    confirmation = NativeConfirmations(process.pid, db)
    controls(process.pid, f"Test-PreviewOffer 'Доступна версия {version} (установлена {source}).' $true")
    prompt = f"Скачать и установить версию {version}?"
    hwnd, owner = confirmation.find_dialog(prompt)
    confirmation.answer(hwnd, owner, prompt, 1)
    assert process.wait(timeout=180) == 0
    print("Native download, signature check and handoff completed", flush=True)
    # The updater owns the new instance. Confirm its identity, rendered
    # version and saved preference before the independent launch below.
    restarted = installed_window()
    assert restarted != process.pid
    print(f"Updater {source} -> {version}: PID {process.pid} -> {restarted}, path={process.args[0]}", flush=True)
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


class SharedProof(NamedTuple):
    digest: str
    rows: list
    activation_time: int
    activation: str
    head: str
    generation: int
    sources: list
    revision: int


def verify_shared(stand, upgraded, imported=False):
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
        sources = db.execute("SELECT slot,id,name FROM report_data_sources ORDER BY slot").fetchall()
        assert [(slot, name) for slot, _, name in sources] == [(1, "Источник А"), (2, "Источник Б")]
        assert sources[0][1] != sources[1][1]
        ((revision,),) = db.execute("SELECT revision FROM storage_revision")
        rows = db.execute("SELECT day,slot,amount FROM daily_report_part_rows "
                          "JOIN report_data_sources ON source_id=id ORDER BY day,slot,row_no").fetchall()
        original_rows = [("2024-01-06", 1, 100), ("2024-01-06", 2, 60),
                         ("2024-01-07", 1, 40), ("2024-01-07", 2, 20)]
        new_rows = [
            ("2023-01-10", 1, 21), ("2023-01-11", 1, 130),
            ("2025-01-05", 1, 21), ("2025-01-06", 1, 130),
        ] if imported else []
        assert rows == sorted(original_rows + new_rows), rows
        assert db.execute("SELECT count(*) FROM state WHERE pending IS NULL").fetchone() == (1,)
        identity = db.execute(
            "SELECT r.day, r.source_id, r.row_no, r.organization, r.work, r.count, r.amount, d.report_id "
            "FROM daily_report_part_rows r JOIN composed_report_days d ON d.day=r.day "
            "ORDER BY r.day,r.source_id,r.row_no"
        ).fetchall()
        assert len(identity) == len(rows)
        if imported:
            titles = [
                (day, "СМУ16", work, 1, amount)
                for (day, _, amount), work in zip(new_rows, [
                    "Датчики\n/МодельА/\nПерепроверить,"] * 2 + [
                    "Датчики /МодельА/ Перепроверить,"] * 2, strict=True)
            ]
            assert [(day, org, work, count, amount)
                    for day, _, _, org, work, count, amount, _ in identity
                    if not day.startswith("2024-")] == titles
            assert db.execute(
                "SELECT d.day,r.organization,r.work,r.count,r.amount FROM report_rows r "
                "JOIN composed_report_days d ON d.report_id=r.report_id "
                "WHERE d.day NOT LIKE '2024-%' ORDER BY d.day"
            ).fetchall() == titles
        indexed = db.execute(
            "SELECT d.day, count(*), sum(r.amount) FROM report_rows r "
            "JOIN composed_report_days d ON d.report_id=r.report_id GROUP BY d.day ORDER BY d.day"
        ).fetchall()
        added = [(day, 1, amount) for day, _, amount in new_rows]
        assert indexed == sorted([("2024-01-06", 2, 160), ("2024-01-07", 2, 60)] + added), indexed
    return SharedProof(state["highest_digest"], identity, (active / "activation").stat().st_mtime_ns,
                       digest(active / "activation"), digest(active / "store/analiz-generation-root.snapshot"),
                       state["highest_generation"], sources, revision)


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
            assert json.loads(selection.read_text(encoding="utf8"))["highest_digest"] == baseline.digest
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
        for name in ("BRIDGE_SETUP_HASH", "BRIDGE_APP_HASH", "EXPECTED_APP_HASH"):
            assert re.fullmatch(r"[a-fA-F0-9]{64}", os.environ[name]), name
    root = Path(os.environ["RUNNER_TEMP"]).resolve()
    version = json.loads(CONFIG.read_text(encoding="utf8"))["version"]
    dest = root / "preview-upgrade"
    exe = dest / "analiz-rabot-preview.exe"
    legacy = root / f"published-{LEGACY}.exe"
    slash_base = root / f"published-{SLASH_BASE}.exe"
    previous = root / f"published-{PREVIOUS}.exe"
    docs = Path(powershell("[Environment]::GetFolderPath('MyDocuments')"))
    db = docs / "Анализ работ 2.0 Preview AB" / "reports.sqlite3"
    assert docs.is_absolute() and not any(p.exists() for p in (dest, previous, legacy, slash_base))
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
    for path, release in ((legacy, LEGACY), (slash_base, SLASH_BASE), (previous, PREVIOUS)):
        subprocess.run(["curl.exe", "--fail", "--location", "--retry", "3", "--max-time", "90",
                        "--output", path, f"https://github.com/{REPO}/releases/download/tauri-preview-v{release}/{FILE}"],
                       check=True)
    install(legacy, dest, LEGACY_PIN)
    (exchange / "transport").mkdir()
    share(exchange, True)
    try:
        upgrade(root, db, revision, exe, dest, version, channel, slash_base, previous)
    finally:
        share(exchange, False)


def check_work_labels(root, selection, exe, version, predecessor=None):
    """On the disposable runner, open a stale cache against a newer writer.

    Keep the main upgrade fixture intact, including its already active share.
    The two launches use the very same ordinary installed application.
    """
    fixture_root = root / "analiz-work-label-fixture"
    if version == SLASH_BASE:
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
        if version == SLASH_BASE:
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
            predecessor = predecessor or (SLASH_BASE if version == PREVIOUS else PREVIOUS)
            workspace.with_name("checked-labels-" + predecessor).rename(workspace)
        close(launch(exe, version))
        state = json.loads(selection.read_text("utf8"))
        assert state["parts_checkout"] and Path(state["folder"]).samefile(share_root)
        assert digest(head) == original
        old = version == SLASH_BASE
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


def excel_input(native, *, picker):
    """Physical input only for the verified, foreground ordinary Preview on this hosted runner."""
    from ctypes import wintypes
    assert os.environ["RUNNER_ENVIRONMENT"] == "github-hosted" and os.environ["GITHUB_ACTIONS"] == "true"
    user = native.user32
    user.GetForegroundWindow.restype = wintypes.HWND
    user.GetForegroundWindow.argtypes = []
    Input = windows_input_type()
    user.SendInput.argtypes = [wintypes.UINT, ctypes.POINTER(Input), ctypes.c_int]
    user.SendInput.restype = wintypes.UINT
    targets = ("Get-PreviewPickerPoint",) if picker else ("Focus-PreviewPeriod", "Get-PreviewDayPoint")
    for target in targets:
        point = json.loads(controls(native.pid, target))
        hwnd, x, y = point["hwnd"], point["x"], point["y"]
        left, top, width, height = [user.GetSystemMetrics(i) for i in (76, 77, 78, 79)]
        assert width > 1 and height > 1 and left <= x < left + width and top <= y < top + height
        events = (Input * 3)()
        events[0].mi.dx = round((x - left) * 65535 / (width - 1))
        events[0].mi.dy = round((y - top) * 65535 / (height - 1))
        events[0].mi.dwFlags = 0x0001 | 0x8000 | 0x4000  # move, absolute, virtual desktop
        events[1].mi.dwFlags, events[2].mi.dwFlags = 2, 4  # left down + up
        user.WindowFromPoint.restype = wintypes.HWND
        user.WindowFromPoint.argtypes = [wintypes.POINT]
        hit = user.WindowFromPoint(wintypes.POINT(x, y))
        assert hit and (hit == hwnd or user.IsChild(hwnd, hit)), f"{target} is covered by another window"
        assert native.process(hwnd) == native.pid and user.GetForegroundWindow() == hwnd
        assert user.IsWindowEnabled(hwnd) and user.IsWindowVisible(hwnd)
        if user.SendInput(len(events), events, ctypes.sizeof(Input)) != len(events):
            raise ctypes.WinError(ctypes.get_last_error())


def import_titles(book, expected_book, exe, app_hash, shared, before, action, *, published_bridge=False):
    assert action in ("reject", "cancel", "save") and digest(book) == expected_book
    (local,) = shared[0].parent.glob("shared-cache/*/local-parts-v9/reports.sqlite3")
    with desktop(exe, app_hash) as pid:
        native = NativeConfirmations(pid, local)
        dialogs = OwnedFileDialogs(native)
        excel_input(native, picker=True)
        title = "Выберите XLSX для нативного импорта"
        hwnd, owner = dialogs.find(title)
        dialogs.open_file_for_preview(hwnd, owner, title, book, None)
        print(f"Ordinary Preview: A1819 opened in the owned XLSX dialog ({action})", flush=True)
        excel_input(native, picker=False)
        controls(pid, "Start-PreviewTitleReview")
        print(f"Ordinary Preview: daily review, source A ({action})", flush=True)
        if action == "reject":
            controls(pid, "Test-PreviewRejectedTitle")
        elif not published_bridge:
            controls(pid, "Invoke-PreviewButton 'Сохранить в общую базу'")
            compatibility = (
                "Test-PreviewImportDialog 'Совместимость общей базы' "
                "'После записи Preview 13 и более ранние версии могут не открыть общую базу.' "
                "'Все компьютеры обновлены'"
            )
            controls(pid, compatibility)
            assert verify_shared(shared, True) == before, "Write before compatibility consent"
            if action == "cancel":
                controls(pid, compatibility + " 'cancel'")
                controls(pid, "$null = Find-PreviewControl 'Сохранение отменено' ''")
            else:
                controls(pid, compatibility + " 'accept'")
                save = (
                    "Test-PreviewImportDialog 'Подтверждение импорта' "
                    "'Повторно проверить Excel и сохранить 4 отчёта' 'Проверить и сохранить'"
                )
                controls(pid, save)
                assert verify_shared(shared, True) == before, "Write before final confirmation"
                controls(pid, save + " 'accept'")
                controls(pid, "$null = Find-PreviewControl 'Отчёты сохранены' ''")
        else:
            # The already-published Preview 15 still uses Windows task dialogs.
            controls(pid, "Invoke-PreviewButton 'Сохранить в общую базу'")
            prompt = "После записи Preview 13 и более ранние версии могут не открыть общую базу."
            hwnd, owner = native.find_dialog(prompt)
            assert verify_shared(shared, True) == before, "Write before compatibility consent"
            if action == "cancel":
                native.answer(hwnd, owner, prompt, 2)
                controls(pid, "$null = Find-PreviewControl 'Сохранение отменено' ''")
            else:
                save = "Повторно проверить Excel и сохранить 4 отчёта"
                hwnd, owner = native.answer(hwnd, owner, prompt, 1, next_prompt=save)
                assert verify_shared(shared, True) == before, "Write before final confirmation"
                native.answer(hwnd, owner, save, 1)
                controls(pid, "$null = Find-PreviewControl 'Отчёты сохранены' ''")
    assert digest(book) == expected_book
    after = verify_shared(shared, True, imported=action == "save")
    if action == "save":
        assert after.generation == before.generation + 1 and after.revision > before.revision
        assert after.digest != before.digest and after.head != before.head
        assert after.sources == before.sources
        assert [row for row in after.rows if row[0].startswith("2024-")] == before.rows
    else:
        assert after == before, "Refusal changed the original reports or shared head"
    print(f"Installed Excel A1819 {action}: workbook={expected_book}, "
          f"generation={after.generation}, revision={after.revision}, rows={len(after.rows)}", flush=True)
    return after


def check_designer(exe, installed, selection, expected=None):
    # Use the original personal A/B database with the shared selection parked.
    workspace = selection.parent
    saved = workspace.with_name("before-designer")
    base = workspace.with_name("managed-reports")
    assert not saved.exists() and base.exists() == (expected is not None)
    workspace.rename(saved)
    try:
        first = expected
        for create in ((True, False) if expected is None else (False,)):
            with desktop(exe, installed) as pid:
                if create:
                    assert not base.exists(), "Opening the A/B database created a designer store"
                controls(pid, "Test-PreviewDesigner " + ("$true" if create else "$false"))
            projection = base / "cache/projection.sqlite3"
            with closing(sqlite3.connect(projection.as_uri() + "?mode=ro", uri=True)) as db:
                assert db.execute("PRAGMA integrity_check").fetchall() == [("ok",)]
                assert not db.execute("PRAGMA foreign_key_check").fetchall()
                assert db.execute("SELECT count(*) FROM pending").fetchone() == (0,)
                (state,) = db.execute("SELECT database_id, epoch, revision, head, registry FROM state")
                catalog = json.loads(state[-1])
                assert [s["name"] for s in catalog["sources"]] == ["Тестовый источник"]
                classic, custom = catalog["views"]
                assert classic["classic"] and not custom["classic"]
                assert custom["name"] == "Тестовая выработка" and len(custom["versions"]) == 1
                if create:
                    first = state
                else:
                    assert state == first
        print("Ordinary Preview: separate designer, source, report type and personal summary survived reopen", flush=True)
        return first
    finally:
        if workspace.exists():
            suffix = "-after-button" if expected is not None else ""
            workspace.rename(workspace.with_name("checked-personal-workspace" + suffix))
        saved.rename(workspace)


def fixture_hashes(folder):
    return {p.relative_to(folder): digest(p) for p in folder.rglob("*") if p.is_file()}


def reserve_desktop_fixture(exchange, shared, expected_head):
    # The subsequent two-profile test must start with the original two days.
    # All clients are closed. Copy only the synthetic share, never a profile.
    source = exchange / "transport"
    target = desktop_share(exchange) / "transport"
    assert source.resolve(strict=True) == source
    # Local and UNC file IDs need not share a Windows volume identifier.
    assert fixture_hashes(source / "legacy") == fixture_hashes(shared[1].parent)
    assert not target.exists()
    before = fixture_hashes(source)
    head = Path("legacy/analiz-generation-live.snapshot/store/analiz-generation-root.snapshot")
    assert before[head] == expected_head, "Not the two-day head verified by the installed app"
    shutil.copytree(source, target)
    assert fixture_hashes(target) == before == fixture_hashes(source)
    return before


def check_published_rows(exe, version, shared, committed):
    # Rebuild from the share, without the writer's SQLite cache. Preserve
    # the original profile and its pinned generation for the final reopen.
    selection = shared[0]
    workspace = selection.parent
    saved = workspace.with_name("writer-after-import")
    assert not saved.exists()
    choice = json.loads(selection.read_text("utf8"))
    workspace.rename(saved)
    try:
        workspace.mkdir()
        selection.write_text(json.dumps(dict(choice, highest_generation=0, highest_digest=None)), "utf8")
        close(launch(exe, version))
        rebuilt = verify_shared(shared, True, imported=True)
        assert rebuilt.head == committed.head and rebuilt.digest == committed.digest
        assert rebuilt.generation == committed.generation and rebuilt.sources == committed.sources
        # Local composed report IDs may differ between independent caches.
        assert [r[:-1] for r in rebuilt.rows] == [r[:-1] for r in committed.rows]
        print("Ordinary Preview: A1819 and A/B reloaded from the share into an empty cache", flush=True)
    finally:
        if workspace.exists():
            workspace.rename(workspace.with_name("checked-fresh-cache"))
        saved.rename(workspace)


def upgrade(root, db, revision, exe, dest, version, channel, slash_base, previous):
    # Activate the share with 12, then exercise both published predecessors.
    shared = previous_shared(root)
    close(launch(exe, LEGACY, set_size=True))
    verify_shared(shared, False)
    verify(root, db, revision)
    legacy_hash = digest(exe)
    install(slash_base, dest, SLASH_PIN)
    slash_hash = digest(exe)
    assert slash_hash != legacy_hash
    close(launch(exe, SLASH_BASE))
    activated = verify_shared(shared, True)
    check_work_labels(root, shared[0], exe, SLASH_BASE)
    assert activated == verify_shared(shared, True)
    verify(root, db, revision)
    install(previous, dest, PIN)
    original_hash = digest(exe)
    assert original_hash not in (legacy_hash, slash_hash)
    close(launch(exe, PREVIOUS))
    assert activated == verify_shared(shared, True)
    check_work_labels(root, shared[0], exe, PREVIOUS)
    assert activated == verify_shared(shared, True)
    print(f"{SLASH_BASE} to {PREVIOUS}: slash regression OK, installed SHA256={original_hash}", flush=True)
    book = root / "analiz-work-label-fixture/a1819.xlsx"
    book_hash = digest(book)
    import_titles(book, book_hash, exe, original_hash, shared, activated, "reject")
    reserve = root / "analiz-upgrade-fixture/before-upgrade.sqlite3"
    verify(root, db, revision, keep=reserve)
    reserve_hash = digest(reserve)
    designer = None
    predecessor = PREVIOUS
    if channel:
        # Preview 13 can only see its original channel. Install the reviewed
        # bridge manually before exercising any updater UI on the new channel.
        bridge = root / f"published-{BRIDGE}.exe"
        assert not bridge.exists()
        subprocess.run(["curl.exe", "--fail", "--location", "--proto", "=https", "--max-time", "90",
                        "--output", bridge, f"https://github.com/{REPO}/releases/download/tauri-preview-v{BRIDGE}/{FILE}"],
                       check=True)
        install(bridge, dest, os.environ["BRIDGE_SETUP_HASH"])
        bridge_hash = digest(exe)
        assert bridge_hash == os.environ["BRIDGE_APP_HASH"].lower() and bridge_hash != original_hash
        close(launch(exe, BRIDGE))
        verify(root, db, revision)
        assert verify_shared(shared, True) == activated and digest(reserve) == reserve_hash
        print(f"Manual {PREVIOUS} to {BRIDGE}, installed SHA256={bridge_hash}", flush=True)
        if version != BRIDGE:
            assert re.fullmatch(r"2\.0\.0-preview\.[1-9]\d*", version) and int(version.split(".")[-1]) > 15
            check_work_labels(root, shared[0], exe, BRIDGE)
            predecessor = BRIDGE
            source_hash = bridge_hash
            if os.getenv("TEST_PREVIOUS_RELEASE") == "1":
                # A second, isolated runner starts the same button flow from
                # the last public version. The original bridge path stays intact.
                assert int(version.split(".")[-1]) == int(CHANNEL_PREVIOUS.split(".")[-1]) + 1
                package = root / f"published-{CHANNEL_PREVIOUS}.exe"
                assert not package.exists()
                subprocess.run(["curl.exe", "--fail", "--location", "--retry", "3", "--proto", "=https",
                                "--max-time", "90", "--output", package,
                                f"https://github.com/{REPO}/releases/download/tauri-preview-v{CHANNEL_PREVIOUS}/{FILE}"],
                               check=True)
                install(package, dest, CHANNEL_SETUP_PIN)
                source_hash = digest(exe)
                assert source_hash == CHANNEL_APP_PIN and source_hash != bridge_hash
                close(launch(exe, CHANNEL_PREVIOUS))
                verify(root, db, revision)
                assert verify_shared(shared, True) == activated and digest(reserve) == reserve_hash
                check_work_labels(root, shared[0], exe, CHANNEL_PREVIOUS, BRIDGE)
                predecessor = CHANNEL_PREVIOUS
                print(f"Manual {BRIDGE} to {predecessor}, installed SHA256={source_hash}", flush=True)
            designer = check_designer(exe, source_hash, shared[0])
            assert designer is not None and verify_shared(shared, True) == activated
            channel_upgrade(launch(exe, predecessor), db, version, predecessor)
            assert digest(exe) not in (source_hash, bridge_hash)
            print(f"Button update {predecessor} to {version}", flush=True)
    else:
        install(root / "preview-unsigned/setup.exe", dest, os.environ["PREVIEW_HASH"])
    installed = digest(exe)
    assert installed != original_hash
    if channel:
        assert installed == os.environ["EXPECTED_APP_HASH"].lower()
    else:
        proof = json.loads((root / "preview-unsigned/verification.json").read_text("utf-8-sig"))
        assert proof["commit"] == os.environ["GITHUB_SHA"] and proof["version"] == version
        assert proof["run"] == os.environ["GITHUB_RUN_ID"] and proof["attempt"] == os.environ["GITHUB_RUN_ATTEMPT"]
        assert proof["diagnostic"] is False and proof["signed"] is False and proof["previewKeyVerified"] is True
        assert proof["installerSha256"].lower() == os.environ["PREVIEW_HASH"].lower()
        assert proof["installedAppSha256"].lower() == installed, "Clean install differs from upgrade"
    process = launch(exe, version)
    if channel:
        controls(process.pid, "Test-PreviewOffer 'Установлена актуальная версия.' $false")
    close(process)
    verify(root, db, revision)
    first = verify_shared(shared, True)
    assert first == activated, "The upgrade replaced the already active shared database"
    close(launch(exe, version))
    assert first == verify_shared(shared, True), "Repeated shared database migration"
    check_work_labels(root, shared[0], exe, version, predecessor)
    assert first == verify_shared(shared, True)
    print("Ordinary desktop migrated A/B once, original + backup + 160/60 verified", flush=True)
    if not channel:
        repeat_installed(exe, version, shared, first)
    published_bridge = channel and version == BRIDGE
    import_titles(book, book_hash, exe, installed, shared, first, "cancel", published_bridge=published_bridge)
    close(launch(exe, version))
    assert verify_shared(shared, True) == first
    if not channel:
        exchange = root / "analiz-upgrade-fixture"
        frozen = reserve_desktop_fixture(exchange, shared, first.head)
    committed = import_titles(book, book_hash, exe, installed, shared, first, "save", published_bridge=published_bridge)
    close(launch(exe, version))
    assert verify_shared(shared, True, imported=True) == committed
    check_published_rows(exe, version, shared, committed)
    check_designer(exe, installed, shared[0], designer)
    close(launch(exe, version))
    assert verify_shared(shared, True, imported=True) == committed
    assert digest(reserve) == reserve_hash
    verify(root, reserve, revision)
    assert digest(reserve) == reserve_hash
    verify(root, db, revision)
    print(f"Ordinary Preview: A1819 exact text, source A +4 days, original A/B unchanged, "
          f"verified pre-upgrade backup SHA256={reserve_hash}", flush=True)
    print(f"{PREVIOUS} to {version}, channel={channel}, installed SHA256={installed}, "
          "two reports, A/B 130/60/190, group, member, settings, integrity OK", flush=True)
    if not channel:
        assert fixture_hashes(desktop_share(exchange) / "transport") == frozen
        assert fixture_hashes(exchange / "transport") != frozen
        print(f"Two-day SMB fixture unchanged at {first.head}, ordinary import advanced to {committed.head}", flush=True)
        subprocess.run([dest / "uninstall.exe", "/S", f"_?={dest}"], check=True, timeout=180)
        assert not exe.exists()


if __name__ == "__main__":
    main()
