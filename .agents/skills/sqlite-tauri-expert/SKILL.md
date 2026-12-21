---
name: sqlite-tauri-expert
description: Проверить целостность хранилища «Анализа работ» 2.0 при изменении Rust, SQLite, импорта, снимков, восстановления, локальной копии или синхронизации SMB.
---

# Анализ работ 2.0 · SQLite и Tauri
Read AGENTS.md and docs/CODEX_SAFETY_RULES.md. This skill owns project-specific storage invariants; invoke the performance or review skill only when that workflow is needed.

- Locate actual code under tauri/src-tauri/src (storage.rs, database, analytics, shared, commands); inspect current schema, bundled SQLite version, tests and open PRs. Do not assume old file names or releases are current.
- Preserve raw report rows and source granularity: never distribute weekly/monthly totals into days or double count overlapping sources. Unknown data is not zero. Group/classification membership must not multiply source rows.
- For amount/count averages use only paired known values with compatible units; nonpositive denominator or no paired data yields unavailable, with partial coverage shown. Check the paired indicator separately from known amount over all quantity under the current 2.0 agreements. Keep the two CSV choices distinct. Verify SQL, IPC, UI, actual exports and print.
- Use bounded queries and revision/workspace-aware caching; invalidate on mutations, group changes, database switch or shared generation changes. No full history in JS.
- Keep local WAL and FULL durability unless separately approved; do not open a WAL database directly on SMB. Preserve verified snapshot publication, locks, generation/digest checks and recovery. Tune cache/temp storage only with memory and performance evidence.
- For writes verify transactional rollback, cancellation, stale revisions, duplicate imports, disk/network failures and restart recovery. Use existing SQLite Online Backup and verify copies; never copy live database files alone as a backup. No experiments on real data.
- Use the PR and approval rules in AGENTS.md. Separate independent risks. Verify independent totals, data preservation and failure cases for schema or aggregate changes. Follow project compatibility policy; explain incompatibility, never silently discard user data.
- Run existing relevant Rust/Node tests and Windows/WebView2/SMB checks as required by risk; report exact SHA, results and blockers. No release or merge without owner approval.

On demand: [WAL](https://sqlite.org/wal.html), [backup](https://sqlite.org/backup.html), [PRAGMA](https://sqlite.org/pragma.html), [corruption prevention](https://sqlite.org/howtocorrupt.html).
- Для общей базы проследи путь от метаданных поколения до локальной копии. При повторном входе проверь валидную копию до чтения большого снимка. Раздельно докажи отсутствие полной передачи без изменений, объём дельты при изменении и обоснованный путь восстановления при расхождении. Сбой до фиксации не должен повреждать прежнюю копию.
- Разграничивай изолированный профиль, источник отчёта и общую публикацию. Проверь конкурентное обновление, откат, пропажу сети, повторный вход и итог у двух клиентов. Локальный двойник не доказывает корректность SMB.
- Для резервирования сверяй `docs/NATIVE_SQLITE_BACKUP.md` и `docs/SQLITE_RECOVERY_DRILL.md` с текущей реализацией. Подтверждай восстановление содержимого и итогов на отдельной копии. Успешного открытия файла недостаточно.
