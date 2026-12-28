"""Apply a bounded, auditable patch to a disposable source copy only."""
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import tomllib

BASE = "https://github.com/v2029944-ui/analiz/releases/download/"
MANIFEST = "/releases/download/tauri-preview-updates-v2/tauri-preview.json"
SETUP = "Analiz-rabot-Preview-Windows-x64-setup.exe"
BRIDGE, NEXT = ("2.0.0-preview." + n for n in ("15", "16"))
ASSET = "/releases/download/tauri-preview-v" + NEXT + "/" + SETUP
PLUGIN = "tauri-plugin-updater-2.14.1"
CHECKSUM = "d957abbcb3f9f6c76d22a3a0f012f30880640d0bccb5634d2b12a9937e4c872b"
PINS = {
    PLUGIN + "/src/commands.rs": "c7b7393c0368b1856e128ddd817bc79d15def8f746faba0e3dbb3db7d1caad67",
    PLUGIN + "/src/updater.rs": "79ed11ecdb3d22410f71d7adb9f7bcbcab00f888cd8892e2268639085df044ce",
    "reqwest-0.13.5/src/async_impl/client.rs": "5b7e2556d122a75cd8d3ef62a33d45e430c8eff229a33bc3f53fc7e9af2d97de",
}

# No OS root store, HTTP fallback, proxy or redirects. The only origin is embedded
# separately in both the Tauri profile and the application's pre-download check.
HOOK = '''    let updater = builder.configure_client(|client| {
        let root = reqwest::Certificate::from_der(include_bytes!("smoke-ca.der"))
            .expect("invalid fixture root");
        client.https_only(true).no_proxy().redirect(reqwest::redirect::Policy::none())
            .tls_certs_only([root])
    }).build()?;'''


def sha(data):
    return hashlib.sha256(data).hexdigest()


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def insist(condition, reason):
    if not condition:
        raise RuntimeError(reason)


def substitute(path, old, new, count=1):
    # Preserve every other byte, including the checkout's line endings.
    data = path.read_bytes()
    ending = b"\r\n" if b"\r\n" in data else b"\n"
    before, after = (x.encode().replace(b"\n", ending) for x in (old, new))
    insist(data.count(before) == count, "Source anchor changed: " + path.name)
    path.write_bytes(data.replace(before, after))


def registry_dir():
    # Cargo's public package source only. Never inspect Cargo credentials.
    return Path.home() / ".cargo/registry/src/index.crates.io-1949cf8c6b5b557f"


def prepare(temp, origin, ca_der, public, registry):
    tree = temp / "src"
    app = tree / "tauri"
    rust = app / "src-tauri"
    dep = app / "smoke-updater"
    insist(re.fullmatch(r"https://127\.0\.0\.1:[1-9]\d{0,4}", origin)
           and 0 < int(origin.rsplit(":", 1)[1]) <= 65535, "Loopback TLS only")
    insist(not dep.exists() and not (tree / ".git").exists()
           and rust.resolve().is_relative_to(temp.resolve()), "Expected a fresh disposable copy")
    for name, expected in PINS.items():
        insist(digest(registry / name) == expected, "Unexpected client source: " + name)
    for name in ("Cargo.lock", "Cargo.toml", "preview-v2.sha256", "tauri.preview.conf.json",
                 "src/runtime_options.rs", "../preview-release.cjs"):
        file = rust / name
        insist(file.resolve().is_relative_to(app.resolve()) and not file.is_symlink()
               and file.stat().st_nlink == 1, "Not an independent fixture input")
    lock = rust / "Cargo.lock"
    pkg = [p for p in tomllib.loads(lock.read_text("utf8"))["package"]
           if p["name"] == "tauri-plugin-updater"]
    insist(len(pkg) == 1 and pkg[0]["checksum"] == CHECKSUM, "Unexpected updater lock")
    shutil.copytree(registry / PLUGIN, dep)
    command = dep / "src/commands.rs"
    ca = dep / "src/smoke-ca.der"
    with ca.open("xb") as stream:
        stream.write(ca_der)
    substitute(command, "    let updater = builder.build()?;", HOOK)
    substitute(rust / "Cargo.toml", 'tauri-plugin-updater = "2"',
               'tauri-plugin-updater = { version = "=2.14.1", path = "../smoke-updater" }')
    header = 'name = "tauri-plugin-updater"\nversion = "2.14.1"\n'
    substitute(lock, header + 'source = "registry+https://github.com/rust-lang/crates.io-index"\n'
               + 'checksum = "' + CHECKSUM + '"\n', header)
    # Never consume a real pin. Only the pending candidate is eligible.
    pin = rust / "preview-v2.sha256"
    insist(pin.read_text("ascii").strip() == "PENDING_INDEPENDENT_APPROVAL", "Unexpected source pin")
    substitute(pin, "PENDING_INDEPENDENT_APPROVAL", sha(public.encode("ascii")))
    runtime = rust / "src/runtime_options.rs"
    cfg = rust / "tauri.preview.conf.json"
    release = app / "preview-release.cjs"
    for path, count in ((runtime, 3), (cfg, 1), (release, 1)):
        substitute(path, BASE, origin + "/releases/download/", count)
    parsed = json.loads(cfg.read_bytes())
    insist(parsed["version"] == BRIDGE and parsed["plugins"]["updater"] == {
        "requireSignedVersion": True, "endpoints": [origin + MANIFEST]},
        "Unexpected updater policy")
    changes = (command, ca, lock, rust / "Cargo.toml", pin, cfg, runtime, release)
    return {str(p.relative_to(app).as_posix()): digest(p) for p in changes}


def advance(app):
    substitute(app / "src-tauri/tauri.conf.json", '"version": "' + BRIDGE + '"',
               '"version": "' + NEXT + '"')
    for args in ([], ["--check"]):
        subprocess.run(["node", "scripts/sync-version.cjs", *args], cwd=app,
                       timeout=30, check=True, stdout=subprocess.DEVNULL)
    insist(json.loads((app / "src-tauri/tauri.preview.conf.json").read_bytes())["version"]
           == NEXT, "Version sync did not advance Preview")
