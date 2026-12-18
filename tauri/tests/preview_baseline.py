"""Resolve the renderer reference from the event and the actual Git commit."""
import os
import re
import subprocess


def reference(event, base, head, parents):
    if event not in ("push", "pull_request", "workflow_dispatch"):
        raise ValueError("Unsupported event")
    if not base or base == "0" * 40:
        if event == "pull_request":
            raise ValueError("Missing PR base")
        if not parents:
            return None
        base = parents[0]
    if not re.fullmatch("[0-9a-f]{40}", base) or base == head:
        raise ValueError("Invalid or identical comparison revision")
    return base


def select(env, cwd=None):
    def git(*args):
        return subprocess.check_output(["git", *args], cwd=cwd, encoding="utf-8", errors="replace", stderr=subprocess.PIPE).strip()

    head = git("rev-parse", "HEAD")
    if head != env["GITHUB_SHA"]:
        raise ValueError("Checkout does not match the event")
    # A shallow checkout can hide parents from rev-list. Read the real header.
    header = git("cat-file", "commit", head).split("\n\n", 1)[0]
    parents = re.findall(r"^parent ([0-9a-f]{40})$", header, re.MULTILINE)
    base = reference(env["GITHUB_EVENT_NAME"], env.get("BASE_SHA"), head, parents)
    if base and git("cat-file", "-t", base) != "commit":
        raise ValueError("The selected revision is not a commit")
    return base


if __name__ == "__main__":
    base = select(os.environ)
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as out:
        print("mode=" + ("compare" if base else "initial"), file=out)
        print("sha=" + (base or ""), file=out)
