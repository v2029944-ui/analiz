"""GitHub-hosted Preview v2. Treat every downloaded file as data."""
import datetime
import hashlib
import http.client
import io
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import tempfile
import time
import urllib.request
import zipfile

ROOT = Path(__file__).resolve().parents[2]
SRC = ROOT / "tauri/src-tauri"
PIN = "d7ef2f2f3b68d09260b2bfcaa659be7ce3687bd77275704d25512c45f020ad09"
CHANNEL_ID = 500909292
FEED = "tauri-preview-updates-v2"
LIVE = "tauri-preview.json"
FILE = "Analiz-rabot-Preview-Windows-x64-setup.exe"
VERSION = json.loads((SRC / "tauri.preview.conf.json").read_bytes())["version"]
ENV = os.environ
instant = datetime.datetime.fromisoformat


def require(condition, code):
    if not condition:
        raise ValueError(code)


def sha(data):
    return hashlib.sha256(data).hexdigest()


# Mirror the isolated, checkout-free signer gate. Tests require identical source.
REPO = "v2029944-ui/analiz"

WORKFLOW = ".github/workflows/tauri-windows.yml"

SIGNER = ".github/workflows/preview-v2-sign.yml"

CHANNEL = "https://github.com/v2029944-ui/analiz/releases/download/tauri-preview-updates-v2/tauri-preview.json"

GATE = "verify-and-build"

PREVIEW_JOB = "preview-native / installed-preview"

SUITES = {
    "quick-checks / renderer", "windows-rust (app)", "windows-rust (storage)",
    "windows-package (shared)", "windows-package (desktop)", PREVIEW_JOB,
    "preview-native / coverage (coverage_app)", "preview-native / coverage (coverage_storage)",
}

MAX = 256 * 1024 * 1024

def unique(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, "Duplicate JSON field")
        result[key] = value
    return result

def parse(data):
    return json.loads(data.decode("utf-8-sig"), object_pairs_hook=unique)

def exact(actual, **expected):
    for key, value in expected.items():
        require(key in actual and type(actual[key]) is type(value) and actual[key] == value,
                "Mismatch in " + key)

def validate_source(auth, pin, config):
    require(pin.decode("ascii").strip() == auth["pin"], "Main public key pin")
    profile = parse(config)
    exact(profile, version=auth["version"], identifier="local.analiz.rabot.tauri.preview.ab",
          mainBinaryName="analiz-rabot-preview")
    exact(profile["plugins"]["analiz"], dataModel="parts-only")
    require(profile["plugins"]["updater"] == {"requireSignedVersion": True, "endpoints": [CHANNEL]},
            "Unexpected channel or verification policy")

def check_run(auth, run, jobs, asset):
    exact(run, id=auth["run"], run_attempt=auth["attempt"], head_branch="main",
          head_sha=auth["commit"], event="push", status="completed", conclusion="success", path=WORKFLOW)
    for name in ("repository", "head_repository"):
        exact(run[name], id=auth["repositoryId"], full_name=REPO)
    require(jobs["total_count"] == len(jobs["jobs"]) <= 100, "Incomplete lane list")
    index = unique((entry["name"], entry) for entry in jobs["jobs"])
    require(SUITES | {GATE} <= index.keys(), "Missing Windows gate or lane")
    for name in SUITES | {GATE}:
        job = index[name]
        exact(job, run_id=auth["run"], head_sha=auth["commit"], status="completed", conclusion="success")
        if "run_attempt" in job:
            exact(job, run_attempt=auth["attempt"])
    exact(index[GATE], id=auth["gate"])
    for job, names in (
        (GATE, ("Require all verification suites on this revision",
                "Require a receipt for each lane on this exact attempt")),
        (PREVIEW_JOB, ("Match installed Preview to the original build before upload",
                       "Retain only the verified unsigned installer for measurements",
                       "Require successful steps and fresh evidence")),
    ):
        for name in names:
            matching = [step for step in index[job]["steps"] if step["name"] == name]
            require(len(matching) == 1, "Step missing or duplicated")
            exact(matching[0], status="completed", conclusion="success")
    exact(asset, id=auth["artifact"], name="Analiz-Preview-unsigned", expired=False,
          size_in_bytes=auth["size"], digest="sha256:" + auth["zip"])
    exact(asset["workflow_run"], id=auth["run"], head_branch="main", head_sha=auth["commit"],
          repository_id=auth["repositoryId"], head_repository_id=auth["repositoryId"])
    instant = datetime.datetime.fromisoformat
    require(instant(index[PREVIEW_JOB]["started_at"]) <= instant(asset["created_at"])
            <= instant(index[PREVIEW_JOB]["completed_at"]), "Artifact from a different attempt")

def review_archive(auth, content):
    require(len(content) == auth["size"] <= MAX and sha(content) == auth["zip"], "Archive digest")
    with zipfile.ZipFile(io.BytesIO(content)) as zipped:
        limits = {"setup.exe": MAX, "SHA256SUMS": 256, "verification.json": 16384}
        require(len(zipped.infolist()) == 3 and set(zipped.namelist()) == set(limits), "ZIP inventory")
        for item in zipped.infolist():
            mode = stat.S_IFMT(item.external_attr >> 16)
            require(not item.is_dir() and item.orig_filename == item.filename
                    and mode in (0, stat.S_IFREG) and not (item.flag_bits & 1)
                    and item.compress_type in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED)
                    and 0 < item.file_size <= limits[item.filename], "Unsafe ZIP entry")
        # Never extract any member by an archive-supplied path. Never execute the payload.
        exe = zipped.read("setup.exe")
        require(sha(exe) == auth["setup"], "Installer digest")
        checks = zipped.read("SHA256SUMS").decode("ascii")
        require(re.fullmatch(auth["setup"] + r"  setup\.exe\r?\n", checks, re.I | re.ASCII),
                "Unexpected SHA256SUMS")
        proof = parse(zipped.read("verification.json"))
    exact(proof, repository=REPO, commit=auth["commit"], run=str(auth["run"]),
          attempt=str(auth["attempt"]), version=auth["version"], model="parts-only",
          launches=2, upgradeFrom="2.0.0-preview.5", previewKeyVerified=True,
          diagnostic=False, signed=False)
    require(proof["installerSha256"].lower() == auth["setup"]
            and proof["installedAppSha256"].lower() == auth["app"], "Installed proof")
    samples = proof["nativeTcpSamples"]
    require(len(samples) == 2, "Expected two launch receipts")
    for i, sample in enumerate(samples, 1):
        exact(sample, launch=i, externalTcpObserved=0)
        require(type(sample["samples"]) is int and sample["samples"] >= 8
                and type(sample["afterReadyMs"]) is int and sample["afterReadyMs"] >= 16000,
                "Insufficient observation")
    return exe

BASE = CHANNEL.split(FEED)[0]


def encode(value):
    return (json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False) + "\n").encode()


def number(value):
    require(re.fullmatch(r"[1-9][0-9]{0,17}", value), "Expected positive ID")
    return int(value)


def digest(value):
    require(re.fullmatch("[a-f0-9]{64}", value), "Expected SHA-256")
    return value


def revision(version):
    require(re.fullmatch(r"2\.0\.0-preview\.[1-9][0-9]{0,8}", version), "Preview only")
    return int(version.split(".")[-1])


def now():
    return datetime.datetime.now(datetime.timezone.utc)


def api(path, method="GET", body=None):
    target = "repos/" + REPO + "/" + path
    if method != "GET":
        require(ENV["PHASE"] in ("publish", "record", "publish-rollback"), "Read only")
        exact(api("branches/main")["commit"], sha=ENV["GITHUB_SHA"])
    upload = isinstance(body, bytes)
    if method != "GET" and ENV["PHASE"] == "record":
        require(method == "POST" and path.startswith(f"releases/{CHANNEL_ID}/assets?name=verified-"),
                "Evidence upload only")
    if upload:
        # Known length, fixed host and no authenticated redirects.
        connection = http.client.HTTPSConnection("uploads.github.com", timeout=150)
        try:
            connection.request("POST", "/" + target, body, {
                "Authorization": "Bearer " + ENV["GH_TOKEN"], "User-Agent": "analiz-preview",
                "Content-Type": "application/octet-stream"})
            response = connection.getresponse()
            require(response.status == 201, "Upload failed: " + str(response.status))
            return parse(response.read())
        finally:
            connection.close()
    command = ["gh", "api", "--method", method, target]
    if body is not None:
        command += ["--input", "-", "-H", "Content-Type: application/json"]
    data = subprocess.check_output(command, input=encode(body) if body else None, stderr=subprocess.DEVNULL,
                                   timeout=150)
    return data if path.endswith("/zip") or not data else parse(data)


def public(url, limit=MAX):
    require(url.startswith(BASE), "Repository download only")
    with urllib.request.urlopen(url, timeout=90) as response:
        require(response.status == 200 and response.url.startswith("https://"), "Public download")
        data = response.read(limit + 1)
        require(0 < len(data) <= limit, "Public file size")
        return data


def visible(url, expected):
    for delay in (0, 3, 10, 30):
        time.sleep(delay)
        try:
            if public(url, len(expected)) == expected:
                return
        except (OSError, ValueError):
            pass
    raise ValueError("Public bytes do not match " + url)


def provenance(run_id, artifact_id, signed=False):
    run = api(f"actions/runs/{run_id}")
    workflow = SIGNER if signed else WORKFLOW
    exact(run, id=run_id, head_branch="main", head_sha=ENV["GITHUB_SHA"],
          event="workflow_dispatch" if signed else "push", status="completed", conclusion="success",
          path=workflow, workflow_id=api("actions/workflows/" + workflow.split("/")[-1])["id"])
    repo_id = number(ENV["GITHUB_REPOSITORY_ID"])
    for field in ("repository", "head_repository"):
        exact(run[field], id=repo_id, full_name=REPO)
    attempt = number(str(run["run_attempt"]))
    jobs = api(f"actions/runs/{run_id}/attempts/{attempt}/jobs?per_page=100")
    index = unique((job["name"], job) for job in jobs["jobs"])
    require(len(index) == jobs["total_count"] <= 100, "Incomplete job list")
    lane = index["sign" if signed else PREVIEW_JOB]
    if signed:
        exact(run, run_attempt=1)
        exact(lane, run_id=run_id, head_sha=run["head_sha"], status="completed", conclusion="success")
        steps = unique((s["name"], s) for s in lane["steps"])
        for name in ("Verify exact approved main run, artifact, program and CLI", "Sign reviewed bytes only",
                     "Independently verify both signatures, digest, public pin and trusted version",
                     "Retain only the public signature and receipt"):
            exact(steps[name], status="completed", conclusion="success")
    path = f"actions/artifacts/{artifact_id}"
    asset = api(path)
    exact(asset, id=artifact_id, expired=False,
          name=f"preview-v2-signature-{run_id}" if signed else "Analiz-Preview-unsigned")
    exact(asset["workflow_run"], id=run_id, head_branch="main", head_sha=run["head_sha"],
          repository_id=repo_id, head_repository_id=repo_id)
    require(instant(lane["started_at"]) <= instant(asset["created_at"]) <= instant(lane["completed_at"])
            and instant(asset["expires_at"]) > now(), "Wrong attempt or expired artifact")
    require(0 < asset["size_in_bytes"] <= (32768 if signed else MAX), "Artifact size")
    data = api(path + "/zip")
    exact(asset, digest="sha256:" + sha(data), size_in_bytes=len(data))
    return run, jobs, index, asset, data


def unsigned():
    run, jobs, index, asset, data = provenance(number(ENV["CI_RUN"]), number(ENV["UNSIGNED_ID"]))
    auth = dict(repositoryId=run["repository"]["id"], run=run["id"], attempt=run["run_attempt"],
                gate=index[GATE]["id"], artifact=asset["id"], size=len(data), zip=sha(data),
                commit=run["head_sha"], version=VERSION, public=ENV["PUBLIC_KEY"], pin=PIN)
    check_run(auth, run, jobs, asset)
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        require(archive.getinfo("verification.json").file_size <= 16384, "Proof too large")
        proof = parse(archive.read("verification.json"))
    auth.update(setup=digest(proof["installerSha256"].lower()), app=digest(proof["installedAppSha256"].lower()))
    return auth, review_archive(auth, data), index[GATE]["completed_at"], asset["expires_at"]


def detached(auth, data, run):
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        require(sorted(archive.namelist()) == ["receipt.json", "setup.exe.sig"], "Signature inventory")
        for item in archive.infolist():
            require(item.orig_filename == item.filename and 0 < item.file_size <= 4096
                    and stat.S_IFMT(item.external_attr >> 16) in (0, stat.S_IFREG), "Signature entry")
        sig = archive.read("setup.exe.sig")
        receipt = parse(archive.read("receipt.json"))
    expected = {k: auth[k] for k in ("commit", "run", "attempt", "gate", "artifact", "zip",
                                     "setup", "app", "version")}
    request = sha(encode(dict(auth, operation="sign", dispatchNumber=run["run_number"])).rstrip())
    expected.update(publicPin=PIN, signerRun=str(run["id"]), dispatchNumber=run["run_number"],
                    signature=sha(sig), request=request)
    require(set(receipt) == set(expected) and request == digest(ENV["APPROVAL"]), "Approval mismatch")
    exact(receipt, **expected)
    return sig, receipt


def verify(document, exe, sig, expected):
    # Use the same Node verifier as the existing offline release gate.
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        (root / "setup.exe").write_bytes(exe)
        (root / "signature").write_bytes(sig)
        (root / "manifest").write_bytes(encode(document))
        subprocess.run(["node", str(Path(__file__).with_name("verify-preview.cjs")), folder, expected],
                       env={"PATH": ENV["PATH"], "PUBLIC_KEY": ENV["PUBLIC_KEY"]}, check=True)


def check_manifest(raw):
    doc = parse(raw)
    version = doc["version"]
    require(revision(version) >= 15, "Wrong channel")
    url = BASE + "tauri-preview-v" + version + "/" + FILE
    exact(doc["platforms"]["windows-x86_64"], url=url)
    exe, sig = public(url), public(url + ".sig", 2048)
    verify(doc, exe, sig, sha(exe))
    return version


def candidate():
    auth, exe, green, expiry = unsigned()
    if ENV["PHASE"] == "gate-prepare":
        record = dict(auth, dispatchNumber=number(ENV["DISPATCH_NUMBER"]), operation=ENV["OPERATION"])
        require(record["operation"] in ("sign", "inspect"), "Signer operation")
        raw = encode(record).rstrip()
        print(raw.decode(), sha(raw), "green", green, "expires", expiry, sep="\n")
        return
    run, _, index, asset, data = provenance(number(ENV["SIGN_RUN"]), number(ENV["SIGN_ID"]), True)
    sig, receipt = detached(auth, data, run)
    require(instant(green) <= instant(run["created_at"]), "Premature signing")
    subprocess.run(["node", "-e", "require('./tauri/publish.cjs').releaseNotesFile(process.argv[1])",
                    VERSION], check=True, cwd=ROOT, env={"PATH": ENV["PATH"]})
    notes = (ROOT / f"tauri/release-notes/{VERSION}.md").read_text(encoding="utf8").strip()
    require(80 < len(notes.encode()) <= 48000 and f"release-notes/{VERSION}.md" in (ROOT / "README.md").read_text(),
            "Reviewed release notes and README link required")
    doc = dict(version=VERSION, pub_date=index["sign"]["completed_at"], notes=notes,
               platforms={"windows-x86_64": dict(signature=sig.decode("ascii").strip(),
                          url=BASE + "tauri-preview-v" + VERSION + "/" + FILE)})
    verify(doc, exe, sig, auth["setup"])
    proof = dict(receipt=receipt, greenGate=green, signingFinish=index["sign"]["completed_at"],
                 signatureId=asset["id"], signatureZip=sha(data), signedExpires=asset["expires_at"],
                 unsignedExpires=expiry, manifest=sha(encode(doc)), previous=digest(ENV["PREVIOUS"]))
    return {FILE: exe, FILE + ".sig": sig}, encode(doc), proof


def pages(path):
    for page in range(1, 101):
        rows = api(f"{path}?per_page=100&page={page}")
        yield from rows
        if len(rows) < 100:
            return
    raise ValueError("Incomplete inventory")


def assets(rid):
    return unique((a["name"], a) for a in pages(f"releases/{rid}/assets"))


def match(asset, data):
    exact(asset, state="uploaded", size=len(data), digest="sha256:" + sha(data))


def put(rid, name, data):
    item = assets(rid).get(name)
    if item and item["state"] == "starter" and name != LIVE and ENV["PHASE"] != "record":
        # Only an empty failed upload at this exact destination is replaceable.
        exact(item, size=0, name=name, digest=None)
        if rid != CHANNEL_ID:
            exact(api(f"releases/{rid}"), draft=True, tag_name="tauri-preview-v" + VERSION)
        exact(api("releases/assets/" + str(item["id"])), id=item["id"], state="starter",
              name=name, size=0, digest=None)
        api("releases/assets/" + str(item["id"]), "DELETE")
        item = None
    if item is None:
        item = api(f"releases/{rid}/assets?name={name}", "POST", data)
    exact(item, name=name)
    match(item, data)
    if rid == CHANNEL_ID:
        visible(BASE + FEED + "/" + name, data)
    return item


def version_release(files, proof, write):
    tag = "tauri-preview-v" + VERSION
    notes = (ROOT / f"tauri/release-notes/{VERSION}.md").read_text(encoding="utf8").strip()
    body = notes + "\n\nSHA-256\n" + "".join(f"\n- `{name}`  `{sha(data)}`" for name, data in files.items())
    body += "\n\n`" + sha(encode(proof)) + "`"
    spec = dict(tag_name=tag, name="Анализ работ " + VERSION, target_commitish=ENV["GITHUB_SHA"],
                prerelease=True, body=body)
    releases = [r for r in pages("releases") if r["tag_name"] == tag]
    require(len(releases) <= 1, "Ambiguous draft")
    if not releases or releases[0]["draft"]:
        require(write and not api("git/matching-refs/tags/" + tag), "Existing tag or missing public release")
        release = releases[0] if releases else api("releases", "POST", dict(spec, draft=True, make_latest="false"))
        exact(release, **spec, draft=True)
        rid = release["id"]
        require(assets(rid).keys() <= files.keys(), "Unexpected draft asset")
        for name, data in files.items():
            put(rid, name, data)
        staged = assets(rid)
        require(staged.keys() == files.keys(), "Draft inventory")
        for name, data in files.items():
            match(staged[name], data)
        exact(api(f"releases/{rid}"), **spec, draft=True)
        require(not api("git/matching-refs/tags/" + tag), "Concurrent tag")
        api(f"releases/{rid}", "PATCH", dict(draft=False, make_latest="false"))
    release = api("releases/tags/" + tag)
    exact(release, **spec, draft=False)
    exact(api("git/ref/tags/" + tag)["object"], type="commit", sha=ENV["GITHUB_SHA"])
    inventory = assets(release["id"])
    require(inventory.keys() == files.keys(), "Version inventory")
    for name, data in files.items():
        match(inventory[name], data)
        visible(BASE + tag + "/" + name, data)
    proof.update(versionPublic=release["published_at"], versionId=release["id"])


def channel():
    exact(api("releases/tags/" + FEED), id=CHANNEL_ID, tag_name=FEED, draft=False,
          prerelease=True, immutable=False)
    return assets(CHANNEL_ID)


def backup(value):
    return "previous-" + digest(value) + ".json"


def read(item, expected):
    data = public(BASE + FEED + "/" + item["name"], 131072)
    match(item, data)
    require(sha(data) == expected, "Unexpected channel digest")
    return data


def rename(item, name):
    current = channel()
    require(name not in current, "Concurrent channel change")
    exact(current[item["name"]], **{k: item[k] for k in ("id", "name", "state", "digest", "size")})
    updated = api("releases/assets/" + str(item["id"]), "PATCH", dict(name=name))
    exact(updated, id=item["id"], name=name, digest=item["digest"])


def transition(previous, target, rollback=False, inspect=False):
    wanted = sha(target)
    require(previous != wanted, "Identical transition")
    items = channel()
    live = items.get(LIVE)
    pending = f"next-{previous}-{wanted}.json"
    if live and live["digest"] == "sha256:" + wanted:
        read(live, wanted)
        if rollback and backup(previous) not in items:
            read(items[f"next-{wanted}-{previous}.json"], previous)
        else:
            read(items[backup(previous)], previous)
        return
    if live:
        old = read(live, previous)
    else:
        # Only resume a specific interrupted swap, never bootstrap an empty feed.
        old = read(items[backup(previous)], previous)
        if not rollback:
            match(items[pending], target)
    # A withdrawn installer can be unavailable. Its manifest was matched by
    # exact hash above. Always authenticate the destination before restoring.
    source = revision(parse(old)["version"] if rollback else check_manifest(old))
    destination = revision(check_manifest(target))
    require(source > destination if rollback else source < destination, "Invalid version direction")
    if inspect:
        return
    put(CHANNEL_ID, backup(previous), old)
    staged = put(CHANNEL_ID, pending, target)
    try:
        if live:
            rename(live, f"retired-{live['id']}-{previous}.json")
        rename(staged, LIVE)
    except Exception:
        # A timeout can mean the PATCH succeeded. Never overwrite an unknown winner.
        current = channel()
        if LIVE not in current:
            recovery = put(CHANNEL_ID, f"recover-{previous}.json", old)
            rename(recovery, LIVE)
            visible(CHANNEL, old)
        raise
    visible(CHANNEL, target)


def main():
    exact(ENV, GITHUB_REPOSITORY=REPO, GITHUB_REF="refs/heads/main", GITHUB_REF_PROTECTED="true",
          GITHUB_EVENT_NAME="workflow_dispatch", RUNNER_ENVIRONMENT="github-hosted",
          GITHUB_WORKFLOW_SHA=ENV["GITHUB_SHA"],
          GITHUB_WORKFLOW_REF=REPO + "/.github/workflows/preview-v2-publish.yml@refs/heads/main")
    exact(api("branches/main")["commit"], sha=ENV["GITHUB_SHA"])
    require(sha(ENV["PUBLIC_KEY"].encode()) == PIN, "Pinned key required")
    validate_source({"pin": PIN, "version": VERSION}, (SRC / "preview-v2.sha256").read_bytes(),
                    (SRC / "tauri.preview.conf.json").read_bytes())
    phase = ENV["PHASE"]
    if phase in ("gate-rollback", "publish-rollback", "verify-rollback"):
        previous, wanted = digest(ENV["PREVIOUS"]), digest(ENV["RESTORE"])
        items = channel()
        target = read(items[backup(wanted)], wanted)
        if LIVE not in items and f"next-{wanted}-{previous}.json" in items:
            # Crash after retiring the predecessor. Restore even after CI expiry.
            pending = read(items[f"next-{wanted}-{previous}.json"], previous)
            require(revision(check_manifest(target)) < revision(parse(pending)["version"]), "Wrong recovery")
            if phase == "gate-rollback":
                return
            require(phase == "publish-rollback", "Missing live manifest")
            rename(put(CHANNEL_ID, f"recover-{wanted}.json", target), LIVE)
            visible(CHANNEL, target)
            return
        if phase == "gate-rollback":
            transition(previous, target, rollback=True, inspect=True)
            return
        if phase == "publish-rollback":
            transition(previous, target, rollback=True)
        visible(CHANNEL, target)
        print("Restored", check_manifest(target), wanted)
        return
    require(revision(VERSION) > 15, "Preview 15 is already published")
    result = candidate()
    if phase == "gate-prepare":
        return
    files, target, proof = result
    previous = proof["previous"]
    if phase == "gate-publish":
        number(ENV["OWNER_ACTIONS"])
        print(encode(proof).decode())
        return
    if phase == "gate-inspect":
        current = read(channel()[LIVE], previous)
        require(revision(check_manifest(current)) < revision(VERSION), "Stale candidate")
        print(encode(proof).decode())
        return
    require(phase in ("publish", "verify", "record"), "Unsupported phase")
    if phase == "publish":
        current = channel()
        if LIVE in current and current[LIVE]["digest"] != "sha256:" + sha(target):
            require(revision(check_manifest(read(current[LIVE], previous))) < revision(VERSION), "Stale version")
        elif LIVE not in current:
            match(current[f"next-{previous}-{sha(target)}.json"], target)
    version_release(files, proof, phase == "publish")
    journal = f"receipt-{VERSION}.json"
    if phase == "publish":
        put(CHANNEL_ID, journal, encode(proof))
        transition(previous, target)
    read(channel()[journal], sha(encode(proof)))
    visible(CHANNEL, target)
    check_manifest(target)
    if phase == "verify":
        with open(ENV["GITHUB_OUTPUT"], "a") as output:
            print("app=" + proof["receipt"]["app"], file=output)
    if phase == "record":
        run, attempt = number(ENV["GITHUB_RUN_ID"]), number(ENV["GITHUB_RUN_ATTEMPT"])
        # On a failed-jobs rerun, successful dependencies can be from an
        # earlier attempt of this same dispatch and exact revision.
        jobs = api(f"actions/runs/{run}/jobs?filter=latest&per_page=100")
        index = unique((j["name"], j) for j in jobs["jobs"])
        for name in ("verify", "windows / published-upgrade"):
            exact(index[name], run_id=run, head_sha=ENV["GITHUB_SHA"], conclusion="success", status="completed")
        proof.update(finalVerification=now().isoformat(), publisherRun=run, attempt=attempt,
                     windowsJob=index["windows / published-upgrade"]["id"], verifyJob=index["verify"]["id"],
                     ownerActions=number(ENV["OWNER_ACTIONS"]), manualPC=0)
        put(CHANNEL_ID, f"verified-{VERSION}-{run}-{attempt}.json", encode(proof))
    print(encode(proof).decode())


if __name__ == "__main__":
    main()
