---
name: tauri-dashboard-expert
description: Реализовать таблицы, графики, фильтры, календарь и взаимодействия Tauri/WebView2 в «Анализе работ» 2.0 с сохранением контрактов IPC и семантики данных.
---

# Tauri analytical dashboard

- Read AGENTS.md and docs/CODEX_SAFETY_RULES.md. Inspect prepare.cjs, unified-build.cjs, actual frontend modules and bridge contracts; preserve root index.html and avoid editing generated output as source.
- Use existing bounded SQL pagination and stable ordering; verify each screen’s page size against its current contract and tests. Preserve sticky headers and first-column behavior where required. Never fetch the full database into JS.
- Preserve scroll, focus, selected filters and page context across tab changes; cancel or ignore stale responses. Keep filter placement usable at narrow widths and all supported scales.
- Charts must show units, legend, period and comparable scales. Distinguish missing data from zero, handle negatives and partial coverage; avoid misleading axes, excessive chart height and unsupported averages.
- Preserve SQL/IPC/CSV/print consistency, group membership and source granularity. Do not change calculations as a cosmetic fix; use sqlite-tauri-expert for storage/analytics changes.
- Reuse existing chart/table components and CSS tokens. Avoid heavy animations, extra libraries and duplicated rendering pipelines.
- Test synthetic long names, large selections, empty/partial data, rapid filter changes, pagination and export. Use existing Node and Windows/WebView2 checks as required; report exact SHA and untested paths.
- В `tauri/reference-filters.js` и `tauri/reference-calendar.js` отдельно проверь границы диапазона, дни соседнего месяца, фокус и сброс. Отличай черновик от применённого периода. Запоздалый ответ после смены фильтра или базы не должен менять новую выборку.
- Сопоставь фильтры, идентификатор ревизии и источник в `tauri/analysis-summary.js` и `tauri/reference-results.js`. При частичном покрытии покажи пропуски, не подменяй их нулями. Для чисел используй независимый эталон.
