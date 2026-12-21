---
name: sql-optimization
description: Исследовать медленный SQL, индексы, сортировку и постраничное чтение SQLite в «Анализе работ» 2.0. Для общего времени запуска, сети и памяти используй analiz-performance.
---

# SQLite performance
Inspired by [GitHub awesome-copilot SQL optimization](https://github.com/github/awesome-copilot/tree/main/skills/sql-optimization); rewritten for SQLite.

1. Read the actual query, schema, indexes and bundled SQLite version; reproduce on an isolated database. Follow AGENTS.md and docs/CODEX_SAFETY_RULES.md.
2. Measure cold/warm timings, median/p95, row counts, memory and write/import costs as relevant. Use the accepted 2.0 benchmark and identify provisional thresholds. Scope the comparison to the affected paths.
3. Use `EXPLAIN QUERY PLAN` with representative bound values. Investigate selective full scans, temporary B-trees, correlated queries, repeated IPC/SQL, deep OFFSET and unnecessary columns. A scan is not inherently bad. Check existing indexes before adding one.
4. Test equality/range/order index layouts, expression or partial indexes only where predicates match, and stable keyset pagination with a unique tie-breaker if compatible with UI behavior. Avoid blanket JOIN/UNION rewrites, especially when they change row multiplicity or NULL behavior.
5. Compare identical inputs and outputs before/after, including duplicate rows, NULL, zero, mixed coverage and ordering. Report plan changes, timings and trade-offs. Do not claim unmeasured improvement.

References on demand: [planner](https://sqlite.org/queryplanner.html), [optimizer](https://sqlite.org/optoverview.html), [EQP](https://sqlite.org/eqp.html).
6. Раздели время выполнения SQL, подготовку результата Rust, передачу IPC и отрисовку. Проверь первую и глубокую страницы, частый и редкий фильтры на одной ревизии. Сравни число вызовов и объём передаваемых данных.
7. Для индекса оцени цену записи, импорта и размер файла. Изменение схемы требует предусмотренного проектом согласования. Включи в отчёт план, вход, размер выборки, сопоставимость и неопределённость замера.
