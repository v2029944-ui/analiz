"""Generate original-schema data before the separately measured Rust process."""

import json
import pathlib
import sqlite3
import sys

if __package__:
    from .fixture_json import write_json_array
else:
    from fixture_json import write_json_array

root = pathlib.Path(sys.argv[1])
n = int(sys.argv[2])
root.mkdir(parents=True, exist_ok=False)
f = root / "settings.json"
with f.open("w") as out:
    out.write(
        '{"orgNames":["A","B","C","D"],"unknown":{"nested":[1,{"keep":true}]},"groups":[{"id":"dup","name":"Empty","works":[],"unknown":[1,2]},{"id":"dup","name":"Big","metadata":{"keep":"unchanged"},"works":'
    )
    write_json_array(out, (f"member-{i}" for i in range(n)))
    out.write('}],"catalog":')
    catalog = (
        {
            "work": f"catalog-{i}",
            "organization": "A" if i % 2 == 0 else "B",
            "unknown": {"flags": [1, {"x": True}]},
        }
        for i in range(n)
    )
    write_json_array(out, catalog)
    out.write("}")
c = sqlite3.connect(root / "reports.sqlite3")
c.executescript(
    "CREATE TABLE reports(id TEXT PRIMARY KEY,report_type TEXT NOT NULL,period_start TEXT NOT NULL,period_end TEXT NOT NULL,source_name TEXT,json TEXT NOT NULL);CREATE TABLE kv(name TEXT PRIMARY KEY,json TEXT NOT NULL);"
)
r = {
    "id": "keep",
    "type": "day",
    "start": "2026-11-01",
    "end": "2026-11-01",
    "amount": 30,
    "organizations": ["A", "B"],
    "rows": [{"organization": "A", "work": "from report", "count": 2, "amount": 30}],
}
c.execute(
    "INSERT INTO reports VALUES('keep','day','2026-11-01','2026-11-01',NULL,?)",
    (json.dumps(r).encode(),),
)
c.execute("INSERT INTO kv VALUES('settings',?)", (f.read_text(),))
c.commit()
c.close()
size = f.stat().st_size
f.unlink()
(root / "probe.json").write_text(json.dumps({"items": n, "settings_bytes": size}))
print(json.dumps({"items": n, "settings_bytes": size}))
