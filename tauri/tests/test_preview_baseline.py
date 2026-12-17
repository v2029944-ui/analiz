import subprocess
import tempfile
import unittest

from preview_baseline import select


class Baseline(unittest.TestCase):
    def test_initial_push_pr_dispatch_and_bad_base(self):
        with tempfile.TemporaryDirectory() as folder:
            def git(*args):
                return subprocess.check_output(["git", *args], cwd=folder, text=True).strip()

            def commit():
                git("-c", "user.name=Test", "-c", "user.email=test@example.org",
                    "commit", "--allow-empty", "-qm", "test")
                return git("rev-parse", "HEAD")

            git("init", "-q")
            root = commit()
            env = dict(GITHUB_SHA=root, GITHUB_EVENT_NAME="push", BASE_SHA="0"*40)
            self.assertIsNone(select(env, folder))
            with self.assertRaises(ValueError):
                select(dict(env, GITHUB_EVENT_NAME="pull_request"), folder)
            parent = commit()
            env["GITHUB_SHA"] = commit()
            self.assertEqual(select(env, folder), parent)
            self.assertEqual(select(dict(env, GITHUB_EVENT_NAME="workflow_dispatch"), folder), parent)
            for event in ("pull_request", "push"):
                env.update(GITHUB_EVENT_NAME=event, BASE_SHA=root)
                self.assertEqual(select(env, folder), root)
                for bad in ("HEAD^1", "0", env["GITHUB_SHA"], git("rev-parse", "HEAD^{tree}")):
                    with self.assertRaises(ValueError):
                        select(dict(env, BASE_SHA=bad), folder)
                with self.assertRaises(subprocess.CalledProcessError):
                    select(dict(env, BASE_SHA="f"*40), folder)
            with self.assertRaises(ValueError):
                select(dict(env, GITHUB_SHA=parent), folder)
