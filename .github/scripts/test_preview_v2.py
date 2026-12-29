"""No network, real release or production signing material."""
from contextlib import redirect_stdout
import inspect
import itertools
import io
import textwrap
import unittest
from unittest.mock import patch
import zipfile

import preview_v2 as p


class Gate(unittest.TestCase):
    def test_signer_parity(self):
        raw = (p.ROOT / p.SIGNER).read_text()
        signer = textwrap.dedent(raw[raw.index("          REPO ="):raw.index("          def api")])
        for func in (p.check_run, p.review_archive, p.validate_source, p.parse, p.exact, p.unique):
            self.assertIn(inspect.getsource(func), signer)
        self.assertEqual(raw.count(p.PIN), 2)
        self.assertNotIn("contents: write", raw)
        publisher = (p.ROOT / ".github/workflows/preview-v2-publish.yml").read_text()
        for forbidden in ("secrets.", "environment:", "release:published", "tauri-updates"):
            self.assertNotIn(forbidden, publisher)
        self.assertIn("needs: publish", publisher)
        self.assertIn("needs: verify", publisher)

    def test_detached(self):
        auth = dict(commit="a"*40, run=42, attempt=1, gate=9, artifact=10, zip="b"*64,
                    setup="c"*64, app="d"*64, version=p.VERSION)
        request = p.sha(p.encode(dict(auth, operation="sign", dispatchNumber=2)).rstrip())
        sig = b"detached"
        receipt = dict(auth, publicPin=p.PIN, signerRun="43", dispatchNumber=2, signature=p.sha(sig),
                       request=request)

        def check(**changes):
            with io.BytesIO() as buf:
                with zipfile.ZipFile(buf, "w") as z:
                    z.writestr("receipt.json", p.encode(dict(receipt, **changes)))
                    z.writestr("setup.exe.sig", sig)
                return p.detached(auth, buf.getvalue(), dict(id=43, run_number=2))

        with patch.dict(p.ENV, APPROVAL=request):
            self.assertEqual(check(), (sig, receipt))
            for key in receipt:
                with self.subTest(key=key), self.assertRaises(ValueError):
                    check(**{key: False})

    def test_fresh_artifact(self):
        run = dict(id=1, head_branch="main", head_sha="a"*40, event="push", status="completed",
                   conclusion="success", path=p.WORKFLOW, workflow_id=5, run_attempt=1,
                   repository=dict(id=2, full_name=p.REPO), head_repository=dict(id=2, full_name=p.REPO))
        job = dict(name=p.PREVIEW_JOB, started_at="2025-01-01T00:00:00Z", completed_at="2025-01-01T00:02:00Z")
        asset = dict(id=3, expired=False, name="Analiz-Preview-unsigned", size_in_bytes=1,
                     digest="sha256:" + p.sha(b"x"), created_at="2025-01-01T00:01:00Z",
                     expires_at="2099-01-01T00:00:00Z", workflow_run=dict(
                         id=1, head_branch="main", head_sha=run["head_sha"], repository_id=2, head_repository_id=2))

        def check(**changes):
            replies = [run, dict(id=5), dict(total_count=1, jobs=[job]), dict(asset, **changes), b"x"]
            with patch.object(p, "api", side_effect=replies), patch.dict(
                    p.ENV, GITHUB_SHA=run["head_sha"], GITHUB_REPOSITORY_ID="2"):
                return p.provenance(1, 3)

        self.assertEqual(check()[-1], b"x")
        for change in [dict(id=4), dict(expired=True), dict(digest="sha256:"+"0"*64),
                       dict(expires_at=job["completed_at"]), dict(created_at="2024-01-01T00:00:00Z")]:
            with self.assertRaises(ValueError):
                check(**change)


OLD = p.encode(dict(version="2.0.0-preview.15"))
NEW = p.encode(dict(version="2.0.0-preview.16"))


class Releases(unittest.TestCase):
    def setUp(self):
        self.files = {p.CHANNEL_ID: {}, 4: {}}
        self.drafts = []
        self.calls = []
        self.counter = itertools.count()
        self.serial = 0
        self.fail = None
        self.add(p.CHANNEL_ID, p.LIVE, OLD)
        for target, replacement in [("api", self.api), ("public", self.public),
                                    ("check_manifest", lambda data: p.parse(data)["version"]),
                                    ("VERSION", p.parse(OLD)["version"])]:
            context = patch.object(p, target, replacement)
            context.start()
            self.addCleanup(context.stop)
        context = patch.dict(p.ENV, GITHUB_SHA="a"*40)
        context.start()
        self.addCleanup(context.stop)

    def add(self, rid, name, data):
        self.serial += 1
        self.files[rid][self.serial] = [name, data]
        return self.item(rid, self.serial)

    def item(self, rid, key):
        name, data = self.files[rid][key]
        return dict(id=key, name=name, download_count=next(self.counter), size=len(data), digest="sha256:" + p.sha(data), state="uploaded")

    def public(self, url, limit=p.MAX):
        rid = p.CHANNEL_ID if p.FEED in url else 4
        return next(data for name, data in self.files[rid].values() if name == url.split("/")[-1])

    def api(self, path, method="GET", body=None):
        if method != "GET":
            self.calls.append((path, method))
        if path == "actions/runs/22/jobs?filter=latest&per_page=100":
            return dict(jobs=[dict(id=i, run_id=22, head_sha=p.ENV["GITHUB_SHA"], name=name,
                                   conclusion="success", status="completed")
                              for i, name in enumerate(("verify", "windows / published-upgrade"), 1)])
        if path == "branches/main":
            return {"commit": {"sha": p.ENV["GITHUB_SHA"]}}
        if path == "releases/tags/" + p.FEED:
            return dict(id=p.CHANNEL_ID, tag_name=p.FEED, draft=False, prerelease=True, immutable=False)
        if path.startswith("releases/assets/"):
            key = int(path.split("/")[-1])
            if body["name"] == p.LIVE and self.fail:
                failure, self.fail = self.fail, None
                raise failure
            self.files[p.CHANNEL_ID][key][0] = body["name"]
            return self.item(p.CHANNEL_ID, key)
        if "/assets?" in path:
            rid = int(path.split("/")[1])
            if method == "POST":
                return self.add(rid, path.split("=")[-1], body)
            return [self.item(rid, i) for i in self.files[rid]]
        if path.startswith("releases?"):
            return self.drafts
        if path.startswith("git/matching-refs/"):
            return []
        if path == "releases":
            self.drafts.append(dict(body, id=4, published_at="2026-01-01T00:00:00Z"))
            return self.drafts[0]
        if path == "releases/4" or path.startswith("releases/tags/tauri-preview-v"):
            if method == "PATCH":
                self.drafts[0].update(body)
            return self.drafts[0]
        if path.startswith("git/ref/tags/tauri-preview-v"):
            return {
                "object": dict(type="commit", sha=p.ENV["GITHUB_SHA"])}
        raise AssertionError(path)

    def test_dispatch_publication_through_evidence(self):
        import tempfile
        from pathlib import Path
        version = p.parse(NEW)["version"]
        key = "synthetic public input"
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "tauri/release-notes").mkdir(parents=True)
            (root / f"tauri/release-notes/{version}.md").write_text("synthetic")
            output = root / "output"

            def candidate():
                return ({p.FILE: b"fixture", p.FILE + ".sig": b"fixture-sig"}, NEW,
                        dict(receipt=dict(app="c"*64), previous=p.sha(OLD), manifest=p.sha(NEW)))

            with patch.object(p, "candidate", candidate), patch.object(p, "ROOT", root), \
                    patch.object(p, "VERSION", version), patch.object(p, "validate_source"), \
                    patch.object(p, "PIN", p.sha(key.encode())), redirect_stdout(io.StringIO()), \
                    patch.dict(p.ENV, GITHUB_REPOSITORY=p.REPO, GITHUB_REF="refs/heads/main",
                               GITHUB_WORKFLOW_REF=p.REPO+"/.github/workflows/preview-v2-publish.yml@refs/heads/main",
                               GITHUB_REF_PROTECTED="true", GITHUB_EVENT_NAME="workflow_dispatch",
                               GITHUB_WORKFLOW_SHA=p.ENV["GITHUB_SHA"], RUNNER_ENVIRONMENT="github-hosted",
                               GITHUB_RUN_ID="22", GITHUB_RUN_ATTEMPT="1", GITHUB_OUTPUT=str(output),
                               PUBLIC_KEY=key, OWNER_ACTIONS="5"):
                for phase in ("gate-inspect", "gate-publish", "publish", "verify", "record"):
                    before = self.calls.copy()
                    with patch.dict(p.ENV, PHASE=phase):
                        p.main()
                    if phase not in ("publish", "record"):
                        self.assertEqual(before, self.calls)
                self.assertEqual(output.read_text(), "app=" + "c"*64 + "\n")
                self.assertEqual(self.public(p.CHANNEL), NEW)
                evidence = p.parse(self.public(p.BASE + p.FEED + f"/verified-{version}-22-1.json"))
                self.assertEqual(evidence["windowsJob"], 2)
                self.assertEqual(evidence["manifest"], p.sha(NEW))

    def test_publish_and_resume(self):
        files = {p.FILE: b"setup", p.FILE + ".sig": b"signature"}
        p.version_release(files, {}, True)
        self.assertFalse(self.drafts[0]["draft"])
        self.assertEqual(len(self.calls), 4)
        p.version_release(files, {}, True)
        p.version_release(files, {}, False)
        self.assertEqual(len(self.calls), 4)
        with self.assertRaises(ValueError):
            p.version_release({p.FILE: b"wrong"}, {}, True)
        self.assertEqual(len(self.calls), 4)

    def test_swap_retry_rollback(self):
        p.transition(p.sha(OLD), NEW)
        self.assertEqual(self.public(p.CHANNEL), NEW)
        before = self.calls.copy()
        p.transition(p.sha(OLD), NEW)
        self.assertEqual(before, self.calls)
        p.transition(p.sha(NEW), OLD, rollback=True)
        self.assertEqual(self.public(p.CHANNEL), OLD)
        self.assertEqual(p.read(p.channel()[p.backup(p.sha(NEW))], p.sha(NEW)), NEW)

    def test_rollback_when_withdrawn_exe_is_offline(self):
        p.transition(p.sha(OLD), NEW)

        def available(raw):
            if raw != OLD:
                raise OSError("Missing installer")
            return p.parse(raw)["version"]

        with patch.object(p, "check_manifest", side_effect=available) as verify:
            p.transition(p.sha(NEW), OLD, rollback=True)
            verify.assert_called_once_with(OLD)
        self.assertEqual(self.public(p.CHANNEL), OLD)

    def test_crash_in_gap(self):
        self.fail = KeyboardInterrupt
        with self.assertRaises(KeyboardInterrupt):
            p.transition(p.sha(OLD), NEW)
        self.assertNotIn(p.LIVE, p.channel())
        p.transition(p.sha(OLD), NEW)
        self.assertEqual(self.public(p.CHANNEL), NEW)

    def test_restore_after_expiry_via_dispatch(self):
        old, new = OLD, NEW
        self.files[p.CHANNEL_ID][1][1] = old
        key = "disposable public fixture"
        with patch.object(p, "check_manifest", lambda data: p.parse(data)["version"]), \
                patch.object(p, "validate_source"), patch.object(p, "PIN", p.sha(key.encode())), \
                patch.dict(p.ENV, GITHUB_REPOSITORY=p.REPO, GITHUB_REF="refs/heads/main",
                           GITHUB_WORKFLOW_REF=p.REPO+"/.github/workflows/preview-v2-publish.yml@refs/heads/main",
                           GITHUB_REF_PROTECTED="true", GITHUB_EVENT_NAME="workflow_dispatch",
                           GITHUB_WORKFLOW_SHA=p.ENV["GITHUB_SHA"], RUNNER_ENVIRONMENT="github-hosted",
                           PUBLIC_KEY=key, PREVIOUS=p.sha(new), RESTORE=p.sha(old)):
            self.fail = KeyboardInterrupt
            with self.assertRaises(KeyboardInterrupt):
                p.transition(p.sha(old), new)
            for phase in ("gate-rollback", "publish-rollback", "verify-rollback", "publish-rollback"):
                with patch.dict(p.ENV, PHASE=phase):
                    p.main()
            self.assertEqual(self.public(p.CHANNEL), old)

    def test_patch_failure(self):
        self.fail = TimeoutError
        with self.assertRaises(TimeoutError):
            p.transition(p.sha(OLD), NEW)
        self.assertEqual(self.public(p.CHANNEL), OLD)

    def test_refuse_conflict(self):
        with self.assertRaises(ValueError):
            p.transition("a"*64, NEW)
        with self.assertRaises(ValueError):
            p.transition(p.sha(OLD), NEW, rollback=True)
        self.assertFalse(self.calls)


if __name__ == "__main__":
    unittest.main(verbosity=2)
