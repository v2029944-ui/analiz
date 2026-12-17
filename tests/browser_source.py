"""Resolve linked sources for single-response fixtures and legacy snapshots."""

import re
from pathlib import Path


def browser_source(entry: Path) -> str:
    def content(match: re.Match) -> str:
        name = match[1]
        tag = "style" if name.endswith(".css") else "script"
        text = (entry.parent / "tauri" / name).read_text(encoding="utf-8")
        return f"<{tag}>{text}</{tag}>"

    html = entry.read_text(encoding="utf-8")
    html = re.sub(r'<link rel="stylesheet" href="tauri/(browser\.css)">', content, html)
    return re.sub(
        r'<script src="tauri/(browser-(?:xlsx|app)\.js)"></script>', content, html
    )
