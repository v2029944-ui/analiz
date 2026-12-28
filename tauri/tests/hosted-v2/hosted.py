"""Manual entry point for a fresh, separately approved GitHub-hosted Windows VM only."""
import argparse
import ctypes
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import traceback

HERE = Path(__file__).resolve().parent
REPO = "v2029944-ui/analiz"
PREVIOUS_HASH = "17d84f2db920902f3885e8fe227094aeca625f192dc6fe95e0ddea9ca2c0aa46"
IDENTIFIER = "local.analiz.rabot.tauri.preview.ab"
REQUIRED = {"GITHUB_ACTIONS": "true", "CI": "true", "GITHUB_REPOSITORY": REPO,
            "GITHUB_EVENT_NAME": "workflow_dispatch", "RUNNER_ENVIRONMENT": "github-hosted",
            "RUNNER_OS": "Windows", "RUNNER_ARCH": "X64"}


def authorize(env, commit):
    if not __debug__ or os.name != "nt" or not re.fullmatch("[0-9a-f]{40}", commit):
        raise RuntimeError("Requires Windows, enabled assertions and a reviewed commit")
    if any(env.get(key) != expected for key, expected in REQUIRED.items()):
        raise RuntimeError("Only a manual job on an isolated GitHub-hosted Windows x64 runner")
    if (env.get("GITHUB_SHA") != commit
            or not re.fullmatch(r"[1-9]\d*", env.get("GITHUB_RUN_ID", ""))
            or not re.fullmatch(r"[1-9]\d*", env.get("GITHUB_RUN_ATTEMPT", ""))
            or not env.get("GITHUB_REF", "").startswith("refs/heads/")
            or not env.get("GITHUB_WORKFLOW_REF", "").startswith(
                REPO + "/.github/workflows/preview-v2-smoke.yml@refs/heads/")
            or env["GITHUB_WORKFLOW_REF"].split("@", 1)[1] != env["GITHUB_REF"]):
        raise RuntimeError("Expected a dedicated approved fixture run")
    if any(env.get(k) for k in ("WEBVIEW2_USER_DATA_FOLDER", "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
                                "ANALIZ_SMOKE_DATA_ROOT", "CARGO_TARGET_DIR", "TEST_CHANNEL")):
        raise RuntimeError("Unexpected diagnostic settings")


def git(root, *args):
    return subprocess.check_output(["git", *args], cwd=root, timeout=45)


def fresh_copy(repo, temp, commit):
    if git(repo, "rev-parse", "HEAD").decode().strip() != commit or git(
            repo, "status", "--porcelain", "--untracked-files=all").strip():
        raise RuntimeError("Expected a clean immutable checkout")
    relative = [Path(p.decode("utf8")) for p in git(repo, "ls-files", "-z").split(b"\0") if p]
    for name in ("hosted.py", "stand.py", "feed.cjs", "prepare.py", "desktop.py"):
        if (HERE / name).relative_to(repo) not in relative:
            raise RuntimeError("Driver outside the reviewed source tree")
    temp.mkdir()
    for name in relative:
        source = repo / name
        dest = temp / "src" / name
        if (name.is_absolute() or ".." in name.parts or not source.is_file()
                or source.is_symlink() or source.resolve() != source):
            raise RuntimeError("Unreviewed file type in checkout")
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, dest)


def fresh_profile(ui, root):
    home = Path(os.environ["USERPROFILE"]).resolve(strict=True)
    docs = Path(ui.powershell("[Environment]::GetFolderPath('MyDocuments')")).resolve(strict=True)
    profile = docs / "Анализ работ 2.0 Preview AB"
    local = Path(os.environ["LOCALAPPDATA"]).resolve(strict=True)
    roaming = Path(os.environ["APPDATA"]).resolve(strict=True)
    if not all(p.is_relative_to(home) for p in (docs, local, roaming)):
        raise RuntimeError("Redirected profile")
    for location in (profile, docs / "Анализ работ", local / IDENTIFIER, roaming / IDENTIFIER,
                     local / "Анализ работ 2.0 Preview", root / "preview-upgrade",
                     root / "analiz-upgrade-fixture"):
        if os.path.lexists(location):
            raise RuntimeError("Unexpected existing data or installation")
    ui.powershell(r"""
    if (Get-Process -Name analiz-rabot-preview -ErrorAction SilentlyContinue) {
      throw 'Running Preview instance'
    }
    if (Test-Path -LiteralPath 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Анализ работ 2.0 Preview') {
      throw 'Existing Preview installation'
    }
    """)
    return profile


def nsis_app_sha256(data):
    # Tauri CLI 2.12.6 patches the first bundle marker for NSIS and then
    # restores target/release. Only predict the packaged bytes in memory.
    import hashlib
    marker = b"__TAURI_BUNDLE_TYPE_VAR_UNK"
    if marker not in data:
        raise RuntimeError("Missing Tauri bundle marker in the unpatched build")
    return hashlib.sha256(data.replace(marker, b"__TAURI_BUNDLE_TYPE_VAR_NSS", 1)).hexdigest()


def build(app, temp, server, number):
    from prepare import BRIDGE, NEXT, BASE, digest, insist, sha
    version = {15: BRIDGE, 16: NEXT}[number]
    env = dict(os.environ, ANALIZ_PREVIEW_V2_UPDATER_PUBLIC_KEY=server.public)
    subprocess.run(["node", "tests/preview-key.cjs"], env=env, cwd=app, check=True, timeout=30)
    subprocess.run(["npm.cmd", "run", "build:preview:installer"], env=env, cwd=app,
                   timeout=1800, check=True)
    release = app / "src-tauri/target/release"
    packages = [p for p in (release / "bundle/nsis").glob("*.exe") if version in p.name]
    insist(len(packages) == 1, "Expected exactly one matching x64 NSIS")
    exe = release / "analiz-rabot-preview.exe"
    data = exe.read_bytes()
    insist(server.public.encode() in data and server.origin.encode() in data
           and b"ANALIZ_SMOKE_DATA_ROOT" not in data and (BASE + "tauri-preview-").encode() not in data,
           "Unexpected binary profile")
    subprocess.run(["node", "tests/preview-key.cjs", exe], cwd=app, check=True, timeout=30,
                   env=dict(os.environ, PREVIEW_EXPECTED_PUBLIC=server.public))
    target = temp / f"{number}.bin"
    with packages[0].open("rb") as src, target.open("xb") as dst:
        shutil.copyfileobj(src, dst)
    insist(digest(packages[0]) == digest(target), "The staged NSIS changed")
    server.bundle(number)
    unpatched = digest(exe)
    expected = nsis_app_sha256(data)
    insist(unpatched == sha(data) and unpatched != expected, "Changed or unmarked app build")
    server.proofs[number].update(unpatchedAppSha256=unpatched, nsisAppSha256=expected)
    print(f"Preview {number} build SHA256 {unpatched} expected NSIS app SHA256 {expected}", flush=True)
    return expected


def run(commit):
    # Reject desktop, normal CI, unreviewed checkout and existing data before
    # reading or importing an installer, database or GUI driver.
    authorize(os.environ, commit)
    ctypes.windll.kernel32.SetErrorMode(0x8003)
    repo = Path(os.environ["GITHUB_WORKSPACE"]).resolve(strict=True)
    root = Path(os.environ["RUNNER_TEMP"]).resolve(strict=True)
    if not HERE.is_relative_to(repo) or root.is_relative_to(repo) or repo.is_relative_to(root):
        raise RuntimeError("Isolated checkout and runner temp required")
    for binary in ("node.exe", "cargo.exe", "npm.cmd", "git.exe", "powershell.exe"):
        if not shutil.which(binary):
            raise RuntimeError("Missing " + binary)
    for package in ("playwright", "cryptography"):
        if importlib.util.find_spec(package) is None:
            raise RuntimeError("Missing " + package)
    temp = root / "sm15"
    previous = root / "published-2.0.0-preview.13.exe"
    receipt = root / "preview-smoke-receipt.json"
    if (receipt.exists() or not previous.is_file() or previous.resolve() != previous
            or previous.stat().st_nlink != 1):
        raise RuntimeError("Expected a fresh pinned predecessor and an empty receipt slot")
    fresh_copy(repo, temp, commit)
    app = temp / "src/tauri"
    os.chdir(temp / "src")
    sys.path[:0] = [str(HERE), str(app / "tests")]
    from prepare import digest, insist, registry_dir, prepare, advance, sha
    from stand import Stand
    import preview_upgrade as ui
    from desktop import exercise
    insist(ui.PIN == PREVIOUS_HASH == digest(previous), "Preview 13 was not independently pinned")
    fresh_profile(ui, root)
    subprocess.run(["npm.cmd", "ci", "--no-audit", "--no-fund", "--include=optional"],
                   cwd=app, timeout=300, check=True)
    subprocess.run(["cargo", "fetch", "--locked", "--target", "x86_64-pc-windows-msvc"],
                   cwd=app / "src-tauri", timeout=600, check=True)
    with Stand(temp) as server:
        delta = prepare(temp, server.origin, server.ca, server.public, registry_dir())
        apps = {15: build(app, temp, server, 15)}
        manual = temp / "test-bridge-15.exe"
        shutil.copyfile(temp / "15.bin", manual)
        advance(app)
        versions = {path: digest(app / path) for path in (
            "package.json", "package-lock.json", "src-tauri/Cargo.toml", "src-tauri/Cargo.lock",
            "src-tauri/tauri.conf.json", "src-tauri/tauri.preview.conf.json")}
        apps[16] = build(app, temp, server, 16)
        insist(digest(manual) == digest(temp / "15.bin") == server.proofs[15]["sha256"]
               and digest(temp / "16.bin") == server.proofs[16]["sha256"]
               and apps[15] != apps[16], "Build identity changed")
        profile = fresh_profile(ui, root)
        result = exercise(ui, server, root, profile, previous, manual, apps)
        server.quiet()
        proof = {"scope": "hosted synthetic Preview only", "commit": commit,
                 "run": os.environ["GITHUB_RUN_ID"], "attempt": os.environ["GITHUB_RUN_ATTEMPT"],
                 "input13": PREVIOUS_HASH, "patch15": delta, "sync16": versions,
                 "deltaSha256": sha(json.dumps([delta, versions], sort_keys=True).encode()),
                 "oldSyntheticPin": server.previous, "packages": server.proofs,
                 "desktop": result, "network": server.audit}
    with receipt.open("x", encoding="utf8") as dest:
        json.dump(proof, dest, indent=2)
    print("PASS hosted synthetic chain 13 -> 15 -> 16. Receipt SHA256", digest(receipt))


if __name__ == "__main__":
    try:
        parser = argparse.ArgumentParser()
        parser.add_argument("--approved-commit", required=True)
        run(parser.parse_args().approved_commit)
    except Exception:
        traceback.print_exc()
        sys.exit(1)
