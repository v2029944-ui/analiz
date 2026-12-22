"""Collect LLVM source coverage separately for each Windows Rust test suite."""

import argparse
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CRATES = ("import-core", "storage-core", "src-tauri")


def tool(name):
    sysroot = subprocess.check_output(
        ["rustc", "--print", "sysroot"], text=True
    ).strip()
    info = subprocess.check_output(["rustc", "-vV"], text=True)
    host = next(
        line.split()[1] for line in info.splitlines() if line.startswith("host:")
    )
    path = Path(sysroot) / "lib/rustlib" / host / "bin" / (name + ".exe")
    if path.is_file():
        return str(path)
    result = shutil.which(name)
    if result:
        return result
    raise RuntimeError(f"Install llvm-tools-preview for this Rust toolchain ({name})")


def compile_tests(crate, env):
    cmd = ["cargo", "test", "--locked", "--lib", "--bins", "--tests"]
    # Not every package has both a library and a binary.
    if crate.name == "src-tauri":
        cmd.remove("--lib")
    result = subprocess.check_output(
        [*cmd, "--no-run", "--message-format=json"],
        cwd=crate,
        env=env,
        text=True,
        encoding="utf-8",
    )
    binaries = {
        item["executable"]
        for item in map(json.loads, result.splitlines())
        if item["reason"] == "compiler-artifact"
        and item.get("executable")
        and item["profile"]["test"]
    }
    if not binaries:
        raise RuntimeError(f"No tests compiled in {crate}")
    return cmd, sorted(binaries)


def project_file(name, crate):
    path = (crate / name).resolve()
    if not path.is_relative_to(ROOT / "tauri"):
        return None
    parts = path.relative_to(ROOT / "tauri").parts
    if len(parts) < 3 or parts[0] not in CRATES or parts[1] not in {"src", "tests"}:
        return None
    return path.relative_to(ROOT).as_posix()


def summary(data, crate):
    files = {}
    for item in data["data"][0]["files"]:
        name = project_file(item["filename"], crate)
        if name:
            files[name] = item["summary"]
    totals = {}
    for metric in ("lines", "functions", "regions"):
        count = sum(item[metric]["count"] for item in files.values())
        covered = sum(item[metric]["covered"] for item in files.values())
        if not count:
            raise RuntimeError(f"No project {metric} in {crate.name}")
        totals[metric] = {
            "count": count,
            "covered": covered,
            "percent": round(100 * covered / count, 2),
        }
    return {"crate": crate.name, "totals": totals, "files": files}


def workspace_compiler(out):
    # Cargo fingerprints workspace wrappers separately, so ordinary cached
    # artifacts and those built with coverage never share a crate identity.
    source = Path(__file__).with_name("qa_coverage_rustc.rs")
    wrapper = out / "workspace-coverage.exe"
    command = ["rustc", "--edition=2021", source, "-o", wrapper]
    host = subprocess.check_output(["rustc", "-vV"], text=True)
    if "windows-gnu" in host:
        command.append("-Clink-self-contained=yes")
    subprocess.run(command, check=True)
    return str(wrapper)


def merge_profiles(raw, merged):
    profiles = sorted(raw.glob("*.profraw"))
    if not profiles:
        raise RuntimeError("No test profiles generated")
    # Hundreds of child processes can exceed the Windows CreateProcess limit.
    # LLVM reads one name per line relative to raw, never build-time profiles.
    listing = merged.with_suffix(".inputs")
    with listing.open("x", encoding="utf-8", newline="\n") as output:
        for profile in profiles:
            output.write(profile.name + "\n")
    subprocess.run(
        [tool("llvm-profdata"), "merge", "-sparse", "-o", merged, "-f", listing],
        cwd=raw,
        check=True,
    )


def collect(crate, out):
    out.mkdir(parents=True, exist_ok=False)
    raw = out / "raw"
    raw.mkdir()
    env = dict(os.environ)
    env["CARGO_INCREMENTAL"] = "0"
    env["RUSTC_WORKSPACE_WRAPPER"] = workspace_compiler(out)
    env["LLVM_PROFILE_FILE"] = str(out / "build-%m.profraw")
    cmd, binaries = compile_tests(crate, env)
    env["LLVM_PROFILE_FILE"] = str(raw / "%m-%p.profraw")
    subprocess.run(cmd, cwd=crate, env=env, check=True)
    merged = out / "tests.profdata"
    merge_profiles(raw, merged)
    objects = [arg for binary in binaries[1:] for arg in ("-object", binary)]
    export = subprocess.run(
        [
            tool("llvm-cov"),
            "export",
            "-summary-only",
            binaries[0],
            *objects,
            "-instr-profile",
            merged,
            "-ignore-filename-regex",
            r"[/\\](registry|rustc|rustlib)[/\\]",
        ],
        cwd=crate,
        check=False,
        capture_output=True,
    )
    diagnostics = export.stderr.decode("utf-8", errors="replace").strip()
    if diagnostics:
        print(diagnostics, file=sys.stderr)
    export.check_returncode()
    report = summary(json.loads(export.stdout), crate)
    report["diagnostics"] = diagnostics.splitlines()
    report["test_binaries"] = [Path(binary).name for binary in binaries]
    print(crate.name, report["totals"], flush=True)
    (out / "coverage.json").write_text(json.dumps(report, indent=2), encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("crate", choices=CRATES)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    collect(ROOT / "tauri" / args.crate, args.output.resolve() / args.crate)
