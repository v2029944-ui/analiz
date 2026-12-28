"""Disposable hosted VM only. Use the existing Preview UIA and native dialog drivers."""
from contextlib import closing, contextmanager
import json
import os
from pathlib import Path
import shutil
import sqlite3

from prepare import BRIDGE, NEXT, digest, insist

OFFER = f"Доступна версия {NEXT} (установлена {BRIDGE})."
PROMPT = f"Скачать и установить версию {NEXT}?"
CHECK_BUTTON = "$null = Find-PreviewControl 'Проверить обновления' 'Button' 30 -Ready"
CHECK_TCP = r"""
Import-Module NetTCPIP -ErrorAction Stop
if (@(Get-NetTCPConnection -ErrorAction Stop | Where-Object {
    $_.OwningProcess -eq $app.Id -and $_.RemotePort -gt 0 -and
    ![System.Net.IPAddress]::IsLoopback([System.Net.IPAddress]::Parse($_.RemoteAddress))
}).Count) { throw 'Unexpected non-loopback connection from the tested process' }
"""
ERRORS = {
    "issuer": "Не удалось проверить обновления:",
    "asset-issuer": "Обновление не установлено:",
    "address": "Неверная версия или адрес установщика Preview.",
    "signer": "The signature verification failed",
    "bytes": "The signature verification failed",
    "version": f"The update was signed for version {BRIDGE} but the update endpoint announced version {NEXT}.",
}
WAIT_ERROR = r"""
$end = (Get-Date).AddSeconds(40)
$text = [System.Windows.Automation.PropertyCondition]::new(
    $element::ControlTypeProperty, [System.Windows.Automation.ControlType]::Text)
do {
    $app.Refresh()
    if ($app.HasExited) { throw 'Preview exited during a negative test' }
    $window = $element::FromHandle($app.MainWindowHandle)
    try {
        foreach ($node in $window.FindAll($scope, $text)) {
            $name = $node.Current.Name
            if ($name.StartsWith($prefix) -and $name.Contains($reason)) {
                $null = Find-PreviewControl 'Проверить обновления' 'Button' 20 -Ready
                if ($prefix -eq 'Не удалось проверить обновления:') {
                    $offer = [System.Windows.Automation.PropertyCondition]::new($element::NameProperty, 'Обновить')
                    if ($window.FindFirst($scope, $offer)) { throw 'Unexpected offer' }
                }
                return
            }
        }
    } catch [System.Windows.Automation.ElementNotAvailableException] {}
    Start-Sleep -Milliseconds 200
} while ((Get-Date) -lt $end)
throw 'Expected rejection did not appear'
"""


@contextmanager
def settings(ui, exe, version, set_size=False, handoff_expected=False):
    process = ui.start(exe)
    try:
        ui.check_window(process.pid, version, set_size)
        ui.controls(process.pid, CHECK_TCP)
        yield process
    except BaseException as primary:
        if process.poll() is None:
            try:
                ui.close(process)
            except Exception as secondary:
                primary.add_note(f"Could not close own Preview process: {type(secondary).__name__}")
        raise
    else:
        if process.poll() is None:
            ui.close(process)
        else:
            insist(handoff_expected and process.returncode == 0, "Unexpected application exit")


def designer(ui, exe, expected, store, previous=None):
    # A clean personal installation has no shared selection to park or restore.
    if previous is None:
        insist(not store.exists(), "Unexpected designer database")
    for create in ((True, False) if previous is None else (False,)):
        with ui.desktop(exe, expected) as pid:
            ui.controls(pid, "Test-PreviewDesigner " + ("$true" if create else "$false"))
        projection = store / "cache/projection.sqlite3"
        with closing(sqlite3.connect(projection.as_uri() + "?mode=ro", uri=True)) as db:
            assert db.execute("PRAGMA integrity_check").fetchall() == [("ok",)]
            assert not db.execute("PRAGMA foreign_key_check").fetchall()
            assert db.execute("SELECT COUNT(*) FROM pending").fetchone() == (0,)
            (state,) = db.execute("SELECT database_id, epoch, revision, head, registry FROM state")
            catalog = json.loads(state[-1])
            assert [s["name"] for s in catalog["sources"]] == ["Тестовый источник"]
            classic, custom = catalog["views"]
            assert classic["classic"] and not custom["classic"]
            assert custom["name"] == "Тестовая выработка" and len(custom["versions"]) == 1
            if create:
                previous = state
            else:
                assert previous == state
    return previous


def confirm(ui, process, db, accept):
    dialog = ui.NativeConfirmations(process.pid, db)
    ui.controls(process.pid, f"Test-PreviewOffer '{OFFER}' $true")
    hwnd, owner = dialog.find_dialog(PROMPT)
    dialog.answer(hwnd, owner, PROMPT, 1 if accept else 2)


def rejection(ui, server, process, db, name):
    pid = process.pid
    server.begin(name)
    if name == "issuer":
        ui.controls(pid, "Invoke-PreviewButton 'Проверить обновления'")
    else:
        confirm(ui, process, db, name != "cancel")
    if name == "cancel":
        ui.controls(pid, CHECK_BUTTON + f"\n$null = Find-PreviewControl '{OFFER}' ''")
    else:
        prefix = ERRORS["issuer" if name == "issuer" else "asset-issuer"]
        ui.controls(pid, f"$prefix='{prefix}'\n$reason='{ERRORS[name]}'\n" + WAIT_ERROR)
    server.finish()
    if name != "cancel":
        # Confirm a new check works in this exact process after the error.
        server.begin("retry")
        ui.controls(pid, "Invoke-PreviewButton 'Проверить обновления'\n"
                    f"$null = Find-PreviewControl '{OFFER}' '' 40\n" + CHECK_BUTTON)
        server.finish()
    insist(process.poll() is None and ui.installed_window() == pid, "Unexpected process change")
    ui.controls(pid, CHECK_TCP)


def handoff(ui, server, process, db, exe, expected):
    server.begin("upgrade")
    confirm(ui, process, db, True)
    # A localhost download can otherwise beat the native dialog driver's
    # postcondition that its owner is re-enabled before the old process exits.
    server.rpc("confirmed")
    insist(process.wait(timeout=180) == 0, "Bridge handoff failed")
    pid = ui.installed_window()
    try:
        insist(pid != process.pid and digest(exe) == expected, "Wrong restart PID or executable")
        ui.check_window(pid, NEXT)
        ui.controls(pid, CHECK_TCP)
        server.finish()
    finally:
        # The driver holds a handle before close and waits for a real exit code of 0.
        ui.controls(pid, "Close-PreviewWindow")
    return {"fromPid": process.pid, "restartPid": pid, "fromExit": 0, "restartExit": 0}


def exercise(ui, server, root, profile, previous, setup15, apps):
    insist(__debug__ and ui.BRIDGE == BRIDGE and ui.PREVIOUS == "2.0.0-preview.13",
           "Unexpected upgrade driver")
    dest = root / "preview-upgrade"
    exe = dest / "analiz-rabot-preview.exe"
    db = profile / "reports.sqlite3"
    store = Path(os.environ["LOCALAPPDATA"]) / "local.analiz.rabot.tauri.preview.ab/managed-reports"
    exchange = root / "analiz-upgrade-fixture"
    exchange.mkdir()
    revision = ui.fixture(root, "seed")
    profile.mkdir(exist_ok=False)
    shutil.copyfile(exchange / "seed.sqlite3", db)
    backup = exchange / "before-upgrade.sqlite3"
    ui.install(previous, dest, ui.PIN)
    initial = digest(exe)
    with settings(ui, exe, ui.PREVIOUS, set_size=True):
        server.quiet()
    ui.verify(root, db, revision, keep=backup)
    reserved = digest(backup)
    server.quiet()
    insist(len({initial, apps[15], apps[16]}) == 3, "Expected three distinct programs")

    def verify(number):
        insist(digest(exe) == apps[number] and digest(backup) == reserved, "App or backup changed")
        ui.verify(root, db, revision)
        server.quiet()

    ui.install(setup15, dest, server.proofs[15]["sha256"])
    insist(digest(exe) == apps[15], "Bridge install does not match the build")
    with settings(ui, exe, BRIDGE):
        server.quiet()
    verify(15)
    prior = designer(ui, exe, apps[15], store)
    verify(15)
    rejected = []
    for name in (*ERRORS, "cancel"):
        with settings(ui, exe, BRIDGE) as process:
            rejection(ui, server, process, db, name)
        verify(15)
        rejected.append({"case": name, "pid": process.pid, "exit": 0, "revision": revision})

    with settings(ui, exe, BRIDGE, handoff_expected=True) as source:
        transition = handoff(ui, server, source, db, exe, apps[16])
    verify(16)
    with settings(ui, exe, NEXT) as final:
        server.begin("current")
        ui.controls(final.pid, "Test-PreviewOffer 'Установлена актуальная версия.' $false")
        server.finish()
    designer(ui, exe, apps[16], store, prior)
    ui.verify(root, backup, revision)
    verify(16)
    return {"versions": [ui.PREVIOUS, BRIDGE, NEXT], "installed": {13: initial, **apps},
            "handoff": transition, "independentPid": final.pid, "rejections": rejected,
            "revision": revision, "backupSha256": reserved, "integrity": True, "foreignKeys": True,
            "reports": 2, "amounts": [130, 60, 190], "groupAndMember": True, "settings": True,
            "scalePercent": 90, "designerUnchanged": True, "nonLoopbackAtSamples": 0,
            "scope": "synthetic personal only"}
