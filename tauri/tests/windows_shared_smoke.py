"""Two installed WebView2 clients, private local databases and a real temporary SMB share.

Only the separately compiled ci-webview2 installer accepts the root/port hooks.
No bridge, dialog, storage command, polling timer or network share is replaced.
"""

import ctypes
import hashlib
import json
import ntpath
import os
import shutil
import socket
import sqlite3
import subprocess
import sys
import time
import urllib.request
import uuid
from contextlib import ExitStack, closing, contextmanager
from datetime import date, timedelta
from pathlib import Path
from statistics import median

from playwright.sync_api import expect, sync_playwright
from reference_f32_smb import check_f32_share
from reference_file_dialogs import OwnedFileDialogs
from windows_smoke import (
    ROOT,
    NativeConfirmations,
    api,
    navigate,
    ready,
    record_secondary_failure,
    select_standard_report,
    set_calendar_field,
    wait_for_app_state,
    wait_for_text,
    wait_for_webview_page,
    wait_for_webview_shutdown,
    wide_xlsx,
    windows_test_workspace,
)

INSTALLER_AUTOSTART_CLEANUP = r"""
[Console]::OutputEncoding=[System.Text.UTF8Encoding]::new($false)
$ErrorActionPreference='Stop'
# Enumerate successfully even when this executable has not auto-started.
# A missing named process is not a process-enumeration error.
$owned=@(Get-Process -ErrorAction Stop | Where-Object {
  $_.ProcessName -eq 'analiz-rabot-tauri' -and $_.Path -eq $env:ANALIZ_SMOKE_BINARY
})
[Console]::WriteLine(('SMB_INSTALLER_AUTOSTART_INSTANCES={0}' -f $owned.Count))
foreach($process in $owned) {
  taskkill /PID $process.Id /T /F | Out-Null
  if($LASTEXITCODE -ne 0){throw ('Owned installer process did not stop: PID {0}, exit {1}' -f $process.Id,$LASTEXITCODE)}
}
exit 0
"""


def stop_installer_autostart(executable):
    result = subprocess.run(
        [
            "powershell",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            INSTALLER_AUTOSTART_CLEANUP,
        ],
        env=dict(os.environ, ANALIZ_SMOKE_BINARY=str(executable)),
        check=True,
        capture_output=True,
        encoding="utf-8",
        errors="replace",
        timeout=30,
    )
    if result.stdout.strip():
        print(result.stdout.strip(), flush=True)


def windows_path(value):
    value = str(value)
    if value.startswith("\\\\?\\UNC\\"):
        value = "\\\\" + value[8:]
    elif value.startswith("\\\\?\\"):
        value = value[4:]
    return ntpath.normcase(ntpath.normpath(value))


def require_private_database(value, root):
    """Reject UNC, relative, sibling-client and coincidental prefix matches."""
    path, parent = windows_path(value), windows_path(root)
    drive = ntpath.splitdrive(path)[0]
    assert len(drive) == 2 and drive[1] == ":" and ntpath.isabs(path), (
        "Non-local data file",
        path,
    )
    assert ntpath.commonpath([path, parent]) == parent, (
        "Wrong independent client root",
        path,
        parent,
    )
    return path


def file_hash(path):
    digest = hashlib.sha256()
    with Path(path).open("rb") as source:
        for block in iter(lambda: source.read(64 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def generations(folder):
    return {
        path.name: {"sha256": file_hash(path), "bytes": path.stat().st_size}
        for path in sorted(Path(folder).glob("analiz-generation-*.snapshot"))
    }


@contextmanager
def smb_workspace(root):
    """Account-only GUID share; remove exactly the share/path created here."""
    name = "AnalizGui" + uuid.uuid4().hex
    backing = Path(root) / name
    backing.mkdir()
    environment = dict(
        os.environ, ANALIZ_SMOKE_SHARE_NAME=name, ANALIZ_SMOKE_SHARE_PATH=str(backing)
    )
    create = r"""
    $ErrorActionPreference='Stop'
    $account=[System.Security.Principal.WindowsIdentity]::GetCurrent().Name
    New-SmbShare -Name $env:ANALIZ_SMOKE_SHARE_NAME -Path $env:ANALIZ_SMOKE_SHARE_PATH -FullAccess $account -ErrorAction Stop | Out-Null
    $share=Get-SmbShare -Name $env:ANALIZ_SMOKE_SHARE_NAME -ErrorAction Stop
    if($share.Path -ine $env:ANALIZ_SMOKE_SHARE_PATH){throw 'Unexpected SMB backing path'}
    exit 0
    """
    remove = r"""
    $ErrorActionPreference='Stop'
    $shares=@(Get-SmbShare -ErrorAction Stop | Where-Object {$_.Name -ceq $env:ANALIZ_SMOKE_SHARE_NAME})
    if($shares.Count -eq 0){exit 0}
    if($shares.Count -ne 1 -or $shares[0].Path -ine $env:ANALIZ_SMOKE_SHARE_PATH){throw 'Refusing to remove a different SMB share'}
    Remove-SmbShare -Name $env:ANALIZ_SMOKE_SHARE_NAME -Force -ErrorAction Stop
    exit 0
    """
    failure = None
    try:
        subprocess.run(
            ["powershell", "-NoProfile", "-NonInteractive", "-Command", create],
            env=environment,
            check=True,
            capture_output=True,
            timeout=30,
        )
        folder = Path("\\\\localhost\\" + name) / "workspace"
        folder.mkdir()  # Actual UNC I/O verifies the SMB connection and account ACL.
        yield folder
    except BaseException as error:
        failure = error
        raise
    finally:

        def remove_share():
            return subprocess.run(
                ["powershell", "-NoProfile", "-NonInteractive", "-Command", remove],
                env=environment,
                check=True,
                capture_output=True,
                timeout=30,
            )

        if failure:
            record_secondary_failure(
                failure, "Temporary SMB share cleanup failed", remove_share
            )
        else:
            remove_share()


class InstalledClient:
    def __init__(self, playwright, executable, root, name, port, output):
        self.playwright, self.executable = playwright, Path(executable)
        self.root, self.name, self.port, self.output = (
            Path(root),
            name,
            port,
            Path(output),
        )
        self.data = self.root / "data"
        self.env = dict(
            os.environ,
            ANALIZ_SMOKE_DATA_ROOT=str(self.data),
            ANALIZ_SMOKE_CDP_PORT=str(port),
            WEBVIEW2_USER_DATA_FOLDER=str(self.root / f"webview-{port}"),
        )
        self.env.pop("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", None)
        self.env["NO_PROXY"] = self.env.get("NO_PROXY", "") + ",127.0.0.1,localhost"
        self.process = self.browser = self.page = None
        self.verified = False
        self.errors = []

    def __enter__(self):
        self.start(0, shared=False)
        return self

    def __exit__(self, kind, error, traceback):
        if error:
            record_secondary_failure(
                error, self.name + " screenshot failed", self.capture_failure
            )
            record_secondary_failure(
                error, self.name + " process cleanup failed", self.force_stop
            )
        else:
            try:
                self.stop()
            except BaseException as failure:
                record_secondary_failure(
                    failure, self.name + " forced cleanup failed", self.force_stop
                )
                raise

    def start(self, reports, *, shared):
        self.root.mkdir(parents=True, exist_ok=True)
        with socket.socket() as probe:
            if probe.connect_ex(("127.0.0.1", self.port)) == 0:
                raise RuntimeError(
                    "Independent CDP port already in use: " + str(self.port)
                )
        launched = time.monotonic()
        self.process = subprocess.Popen([str(self.executable)], env=self.env)
        self.verified = False
        try:
            opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
            deadline = time.monotonic() + 90
            while True:
                if self.process.poll() is not None:
                    raise RuntimeError(self.name + " exited during startup")
                try:
                    with opener.open(
                        "http://127.0.0.1:" + str(self.port) + "/json/version",
                        timeout=2,
                    ) as reply:
                        self.engine = json.load(reply)
                    break
                except (OSError, ValueError) as error:
                    if time.monotonic() >= deadline:
                        raise RuntimeError(
                            self.name + " independent CDP endpoint did not start"
                        ) from error
                    time.sleep(0.1)
            self.browser = self.playwright.chromium.connect_over_cdp(
                "http://127.0.0.1:" + str(self.port)
            )
            self.page = wait_for_webview_page(self.browser)
            self.errors = []
            self.page.on("pageerror", lambda error: self.errors.append(str(error)))
            ready_at = ready(self.page, reports, shared=shared, select_report=False)
            self.ready_ms = (ready_at - launched) * 1000
            info = api(self.page, "info")
            database = Path(require_private_database(info["dataFile"], self.data))
            self.verified = True
            self.personal_file = self.data / "reports.sqlite3"
            self.confirmations = NativeConfirmations(self.process.pid, database)
            self.dialogs = OwnedFileDialogs(self.confirmations)
            self.started_at = time.monotonic()
            select_standard_report(self.page)
        except BaseException as error:
            record_secondary_failure(
                error, self.name + " startup cleanup failed", self.force_stop
            )
            raise

    def capture_failure(self):
        if self.page and not self.page.is_closed():
            self.page.screenshot(
                path=str(self.output / ("shared-smb-" + self.name + "-failure.png")),
                timeout=10_000,
            )

    def stop(self):
        if self.process is None:
            return
        assert not self.errors, (self.name, self.errors)
        script = r"""
        $ErrorActionPreference='Stop'
        $process=Get-Process -Id $env:ANALIZ_SMOKE_PID -ErrorAction Stop
        if($process.Path -ine $env:ANALIZ_SMOKE_BINARY){throw 'Independent client binary mismatch'}
        if(-not $process.CloseMainWindow()){throw 'Independent client refused normal close'}
        exit 0
        """
        subprocess.run(
            ["powershell", "-NoProfile", "-NonInteractive", "-Command", script],
            env=dict(
                self.env,
                ANALIZ_SMOKE_PID=str(self.process.pid),
                ANALIZ_SMOKE_BINARY=str(self.executable),
            ),
            check=True,
            capture_output=True,
            timeout=15,
        )
        assert self.process.wait(timeout=30) == 0, self.name + " did not exit normally"
        self._disconnect()

    def force_stop(self):
        if self.process is not None and self.process.poll() is None:
            result = subprocess.run(
                ["taskkill", "/PID", str(self.process.pid), "/T", "/F"],
                check=False,
                capture_output=True,
                timeout=15,
            )
            if result.returncode and self.process.poll() is None:
                result.check_returncode()
            self.process.wait(timeout=15)
        self._disconnect()

    def _disconnect(self):
        # Never send Browser.close through an endpoint whose private root was not verified.
        if self.verified and self.browser and self.browser.is_connected():
            self.browser.close()
        self.browser = self.page = self.process = None

    def restart(self, reports, port):
        # Only the WebView diagnostics are fresh. Runtime reopens its original data directory.
        if port == self.port:
            raise ValueError("A restarted client requires a fresh diagnostic endpoint")
        self.stop()
        self.port = port
        self.env["ANALIZ_SMOKE_CDP_PORT"] = str(port)
        self.env["WEBVIEW2_USER_DATA_FOLDER"] = str(self.root / f"webview-{port}")
        started = time.monotonic()
        self.start(reports, shared=True)
        return (self.started_at - started) * 1000

    def state(self):
        return self.page.evaluate("""() => {
          const value=window.sharedWorkspace.state;
          return {mode:value.mode,folder:value.folder,generation:value.generation,
            available:value.available,pending:value.pending,error:value.error,
            reports:window.unifiedUI.snapshot?.reports,revision:window.unifiedUI.revision};
        }""")

    def private_database_path(self):
        reported = api(self.page, "info")["dataFile"]
        path = Path(require_private_database(reported, self.data))
        # Resolve junctions only after rejecting UNC and paths outside this profile.
        return Path(require_private_database(path.resolve(), self.data.resolve()))


def native_select(client, path, kind, step, *, chains=False):
    """Known test paths only; exact HWND/PID/title and factual Win32 control IDs."""
    title = {
        "folder": "Общая папка команды",
        "xlsx": "Выберите XLSX для нативного импорта",
        "return-folder": "Выбрать отдельную пустую общую папку для v4",
        "return-backup": "Выбрать проверенный резерв v4 до включения A/B",
        "groups-import": "Импорт групп",
    }[kind]
    path = Path(path)
    is_folder = kind in ("folder", "return-folder")
    if is_folder:
        assert path.is_dir()
    else:
        extension = {
            "xlsx": ".xlsx",
            "groups-import": ".json",
            "return-backup": ".sqlite3",
        }[kind]
        assert path.is_file() and path.suffix == extension
    hwnd, owner = client.dialogs.find(title)
    facts, _ = client.dialogs.inspect(
        hwnd, title, client.output / ("shared-smb-" + step + ".png")
    )
    client.dialogs.verify_window(hwnd, owner, title)
    native = client.confirmations
    if is_folder:
        edit = native.user32.GetDlgItem(hwnd, 1152)
        opened = native.user32.GetDlgItem(hwnd, 1)
        for control, expected_id, expected_class in [
            (edit, 1152, "edit"),
            (opened, 1, "button"),
        ]:
            assert control and native.process(control) == native.pid, facts
            assert native.user32.IsChild(hwnd, control), facts
            assert native.user32.GetDlgCtrlID(control) == expected_id, facts
            assert native.window_class(control).lower() == expected_class, facts
            assert native.user32.IsWindowVisible(
                control
            ) and native.user32.IsWindowEnabled(control), facts
    else:
        edit, opened = client.dialogs.backup_open_controls(hwnd, facts)
    text = ctypes.create_unicode_buffer(str(path))
    assert client.dialogs.message(edit, 0x000C, 0, ctypes.addressof(text)), (
        "Native path edit rejected WM_SETTEXT"
    )
    readback = ctypes.create_unicode_buffer(len(str(path)) + 2)
    client.dialogs.message(edit, 0x000D, len(readback), ctypes.addressof(readback))
    assert readback.value == str(path), "Native path did not round trip exactly"
    client.dialogs.verify_window(hwnd, owner, title)
    client.dialogs.message(
        opened, 0x00F5
    )  # Actual verified IDOK control, never a window-close command.
    deadline = time.monotonic() + 20
    while native.user32.IsWindowVisible(hwnd) or (
        not chains and not native.user32.IsWindowEnabled(owner)
    ):
        if time.monotonic() >= deadline:
            raise AssertionError("Native selector did not return: " + title)
        time.sleep(0.05)


def connect_shared(client, folder, *, cancel_first=False, reports=0):
    page = client.page
    navigate(page, "upload")
    page.locator("#sharedWorkspaceShortcut").click()
    expect(page.locator("#refNative")).to_have_attribute("data-panel", "databases")
    trigger = page.locator("#sharedWorkspaceConnect")
    if cancel_first:
        before = client.state()
        trigger.click()
        hwnd, owner = client.dialogs.find("Общая папка команды")
        client.dialogs.dismiss(
            hwnd,
            owner,
            "Общая папка команды",
            "cancel",
            client.output / "shared-smb-connect-cancel.png",
        )
        expect(trigger).to_be_enabled(timeout=30_000)
        expect(trigger).to_be_focused(timeout=30_000)
        assert client.state() == before, (
            "Cancelling shared selection changed personal data/mode"
        )
    trigger.click()
    native_select(client, folder, "folder", "connect-" + client.name)
    page.wait_for_function(
        """reports => window.sharedWorkspace.state?.mode==='shared'
      && window.sharedWorkspace.state.available && !window.sharedWorkspace.busy
      && window.unifiedUI.snapshot?.reports===reports""",
        arg=reports,
        timeout=90_000,
    )
    state = client.state()
    assert windows_path(state["folder"]) == windows_path(folder), state
    expect(page.locator("#sharedWorkspaceStatus")).to_contain_text(
        "Общая база подключена"
    )
    info = api(page, "info")
    require_private_database(info["dataFile"], client.data)
    page.screenshot(
        path=str(client.output / ("shared-smb-" + client.name + "-connected.png"))
    )


def preview_xlsx(client, workbook, *, year=2024, report_count=366):
    page = client.page
    if not page.locator("#unifiedUploadImport[aria-pressed=true]").is_visible():
        page.locator("#refImport").click()
    page.locator("#excelFile").click()
    native_select(client, workbook, "xlsx", "xlsx-" + client.name)
    wait_for_text(page, "#excelFileStatus", workbook.name)
    page.locator("#importType").select_option("day")
    page.locator('#importLayoutChoices [data-layout="daily-wide"]').click()
    set_calendar_field(page, "dailyYear", str(year))
    page.locator("#inspectFile").click()
    wait_for_text(page, "#unifiedImportStatus", "Проверка завершена", 120_000)
    assert page.locator("#importPreview .kpi").first.locator(
        "strong"
    ).inner_text() == str(report_count)
    expect(page.locator("#unifiedAcceptOverlap, #unifiedAcceptQuality")).to_have_count(
        0
    )


def summary(client):
    snapshot = api(client.page, "nativeSettingsBootstrap")
    result = api(
        client.page,
        "managementReportSummary",
        snapshot["revision"],
        {"report_type": "day"},
    )
    assert (result["reports"], result["rows"], result["amount"]) == (366, 1464, 7320), (
        result
    )
    assert client.page.evaluate("window.unifiedOriginal.state.reports.length") == 0
    return result


def verify_shared_to_personal_transfer(client, folder):
    page = client.page
    before = generations(folder)
    direction = page.locator('#transferDirectionButtons [data-value="toPersonal"]')
    direction.click()
    expect(direction).to_have_attribute("aria-pressed", "true")
    set_calendar_field(page, "reportTransferFrom", "2024-01-01")
    set_calendar_field(page, "reportTransferTo", "2024-01-02")
    preview = page.locator("#personalTransferPreview")
    preview.click()
    expect(page.locator("#personalTransferSummary")).to_contain_text(
        "Общая база: 2 отчётов"
    )
    page.locator("#personalTransferSelectAll").click()
    apply = page.locator("#personalTransferApply")
    prompt = "Добавить 2 отчётов в личную базу?"
    apply.click()
    dialog, owner = client.confirmations.find_dialog(prompt)
    client.confirmations.answer(dialog, owner, prompt, 1)
    expect(page.locator("#personalTransferResult")).to_contain_text(
        "Перенесено отчётов: 2", timeout=120_000
    )
    assert generations(folder) == before
    with closing(
        sqlite3.connect(client.personal_file.as_uri() + "?mode=ro", uri=True)
    ) as personal:
        assert personal.execute("PRAGMA integrity_check").fetchone() == ("ok",)
        assert personal.execute("SELECT COUNT(*) FROM reports").fetchone() == (367,)
        assert personal.execute(
            "SELECT period_start FROM reports WHERE period_start < '2025-01-01' ORDER BY period_start"
        ).fetchall() == [("2024-01-01",), ("2024-01-02",)]
    backups = list(client.root.rglob("personal-before-shared-transfer-*.sqlite3"))
    assert len(backups) == 1, backups
    with closing(sqlite3.connect(backups[0].as_uri() + "?mode=ro", uri=True)) as backup:
        assert backup.execute("PRAGMA integrity_check").fetchone() == ("ok",)
        assert backup.execute("SELECT COUNT(*) FROM reports").fetchone() == (365,)
    preview.click()
    expect(page.locator("#personalTransferSummary")).to_contain_text(
        "новых на этой странице: 0"
    )
    expect(page.locator("#personalTransferSelectAll")).to_be_disabled()
    assert (
        page.locator("#personalTransferList")
        .get_by_text("Уже есть в личной базе", exact=False)
        .count()
        == 2
    )


def verify_personal_transfer(writer, reader, folder, root, previous_generation):
    workbook = root / "synthetic-personal-year.xlsx"
    workbook.write_bytes(wide_xlsx(2025))
    source_hash = file_hash(workbook)
    preview_xlsx(writer, workbook, year=2025, report_count=365)
    prompt = "Повторно проверить Excel и сохранить 365 отчётов"
    writer.page.locator("#saveImport").click()
    dialog, owner = writer.confirmations.find_dialog(prompt)
    writer.confirmations.answer(dialog, owner, prompt, 1)
    wait_for_text(
        writer.page, "#unifiedImportStatus", "Сохранено отчётов: 365", 120_000
    )
    with closing(
        sqlite3.connect(writer.personal_file.as_uri() + "?mode=ro", uri=True)
    ) as source:
        personal_before = list(source.iterdump())
    connect_shared(writer, folder, reports=366)
    before = generations(folder)
    page = writer.page
    page.locator("#personalTransferPreview").click()
    expect(page.locator("#personalTransferSummary")).to_contain_text(
        "Личная база: 365 отчётов"
    )
    rows = page.locator("#personalTransferList .personal-transfer-row")
    pager = page.locator("#personalTransferPager .sql-pager")
    expect(rows).to_have_count(50)
    for number, count, label in [("8", 15, "351–365 из 365"), ("1", 50, "1–50 из 365")]:
        pager.locator('[data-page-action="choose"]').click()
        pager.locator("[data-page-input]").fill(number)
        pager.locator('[data-page-action="apply"]').click()
        expect(pager.locator("[data-page-range]")).to_contain_text(label)
        expect(rows).to_have_count(count)
    page.locator("#personalTransferSelectAll").click()
    expect(page.locator("#personalTransferSummary")).to_contain_text(
        "выбрано: 25 из 25"
    )
    apply = page.locator("#personalTransferApply")
    prompt = "Добавить 25 отчётов в общую базу?"
    apply.click()
    dialog, owner = writer.confirmations.find_dialog(prompt)
    writer.confirmations.answer(dialog, owner, prompt, 2)
    expect(apply).to_be_enabled()
    assert generations(folder) == before
    apply.click()
    dialog, owner = writer.confirmations.find_dialog(prompt)
    writer.confirmations.answer(dialog, owner, prompt, 1)
    result = page.locator("#personalTransferResult")
    expect(result).to_contain_text("Перенесено отчётов: 25", timeout=120_000)
    reader.page.wait_for_function(
        """generation => window.unifiedUI.snapshot?.reports === 391
        && window.sharedWorkspace.state?.generation === generation + 1""",
        arg=previous_generation,
        timeout=120_000,
    )
    assert writer.state()["generation"] == previous_generation + 1
    after = generations(folder)
    assert len(after) == len(before) + 1 and all(
        after.get(name) == facts for name, facts in before.items()
    )
    snapshot = api(reader.page, "nativeSettingsBootstrap")
    totals = api(
        reader.page,
        "managementReportSummary",
        snapshot["revision"],
        {"report_type": "day"},
    )
    assert (totals["reports"], totals["rows"], totals["amount"]) == (391, 1564, 7820), (
        totals
    )
    backups = list(writer.root.rglob("shared-before-personal-transfer-*.sqlite3"))
    assert len(backups) == 1, backups
    with closing(sqlite3.connect(backups[0].as_uri() + "?mode=ro", uri=True)) as backup:
        assert backup.execute("PRAGMA integrity_check").fetchone() == ("ok",)
        assert backup.execute("SELECT COUNT(*) FROM reports").fetchone() == (366,)
    with closing(
        sqlite3.connect(writer.personal_file.as_uri() + "?mode=ro", uri=True)
    ) as source:
        assert list(source.iterdump()) == personal_before
    assert file_hash(workbook) == source_hash
    verify_shared_to_personal_transfer(writer, folder)
    return totals


def remove_test_snapshot(path):
    # A polling client can briefly open the snapshot without delete sharing.
    deadline = time.monotonic() + 10
    while True:
        try:
            path.unlink()
            return
        except PermissionError as error:
            if getattr(error, "winerror", None) != 32 or time.monotonic() >= deadline:
                raise
            time.sleep(0.2)


def verify_group_cleanup(writer, reader, root):
    before = api(writer.page, "nativeSettingsBootstrap")
    assert before["groups"] == 0
    totals = api(
        writer.page,
        "managementReportSummary",
        before["revision"],
        {"report_type": "day"},
    )
    works = api(
        writer.page,
        "unifiedManagementPage",
        before["revision"],
        "works",
        "",
        None,
        0,
        1,
    )["rows"]
    assert len(works) == 1 and works[0]["name"] == "Альфа", works
    saved = api(
        writer.page,
        "unifiedGroupSave",
        before["revision"],
        None,
        "cleanup-work",
        "Группа работ",
        [works[0]["name"]],
    )
    api(
        writer.page,
        "nativeSettingsEdit",
        saved["revision"],
        {"kind": "create_group", "id": "cleanup-empty", "name": "Пустая группа"},
    )
    snapshot = api(writer.page, "nativeSettingsBootstrap")
    assert snapshot["groups"] == 2
    prior = writer.page.evaluate(
        "window.__TAURI__.core.invoke('shared_workspace_status')"
    )
    previous_generation = prior["generation"]

    def wait_groups(client, groups, generation, revision=None):
        expected = {"generation": generation, "revision": revision, "groups": groups}
        expression = (
            f"window.sharedWorkspace.state?.available === true"
            f" && window.sharedWorkspace.state?.generation === {generation}"
            f" && window.unifiedUI.snapshot?.groups === {groups}"
        )
        if revision is not None:
            expression += f" && window.unifiedUI.snapshot?.revision === {revision}"
        # CDP polling also observes the background WebView when its animation
        # frames are throttled. Do not force the reader window to refresh.
        try:
            wait_for_app_state(
                client.page,
                expression,
                f"{client.name} observes shared groups",
                120_000,
            )
        except Exception as error:
            observed = client.page.evaluate("""() => ({
                available: window.sharedWorkspace.state?.available,
                generation: window.sharedWorkspace.state?.generation,
                revision: window.unifiedUI.snapshot?.revision,
                groups: window.unifiedUI.snapshot?.groups
            })""")
            raise AssertionError(
                f"{client.name}: expected {expected}, observed {observed}"
            ) from error

    # Direct fixture IPC writes do not refresh the local renderer as UI actions do.
    # The independent reader must observe both shared generations automatically.
    # Its private SQLite revision can include installation of its local settings.
    writer.page.evaluate("window.unifiedUI.refresh()")
    wait_groups(writer, 2, previous_generation, snapshot["revision"])
    wait_groups(reader, 2, previous_generation)
    backup = root / "before-group-cleanup.sqlite3"
    receipt = api(
        writer.page, "unifiedGroupsDelete", snapshot["revision"], None, 2, str(backup)
    )
    writer.page.evaluate("window.unifiedUI.refresh()")
    wait_groups(writer, 0, previous_generation + 1, receipt["revision"])
    wait_groups(reader, 0, previous_generation + 1)
    for client in (writer, reader):
        snapshot = api(client.page, "nativeSettingsBootstrap")
        assert snapshot["groups"] == 0
        after = api(
            client.page,
            "managementReportSummary",
            snapshot["revision"],
            {"report_type": "day"},
        )
        assert after == totals
    with closing(sqlite3.connect(backup.as_uri() + "?mode=ro", uri=True)) as source:
        assert source.execute("PRAGMA quick_check").fetchone() == ("ok",)
        settings = source.execute(
            "SELECT json FROM kv WHERE name='settings'"
        ).fetchone()[0]
        assert len(json.loads(settings)["groups"]) == 2
        assert source.execute("SELECT COUNT(*) FROM reports").fetchone() == (
            totals["reports"],
        )


def verify_explicit_reset(writer, peer, folder, root):
    def personal_reports(client):
        with closing(
            sqlite3.connect(client.personal_file.as_uri() + "?mode=ro", uri=True)
        ) as source:
            return source.execute("SELECT id,json FROM reports ORDER BY id").fetchall()

    def answer_reset(button_id):
        trigger.click()
        dialog, owner = writer.confirmations.find_dialog(prompt)
        writer.confirmations.answer(dialog, owner, prompt, button_id)

    def wait_generation(generation):
        for client in (writer, peer):
            client.page.wait_for_function(
                """generation => window.sharedWorkspace.state?.available
                && window.sharedWorkspace.state?.generation === generation
                && window.unifiedUI.snapshot?.reports === 0""",
                arg=generation,
                timeout=120_000,
            )

    original = generations(folder)
    initial = writer.state()["generation"]
    assert peer.state()["generation"] == initial
    personal_before = [personal_reports(client) for client in (writer, peer)]
    navigate(writer.page, "databases")
    trigger = writer.page.locator("#sharedWorkspaceReset")
    prompt = "Создать пустую общую базу в папке:"
    answer_reset(2)
    expect(trigger).to_be_enabled(timeout=30_000)
    assert generations(folder) == original

    answer_reset(1)
    wait_generation(initial + 1)
    after_reset = generations(folder)
    assert len(after_reset) == len(original) + 1
    assert all(after_reset.get(name) == facts for name, facts in original.items())

    retained = root / "shared-snapshots-before-recovery"
    retained.mkdir()
    for source in Path(folder).glob("analiz-generation-*.snapshot"):
        target = retained / source.name
        shutil.copyfile(source, target)
        assert file_hash(target) == after_reset[source.name]["sha256"]
        remove_test_snapshot(source)
    for client in (writer, peer):
        wait_for_app_state(
            client.page,
            "window.sharedWorkspace.state?.available === false",
            "All snapshots absent blocks automatic sync",
            60_000,
        )
    assert generations(folder) == {}
    answer_reset(1)
    wait_generation(initial + 2)
    assert len(generations(folder)) == 1
    assert generations(retained) == after_reset
    assert [personal_reports(client) for client in (writer, peer)] == personal_before


def startup_timings(client):
    timings = client.page.evaluate("""() => ({
        ...window.sharedWorkspace.state.startup,
        bootstrap_ms: performance.getEntriesByName('analiz-startup-bootstrap', 'measure')[0]?.duration,
        indexing_ms: performance.getEntriesByName('analiz-startup-indexing', 'measure')[0]?.duration
    })""")
    for phase in ("verification_ms", "checkout_ms", "bootstrap_ms", "indexing_ms"):
        assert 0 <= timings[phase] < float("inf"), (phase, timings)
    return {**timings, "ready_ms": client.ready_ms}


def measure_paging(page):
    navigate(page, "upload")
    page.locator("#unifiedUploadList").click()
    pager = page.locator("#unifiedReportsPager nav")
    expect(pager).to_have_attribute("data-sql-window", "0")
    expect(page.locator("#reports .report-record").first).to_have_attribute(
        "data-start", "2024-12-31"
    )
    probe = (
        Path(__file__).with_name("shared_report_paging.js").read_text(encoding="utf-8")
    )
    samples = []
    previous = 0
    for index in (1, 2, 3, 4, 5, 6, 7, 6, 5, 4):
        direction = "next" if index > previous else "previous"
        first_date = (date(2024, 12, 31) - timedelta(days=index * 50)).isoformat()
        trigger = pager.locator(f'[data-page-action="{direction}"]')
        trigger.evaluate(probe, {"index": index, "firstDate": first_date})
        trigger.click()
        wait_for_app_state(
            page,
            "window.reportPagingSample !== null",
            f"Render report page {index + 1}",
        )
        sample = page.evaluate("window.reportPagingSample")
        assert "error" not in sample and sample["ipc_count"] >= 1, sample
        samples.append(sample)
        previous = index
    return {
        "samples": samples,
        "summary": {
            key: {
                "median": median(row[key] for row in samples),
                "max": max(row[key] for row in samples),
            }
            for key in ("click_to_rows_ms", "render_ms", "sql_ipc_ms", "ipc_count")
        },
    }


def _connect_two_clients(a, b, folder, note):
    assert a.process.pid != b.process.pid and a.data != b.data
    connect_shared(a, folder, cancel_first=True)
    connect_shared(b, folder)
    # The new native report transfer must be visible only in the
    # connected team, and opening a preview never publishes a share.
    transfer_button = a.page.locator("#personalTransferPreview")
    expect(a.page.locator("#personalTransferPanel")).to_be_visible()
    transfer_button.click()
    expect(a.page.locator("#personalTransferSummary")).to_contain_text(
        "Личная база: 0 отчётов", timeout=90_000
    )
    expect(a.page.locator("#personalTransferApply")).to_be_disabled()
    assert not a.page.locator("#personalTransferList .personal-transfer-row").count()
    baseline = generations(folder)
    generation = a.state()["generation"]
    assert b.state()["generation"] == generation
    note(
        "two-independent-clients-connected",
        writer=a.state(),
        reader=b.state(),
        writerPid=a.process.pid,
        readerPid=b.process.pid,
        folder=str(folder),
    )
    return baseline, generation


def _import_year_with_cancellation(a, b, workbook, folder, baseline):
    preview_xlsx(a, workbook)
    save = a.page.locator("#saveImport")
    prompt = "Повторно проверить Excel и сохранить 366 отчётов"
    save.click()
    dialog, owner = a.confirmations.find_dialog(prompt)
    a.confirmations.answer(dialog, owner, prompt, 2)
    wait_for_text(a.page, "#unifiedImportStatus", "Сохранение отменено", 30_000)
    review = a.page.locator("#importReviewHeading")
    expect(review).to_be_visible(timeout=30_000)
    expect(review).to_be_focused(timeout=30_000)
    expect(save).to_be_enabled()
    assert a.state()["reports"] == b.state()["reports"] == 0
    assert generations(folder) == baseline, "Cancelled import published shared data"
    save.click()
    dialog, owner = a.confirmations.find_dialog(prompt)
    a.confirmations.answer(dialog, owner, prompt, 1)
    wait_for_text(a.page, "#unifiedImportStatus", "Сохранено отчётов: 366", 120_000)


def _check_automatic_update(a, b, folder, baseline, generation):
    started = time.monotonic()
    # Observe only. The test never invokes sync/refresh or clicks Retry on the reader.
    b.page.wait_for_function(
        """generation => window.unifiedUI.snapshot?.reports===366
                  && window.sharedWorkspace.state.generation>generation
                  && document.querySelector('#unifiedIndexStatus').textContent.includes('Общая база SQLite. Отчётов: 366')""",
        arg=generation,
        timeout=120_000,
    )
    a.page.wait_for_function(
        "generation => window.sharedWorkspace.state.generation>generation",
        arg=generation,
        timeout=30_000,
    )
    committed = generations(folder)
    assert a.state()["generation"] == generation + 1 == b.state()["generation"]
    assert len(committed) == len(baseline) + 1
    assert all(committed[name] == value for name, value in baseline.items()), (
        "An old generation changed"
    )
    assert summary(a) == summary(b)
    return committed, started


def _check_repeat_import(a, b, workbook, folder, committed, note):
    preview_xlsx(b, workbook)
    replacement = b.page.locator("#importPreview .kpi").filter(has_text="Замен")
    expect(replacement.locator("strong")).to_have_text("366")
    expect(b.page.locator("#replaceExisting")).not_to_be_checked()
    b.page.locator("#saveImport").click()
    wait_for_text(
        b.page,
        "#unifiedImportStatus",
        "Подтвердите найденные замены",
        30_000,
    )
    assert generations(folder) == committed
    assert summary(a) == summary(b)
    note(
        "repeat-source-is-replacement-not-duplicate",
        reader=b.state(),
        totals=summary(b),
    )


def _prepare_cold_launch(offline):
    offline.stop()
    cache = offline.data / "shared-runtime" / "shared-cache"
    assert cache.is_dir() and not list(cache.rglob("pending"))
    cache.rename(offline.root / "retained-before-cold-launch")


def _check_offline_reader(offline, folder, generation, committed, note):
    # This reader last saw the previous generation. A published while it was stopped.
    launch_databases = {}
    for scenario, port in (
        ("new-generation", 9237),
        ("cold", 9238),
        ("warm", 9239),
    ):
        offline.restart(366, port)
        state = offline.state()
        assert (
            state["available"]
            and not state["pending"]
            and state["generation"] == generation + 1
        ), state
        assert windows_path(state["folder"]) == windows_path(folder)
        database = require_private_database(
            api(offline.page, "info")["dataFile"], offline.data
        )
        launch_databases[scenario] = database
        if scenario == "cold":
            assert database != launch_databases["new-generation"], (
                "Expected a fresh local checkout"
            )
        if scenario == "warm":
            assert database == launch_databases["cold"], (
                "Expected reuse of the cold launch checkout"
            )
        note(
            "startup-" + scenario,
            topology="localhost-SMB",
            generation=state["generation"],
            reports=state["reports"],
            **startup_timings(offline),
        )
        if scenario == "new-generation":
            _prepare_cold_launch(offline)
    offline.page.bring_to_front()
    note(
        "ten-report-page-clicks",
        topology="localhost-SMB",
        **measure_paging(offline.page),
    )
    offline.stop()
    assert generations(folder) == committed, "Measurements changed the shared snapshots"


def _reopen_shared_clients(a, b, folder, generation, committed, output, note):
    startup = {}
    for client, port in ((a, 9234), (b, 9235)):
        launch_ms = client.restart(366, port)
        timings = startup_timings(client)
        startup[client.name] = {**timings, "launch_ms": launch_ms}
    for client in (a, b):
        state = client.state()
        assert (
            state["mode"] == "shared" and state["available"] and not state["pending"]
        ), state
        assert windows_path(state["folder"]) == windows_path(folder), state
        assert state["generation"] == generation + 1, state
        summary(client)
        require_private_database(api(client.page, "info")["dataFile"], client.data)
        with closing(
            sqlite3.connect(client.personal_file.as_uri() + "?mode=ro", uri=True)
        ) as personal:
            assert personal.execute("SELECT COUNT(*) FROM reports").fetchone() == (
                0,
            ), "Shared writes leaked into personal DB"
        client.page.screenshot(
            path=str(output / ("shared-smb-" + client.name + "-reopened.png"))
        )
    assert generations(folder) == committed, (
        "Reopen modified an immutable shared generation"
    )
    note(
        "both-clients-reopened-in-persisted-shared-workspace",
        writer=a.state(),
        reader=b.state(),
        startup=startup,
    )


def _disconnect_reader(a, b, folder, committed, note):
    navigate(b.page, "databases")
    trigger = b.page.locator("#sharedWorkspaceDisconnect")
    prompt = "Перейти в личную базу на этом компьютере? Отчёты останутся в своих базах. Автоимпорт из папки в этом сеансе остановится."
    b.confirmations.cancel_only(trigger, prompt)
    assert b.state()["mode"] == "shared" and summary(b)["reports"] == 366
    trigger.click()
    dialog, owner = b.confirmations.find_dialog(prompt)
    b.confirmations.answer(dialog, owner, prompt, 1)
    # Successful disconnect retires the private shared checkout. Verify both
    # surviving databases rather than reopening that old temporary file.
    wait_for_app_state(
        b.page,
        "window.sharedWorkspace.state?.mode==='personal' && !window.sharedWorkspace.busy && window.unifiedUI.snapshot?.reports===0",
        "Return the reader to its original personal database",
    )
    assert windows_path(api(b.page, "info")["dataFile"]) == windows_path(
        b.personal_file
    )
    assert a.state()["mode"] == "shared" and generations(folder) == committed
    assert summary(a)["reports"] == 366
    assert api(b.page, "nativeSettingsBootstrap")["reports"] == 0
    note("reader-returned-to-original-empty-personal-base")


def _check_shared_year(root, folder, output, open_client, note):
    workbook = folder / "synthetic-shared-year.xlsx"
    workbook.write_bytes(wide_xlsx(2024))
    source_hash = file_hash(workbook)
    a = open_client("client-a", "a", 9231)
    b = open_client("client-b", "b", 9232)
    baseline, generation = _connect_two_clients(a, b, folder, note)
    offline = open_client("perf-reader", "perf-reader", 9236)
    connect_shared(offline, folder)
    assert offline.state()["generation"] == generation
    offline.stop()
    _import_year_with_cancellation(a, b, workbook, folder, baseline)
    committed, started = _check_automatic_update(a, b, folder, baseline, generation)
    assert file_hash(workbook) == source_hash
    a.page.screenshot(path=str(output / "shared-smb-writer-imported.png"))
    b.page.screenshot(path=str(output / "shared-smb-reader-automatic.png"))
    note(
        "reader-updated-without-test-refresh",
        seconds=time.monotonic() - started,
        writer=a.state(),
        reader=b.state(),
        generations=committed,
        totals=summary(b),
    )
    _check_repeat_import(a, b, workbook, folder, committed, note)
    _check_offline_reader(offline, folder, generation, committed, note)
    _reopen_shared_clients(a, b, folder, generation, committed, output, note)
    _disconnect_reader(a, b, folder, committed, note)
    totals = verify_personal_transfer(b, a, folder, root, generation + 1)
    note(
        "selected-personal-reports-transferred-with-verified-backup",
        totals=totals,
    )
    verify_group_cleanup(b, a, root)
    note("group-cleanup-synced-once-with-verified-backup-and-unchanged-totals")
    verify_explicit_reset(b, a, folder, root)
    note(
        "explicit-reset-retains-snapshots-and-recovers-same-path-for-two-clients",
        writer=b.state(),
        reader=a.state(),
    )


def _check_shared_parts(root, folder, playwright, executable, output, note):
    parts_folder = folder / "f32-isolated"
    parts_folder.mkdir()

    def observe_legacy(writer):
        assert (
            observer.process.pid != writer.process.pid and observer.data != writer.data
        )
        connect_shared(observer, parts_folder, reports=1)
        state = observer.state()
        assert state["generation"] == 1 and not state["pending"], state
        reports = api(
            observer.page,
            "managementReportWindow",
            state["revision"],
            {"report_type": "week"},
            0,
            50,
        )
        assert reports["total_rows"] == 1, reports
        report = reports["rows"][0]
        assert (report["start"], report["end"], report["amount"]) == (
            "2024-01-01",
            "2024-01-07",
            9000,
        ), report
        note(
            "f32-weekly-generation-visible-to-fresh-observer",
            state=state,
            period=[report["start"], report["end"]],
            amount=report["amount"],
        )

    with (
        InstalledClient(
            playwright,
            executable,
            root / "f32-client",
            "f32",
            9241,
            output,
        ) as client,
        InstalledClient(
            playwright,
            executable,
            root / "f32-observer",
            "f32-observer",
            9243,
            output,
        ) as observer,
    ):
        check_f32_share(
            client,
            observer,
            parts_folder,
            connect_shared,
            native_select,
            generations,
            note,
            observe_legacy,
            require_private_database,
        )


def run():
    if sys.platform != "win32" or os.environ.get("GITHUB_ACTIONS") != "true":
        raise RuntimeError("Run only on an isolated Windows GitHub Actions runner")
    output = ROOT / "tauri/test-artifacts"
    output.mkdir(exist_ok=True)
    installers = list(
        (ROOT / "tauri/src-tauri/target/release/bundle/nsis").glob("*.exe")
    )
    assert len(installers) == 1, "Expected one separately compiled GUI installer"
    preserved = output / "setup.exe"
    assert preserved.is_file() and file_hash(preserved) != file_hash(installers[0]), (
        "Do not run the distributable build"
    )
    proof = {
        "status": "running",
        "guiSha256": file_hash(installers[0]),
        "ciCheckoutSha": subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=ROOT, text=True
        ).strip(),
        "steps": [],
    }
    record = output / "shared-smb-proof.json"

    def note(step, **values):
        proof["steps"].append({"step": step, **values})
        record.write_text(
            json.dumps(proof, ensure_ascii=False, indent=2), encoding="utf-8"
        )

    try:
        with windows_test_workspace(os.environ.get("RUNNER_TEMP")) as root:
            root = Path(root)
            destination = root / "installed"
            installer_env = dict(
                os.environ,
                ANALIZ_SMOKE_DATA_ROOT=str(root / "installer-data"),
                ANALIZ_SMOKE_CDP_PORT="9233",
                WEBVIEW2_USER_DATA_FOLDER=str(root / "installer-webview"),
            )
            subprocess.run(
                [str(installers[0]), "/S", "/D=" + str(destination)],
                env=installer_env,
                check=True,
                timeout=240,
            )
            executables = list(destination.rglob("analiz-rabot-tauri.exe"))
            assert len(executables) == 1
            # NSIS can autostart only this freshly installed test binary.
            stop_installer_autostart(executables[0])
            with (
                smb_workspace(root) as folder,
                sync_playwright() as playwright,
                ExitStack() as clients,
            ):

                def open_client(directory, name, port):
                    return clients.enter_context(
                        InstalledClient(
                            playwright,
                            executables[0],
                            root / directory,
                            name,
                            port,
                            output,
                        )
                    )

                _check_shared_year(root, folder, output, open_client, note)
                _check_shared_parts(
                    root, folder, playwright, executables[0], output, note
                )
        # windows_test_workspace has now released its profile-specific workers.
        for port in (9231, 9232, 9234, 9235, 9236, 9237, 9238, 9239, 9241, 9242, 9243):
            wait_for_webview_shutdown(port)
        proof["status"] = "passed"
        record.write_text(
            json.dumps(proof, ensure_ascii=False, indent=2), encoding="utf-8"
        )
    except BaseException as error:
        proof["status"] = "failed"
        proof["error"] = type(error).__name__ + ": " + str(error)
        record.write_text(
            json.dumps(proof, ensure_ascii=False, indent=2), encoding="utf-8"
        )
        raise


if __name__ == "__main__":
    try:
        run()
    except BaseException as error:
        output = ROOT / "tauri/test-artifacts"
        output.mkdir(exist_ok=True)
        detail = type(error).__name__ + ": " + str(error)
        if isinstance(error, subprocess.CalledProcessError) and error.stderr:
            stderr = (
                error.stderr.decode("utf-8", errors="replace")
                if isinstance(error.stderr, bytes)
                else error.stderr
            )
            detail += "\n" + stderr[-4000:]
        (output / "shared-smb-error.txt").write_text(detail, encoding="utf-8")
        raise
