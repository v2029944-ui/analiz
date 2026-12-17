# Native XLSX staging and conversion core (B1 + B2)

This standalone crate implements **bounded ZIP/XML ingestion (B1) and disk-backed business-report conversion (B2)**. `Stage::convert_legacy` converts ordinary day/week/month report triples; `Stage::convert_wide` handles supported daily-wide quarter/year sheets. Rows, financial controls, source provenance, and diagnostics stay in private SQLite and are available via bounded page APIs and CLI JSONL output. See [ordinary conversion](REPORT_CONVERSION.md) and [daily-wide conversion](WIDE_REPORTS.md) for the supported semantics.

**Production boundary:** Tauri uses the crate to stage and convert Excel in its native preview and apply commands. The application validates the current revision, review token, and user confirmation before publishing data to the selected SQLite database. The standalone CLI uses the same staging and conversion but does not publish reports into an application database.

## Local commands

```sh
cargo test --manifest-path tauri/import-core/Cargo.toml
cargo build --release --manifest-path tauri/import-core/Cargo.toml
./tauri/import-core/target/release/stage-xlsx /path/book.xlsx /private/staging/root
# Optional ordinary day conversion: explicit date and sheet component path
./tauri/import-core/target/release/stage-xlsx /path/book.xlsx /private/staging/root day 2026-01-01 xl/worksheets/sheet1.xml
python tools/profile_native_xlsx.py --binary "$PWD/tauri/import-core/target/release/stage-xlsx" --output /tmp/native-profile
python tools/test_native_recovery.py "$PWD/tauri/import-core/target/release/stage-xlsx" /tmp/native-profile/500000-values.xlsx /tmp/native-recovery
python tools/profile_browser_reader.py /tmp/native-profile/3000000-values.xlsx
```

Rust tests do not require GTK, WebKit, Node, Tauri GUI or GitHub Actions. Browser comparison requires installed Python Playwright and `/usr/bin/chromium`. Tests are Linux tests, not Windows/WebView2 validation. Development and Windows CI use Rust 1.100, the supported minimum for these manifests.

## Ownership and lifecycle

`StageArea::open(private_root)` holds an exclusive OS file lock. A second manager cannot open the same root. On startup, the owner removes `import-*` leftovers from the previous process; other files remain. The root must be an application-owned private directory outside the report directory. The CLI defaults to a separate temporary root. On Unix the root uses mode 0700. Windows relies on inherited user-directory ACLs.

`ingest(source, limits, cancel, progress)` checks the source size, hashes the opened handle, validates the terminal ZIP32 footer and an exactly bounded central directory, then reads one component at a time. The zip library does not discover footers or construct an archive index. It writes shared strings, cells, and structural metadata directly to SQLite. Shared-string references are checked against the disk index after all entries have been read, regardless of ZIP entry order. Hashing the path again detects source replacement or ordinary modification during reading. This is not the final source recheck required at confirmation.

The returned `Stage` borrows its `StageArea`; recovery cannot run while an in-process stage is alive. The database closes before the temporary directory is removed. Errors and cancellation drop the temporary stage. A process kill can leave a stage directory; the next exclusive manager removes it. `manifest.complete` is written only after successful ingestion and final source validation. Earlier committed staging batches are never advertised as complete and never affect the user's database.

`page(sheet_component, after, limit)` uses an indexed `(row, column)` cursor. At most 100 cells are returned, including original addresses and cached formula values. Cursor = `(row - 1) * 2048 + column`; coordinates are one-based. Full cell values stay on disk; one returned value is at most 64 KiB. No all-cells JSON or array is produced.

Progress is a callback at 2048-cell batch boundaries and component completion. Cancellation uses `AtomicBool`, checked between XML events and input reads. Native Tauri commands run ingestion on blocking workers and report progress through IPC. The standalone CLI is synchronous.

## Budgets and dependencies

- ZIP source: 100 MiB; entries: 4096, checked before `ZipArchive::new`.
- ZIP64 and multi-disk archives: explicitly unsupported. ZIP64 sentinels and locator are rejected during preflight.
- Actual decompression: 128 MiB per component, 768 MiB per archive, ratio at most 1000. Declared and actual sizes both count toward the limits.
- XML: no DOM, nesting at most 64, one event at most 1 MiB, one cell/shared string at most 64 KiB.
- Coordinates: 100,000 rows and 2048 columns. Duplicate addresses fail.
- Native raw-cell budget: 15,000,000.
- SQLite page cache: 2 MiB, temporary SQL structures on disk, main staging database at most 4 GiB. Journals and temporary SQL files require additional disk space.
- Preview: 100 cells, at most roughly 6.25 MiB of text before application/serialization overhead.

`zip` 2.4.2 uses only Deflate support. A strict ZIP32 validator builds an index of at most 4096 names/headers; it checks exact directory/local-header/payload/descriptor bounds and rejects overlapping ranges. Each component is passed to the library’s stream reader with a validated local header and a bounded compressed payload. This avoids the library’s footer fallback and unbounded archive-index construction entirely. CRC and actual uncompressed length are verified; data descriptors are checked against directory values. ZIP64, self-extracting/prefixed archives and trailing data after the terminal footer are unsupported. Files are never extracted by archive path. `quick-xml` 0.42.0 parses worksheet events through a bounded `BufRead` buffer. DTDs, undefined entities, malformed document roots and unsafe/duplicate ZIP names are rejected. There is no networking code or XML entity resolver. `rusqlite`/`sha2` match existing backend choices; `tempfile` supplies unpredictable owned directories, and `fs2` supplies a cross-platform OS lock for recovery ownership. `Cargo.lock` records transitive dependencies.

## Integration and remaining coverage

Already implemented in this crate: conversion of ordinary triples and supported daily-wide reports, including merged-header dates, 1904-system dates, financial controls, and bounded diagnostics. Exact warning wording and parity with every possible Excel layout are **not** guaranteed.

The [native import commands](../src-tauri/src/commands/import/mod.rs) use prepared quality confirmation, revision and source checks, conflict review, and atomic application to the selected workspace. Application analytics and exports read the resulting SQLite projections. The standalone CLI covers staging and conversion. Run the relevant installed Windows/WebView2 scenarios when changing the IPC workflow, user confirmation, or error handling.


Omitted-detail evidence: native diagnostics serialize `skipped: true` only when
conversion actually omits a detail row (invalid values or unknown organization).
Included unnamed rows and invalid control totals do not acquire this marker.
The issue kind, source coordinates, unknown organization, numerical totals and
quality acknowledgment remain unchanged. The nullable marker is stored only in
the private conversion stage and copied into prepared report JSON; it does not
change the user's SQLite schema. Shared source-period notes remain unmarked,
and preparation rejects tampered source-period omission markers. Absence of the
marker in older reports does not prove that every source row was imported.
