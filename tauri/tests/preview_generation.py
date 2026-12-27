"""Installed Preview generation transport. All workspaces are disposable."""
from contextlib import contextmanager
from pathlib import Path
from statistics import median
import ctypes
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time

from playwright.sync_api import expect, sync_playwright
from preview_webview import connection, wait_for_webview_page
from windows_smoke import wait_for_app_state


def fixture():
    # The same Rust fixture and migration used for the storage tests. Only the
    # Rust process creates a stand. No path or grant is provided by a WebView.
    run = subprocess.run(
        ["cargo", "test", "--locked", "--manifest-path", "tauri/storage-core/Cargo.toml",
         "--lib", "provision_installed_generation_fixture", "--", "--nocapture"],
        env=dict(os.environ, ANALIZ_TEST_EXPORT_V2="temporary-install",
                 CARGO_PROFILE_TEST_DEBUG="0", CARGO_INCREMENTAL="0"),
        stdout=subprocess.PIPE, encoding="utf8", check=True, timeout=900,
    )
    assert "1 passed; 0 failed; 0 ignored" in run.stdout
    receipt, = re.findall(r"ANALIZ_FIXTURE=([^\r\n]+)", run.stdout)
    data = json.loads(receipt)
    root = Path(data["root"]).resolve(strict=True)
    assert root.parent == Path(tempfile.gettempdir()).resolve(strict=True)
    assert re.fullmatch("analiz-db15-[a-zA-Z0-9]{6,}", root.name)
    assert data["database"] == [51]*16 and data["epoch"] == 12
    assert re.fullmatch("[a-f0-9]{64}", data["pin"])
    return root, data["pin"]


def desktop_share(exchange):
    # share() uses the leaf name as the UNC name. Only the backing directory
    # changes between the completed installer test and the two-profile test.
    return exchange / "two-days" / exchange.name


def share(root, start):
    assert os.environ.get("GITHUB_REPOSITORY") == "v2029944-ui/analiz"
    assert os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted"
    assert os.environ.get("GITHUB_ACTIONS") == "true"
    path = root / "transport"
    assert path.resolve(strict=True) == path
    script = r"""
    $ErrorActionPreference='Stop'
    $name=$env:ANALIZ_DISPOSABLE_SHARE
    $folder=$env:ANALIZ_DISPOSABLE_PATH
    if($env:ANALIZ_DISPOSABLE_ACTION -eq 'start'){
        $who=[System.Security.Principal.WindowsIdentity]::GetCurrent().Name
        New-SmbShare -Name $name -Path $folder -FullAccess $who | Out-Null
    }
    $share=Get-SmbShare -Name $name
    if($share.Path -ine $folder){throw 'Unexpected backing directory'}
    if($env:ANALIZ_DISPOSABLE_ACTION -eq 'stop'){
        Remove-SmbShare -Name $name -Force -Confirm:$false
    }
    """
    subprocess.run(["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", script],
                   env=dict(os.environ, ANALIZ_DISPOSABLE_SHARE=root.name,
                            ANALIZ_DISPOSABLE_PATH=str(path),
                            ANALIZ_DISPOSABLE_ACTION="start" if start else "stop"),
                   check=True, timeout=60)


def status(page):
    return page.evaluate("window.__TAURI__.core.invoke('shared_workspace_status')")


def details(page):
    return page.evaluate("""async () => {
      const invoke = window.__TAURI__.core.invoke;
      const status = await invoke('shared_workspace_status');
      return await invoke('smoke_generation', {action:'state', workspaceToken:status.workspace_token});
    }""")


def ready(page):
    expect(page.locator("#generationPanel")).to_have_attribute("aria-busy", "false", timeout=30000)


def press(page, key):
    page.locator("#generation" + key).click(timeout=10000)
    ready(page)


def totals(page, current):
    ready(page)
    observed = status(page)
    if not observed.get("available"):
        message = page.locator("#generationStatus").inner_text()
        raise AssertionError(("generation unavailable", observed.get("error"), message[:400]))
    expect(page.locator("#generationDay")).to_have_attribute("data-amount", str(current))
    expect(page.locator("#generationNext")).to_have_attribute("data-amount", "60")
    row = details(page)
    assert row["connected"] and row["day"] == current and row["next"] == 60
    return row["counts"]


def deny(page, name, args):
    rejected = page.evaluate("""async ([cmd,args])=>{
      try { await window.__TAURI__.core.invoke(cmd,args); return false; }
      catch (e) { return String(e); }
    }""", [name, args])
    assert rejected and "not found" not in rejected.lower(), (name, rejected)


def preview(page):
    choices = page.locator("#generationSources input")
    expect(choices).to_have_count(2)
    choices.first.check()
    press(page, "Preview")
    expect(page.locator("#generationCancel")).to_be_visible()
    assert details(page)["pending"]["selected"] == choices.first.input_value()


def confirm(page):
    expect(page.locator("#generationApply")).to_be_disabled()
    checks = page.locator("#generationReview input")
    assert checks.count() >= 2
    for box in checks.all():
        box.check()
    press(page, "Apply")


def close(process):
    user = ctypes.windll.user32
    def shutdown(window, _):
        pid = ctypes.c_ulong()
        user.GetWindowThreadProcessId(ctypes.c_void_p(window), ctypes.byref(pid))
        if pid.value == process.pid:
            name = ctypes.create_unicode_buffer(256)
            user.GetClassNameW(ctypes.c_void_p(window), name, len(name))
            title = ctypes.create_unicode_buffer(256)
            user.GetWindowTextW(ctypes.c_void_p(window), title, len(title))
            if title.value.startswith("Анализ работ") or name.value == "Tauri Window" or name.value.startswith("taoWindow"):
                user.PostMessageW(ctypes.c_void_p(window), 0x10, 0, 0)
        return True
    callback = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)(shutdown)
    user.EnumWindows(callback, 0)
    assert process.wait(timeout=20) == 0


@contextmanager
def client(driver, binary, root, pin, role, network):
    home = root / role
    with socket.socket() as local:
        local.bind(("127.0.0.1", 0))
        port = local.getsockname()[1]
    env = dict(os.environ, ANALIZ_SMOKE_DATA_ROOT=str(home), ANALIZ_SMOKE_CDP_PORT=str(port),
               WEBVIEW2_USER_DATA_FOLDER=str(home / "web"), ANALIZ_GENERATION_PIN=pin)
    env.pop("ANALIZ_SMOKE_PERSONAL_V2", None)
    env.pop("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", None)
    env.pop("ANALIZ_GENERATION_SMB", None)
    if network:
        env["ANALIZ_GENERATION_SMB"] = "loopback"
    started = time.perf_counter()
    process = subprocess.Popen([binary], cwd=binary.parent, env=env)
    browser = None
    try:
        browser = connection(driver, port, process)
        page = wait_for_webview_page(browser)
        page.set_default_timeout(12000)
        wait_for_app_state(page, "window.appReady", f"{role} application startup", timeout_ms=12000)
        if not page.evaluate("window.appReady"):
            raise AssertionError(page.locator("body").inner_text()[:650])
        ready(page)
        elapsed = (time.perf_counter() - started)*1000
        state = status(page)
        assert state["mode"] == "isolated" and not state.get("folder")
        assert not state["personal_database_path"]
        assert details(page)["writable"] == (role != "reader")
        yield page, elapsed
        browser.close()
        browser = None
        close(process)
    finally:
        if browser:
            browser.close()
        if process.poll() is None:
            process.terminate()
            process.wait(timeout=20)
        # Do not retain a whole WebView2 cache for each repetition.
        profile = home / f"webview-profile-{port}"
        if profile.exists() and profile.resolve() == profile:
            shutil.rmtree(profile, ignore_errors=True)


def exercise(driver, binary, root, pin, network, repeats):
    def app(role):
        return client(driver, binary, root, pin, role, network)
    with app("writer") as (w, first_w), app("reader") as (r, first_r):
        for page, role, ms in [(w, "writer", first_w), (r, "reader", first_r)]:
            counts = totals(page, 160)
            assert counts["first_imports"] == 1 and counts["data_read"] > 0, counts
            print("First start", role, round(ms, 2), "ms",
                  "payload", counts["data_read"], "metadata", counts["meta_read"], flush=True)
        token = status(r)["workspace_token"]
        deny(r, "shared_workspace_sync", {"workspaceToken": "stale"})
        deny(r, "open_database_folder", {"shared": True, "workspaceToken": token})
        expect(r.locator("#generationPreview")).to_be_disabled()
        # Denial must be native, even when a renderer ignores a disabled button.
        book = {"workspaceToken": token, "source": "input.xlsx",
                "sourceId": w.locator("#generationSources input").first.input_value(),
                "options": {"kind": "legacy", "options": {
                    "sheet": "xl/worksheets/sheet1.xml", "kind": "day", "start": "2024-01-06",
                    "periodDates": ["2024-01-06"],
                    "organizations": ["СМУ16", "АВТО", "ТРАК", "ЦЕНТР"],
                    "mappings": [{"header_row": 1, "work_col": 1, "count_col": 2, "amount_col": 3}]}}}
        deny(r, "native_parts_import_preview", book)
        deny(w, "native_parts_import_preview", dict(book, source="../input.xlsx",
                                                     workspaceToken=status(w)["workspace_token"]))
        assert not status(w)["pending"] and not status(r)["pending"]
        preview(w)
        press(w, "Cancel")
        assert not status(w)["pending"]
        totals(w, 160)
        preview(w)
    # Persistence of an unconfirmed review is not permission to write.
    with app("writer") as (w, _):
        assert status(w)["pending"]
        press(w, "Cancel")
        totals(w, 160)
    with app("writer") as (w, _), app("reader") as (r, _), app("peer") as (peer, _):
        old = status(w)["workspace_token"]
        preview(w)
        preview(peer)
        confirm(w)
        wc = totals(w, 190)
        assert wc["root_commits"] == 1 and wc["data_written"] > 0 and not wc["first_imports"], wc
        deny(w, "smoke_generation", {"action": "state", "workspaceToken": old})
        confirm(peer)
        assert status(peer)["pending"]
        press(peer, "Cancel")
        press(peer, "Sync")
        assert totals(peer, 190)["root_commits"] == 0
        totals(r, 160)
        press(r, "Sync")
        rc = totals(r, 190)
        assert not rc["first_imports"] and 0 < rc["data_read"] == wc["data_written"], (rc, wc)
        assert not rc["data_written"]
        print("F32 160 -> 190; neighbour 60; writer/reader payload",
              wc["data_written"], rc["data_read"], flush=True)
        assert not totals(peer, 190)["root_commits"]
        press(r, "Disconnect")
        deny(r, "shared_workspace_connect", {"folder": "arbitrary", "workspaceToken": status(r)["workspace_token"]})
        press(r, "Connect")
        totals(r, 190)
        if network:
            share(root, False)
            try:
                press(r, "Sync")
                assert not status(r)["available"]
                print("Temporary SMB share offline detected", flush=True)
            finally:
                share(root, True)
            press(r, "Sync")
            totals(r, 190)
    trace = []
    for n in range(repeats):
        for role in ("writer", "reader"):
            with app(role) as (page, ms):
                counts = totals(page, 190)
                for field in ("data_read", "data_written", "data_files_read", "data_files_written",
                              "rows_written", "rows_removed",
                              "pages", "day_indexes", "first_imports", "root_commits"):
                    assert counts[field] == 0, (n, role, field, counts)
                trace.append((role, round(ms, 2), counts["meta_read"], counts["service_files_read"]))
        if n % 10 == 0:
            print("Restart pairs:", n+1, flush=True)
    for role in ("writer", "reader"):
        times = sorted(t for r, t, *_ in trace if r == role)
        print(role, len(times), "cold process ms median", median(times), "p95", times[(95*len(times)-1)//100],
              "payload 0; metadata", sum(i[2] for i in trace if i[0] == role), flush=True)
    return trace


def run(binary, network, repeats, output):
    if not __debug__ or os.name != "nt":
        raise RuntimeError("Requires Windows and checks enabled")
    root, pin = fixture()
    try:
        if network:
            # Keep the locked database one level below the UNC share root,
            # exactly as in the Rust exchange-volume tests. Share no profiles.
            source = root / "new"
            assert source.resolve(strict=True) == source and source.is_dir()
            parent = root / "transport"
            parent.mkdir()
            assert parent.resolve(strict=True) == parent
            source.rename(parent / "new")
            share(root, True)
        try:
            with sync_playwright() as driver:
                trace = exercise(driver, binary, root, pin, network, repeats)
        finally:
            if network:
                share(root, False)
        assert len(trace) == repeats * 2
        receipt = {k: os.environ.get(k) for k in ("GITHUB_SHA", "GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT")}
        output.write_text(json.dumps({"network": network, "samples": trace, **receipt}), encoding="utf8")
    finally:
        # WebView2 can release the BrowserMetrics handle shortly after the
        # window process has exited. Bound cleanup without hiding any failure.
        for attempt in range(31):
            if root.parent != Path(tempfile.gettempdir()).resolve() or root.resolve() != root:
                raise RuntimeError("Unexpected profile location")
            try:
                shutil.rmtree(root)
                break
            except OSError as error:
                if attempt == 30 or getattr(error, "winerror", None) not in (5, 32, 145):
                    raise
                time.sleep(0.2)


if __name__ == "__main__":
    if os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted":
        raise RuntimeError("Disposable hosted Windows required")
    binary = Path(sys.argv[1]).resolve(strict=True)
    run(binary, True, 100, Path(sys.argv[2]))
    # Independently exercise the actual desktop workspace (no role injection).
    import preview_desktop
    exchange = Path(os.environ["RUNNER_TEMP"]).resolve() / "analiz-upgrade-fixture"
    desktop = desktop_share(exchange)
    share(desktop, True)
    try:
        preview_desktop.exercise(binary, exchange)
    finally:
        share(desktop, False)
