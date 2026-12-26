# Анализ работ 2.0 Preview · путь данных

Проверено для `2.0.0-preview.4`. Базовый коммит ветки `feature/analiz-2-ui` — `68b29a334a5a72e73b788fec73d87318c3d2d833`. В рабочей копии были дополнительные изменения. SHA-256 манифеста исходного снимка из 651 файла до добавления проверок — `00c228bed8dfadfe1cb0dc7155e352468429dece6c361b91896e2e05ab04ba6f`. Для конкретного прогона используйте обе ревизии в `performance.json`.

## От интерфейса до SQLite

Пути в таблице указаны относительно `tauri/`. `prepare.cjs` вызывает сборку из `unified-build.cjs`. Список `desktopScripts` задаёт порядок загрузки. Сначала идут `shared-workspace` и `bridge`, затем модули интерфейса. `web/` создаётся сборкой. Регистрация команд находится в `src-tauri/src/main.rs`. Пути к Rust ниже даны относительно `src-tauri/src/`.

| Сценарий | Вход в интерфейсе и IPC через bridge.js | Обработка | Где проверить |
|---|---|---|---|
| Выбор профиля при запуске | `plugins.analiz.dataModel` из конфигурации Tauri | `runtime_options.rs` проверяет идентификатор приложения и модель. В `main.rs` профиль `legacy` открывает обычную базу, `parts-only` выбирает отдельную базу А/Б и канал Preview. | `tests/data-model.test.cjs`, `runtime_options::tests` |
| Открытие Preview на Windows | `main.rs` запускает `windows_startup.rs` до открытия SQLite. До появления WebView IPC не нужен. | `shared_runtime.rs` и `shared_live.rs` сообщают этап и счётчики без имён и путей. При временной занятости WebView2 `windows_restart.rs` повторяет только создание скрытого окна, сохраняя профиль, блокировку и уже подготовленную базу. | `windows_startup::tests`, `windows_restart::tests`, `startup_reports_actual_steps_without_second_migration` |
| Отклонённое название при переходе А/Б | `shared-workspace.js` читает `manual_retry_only` из статуса `shared_workspace_status`. Кнопка повтора вызывает `shared_workspace_sync`. | `shared_folder_v2_records.rs` различает отображаемые названия и служебные поля. Если проверка названия блокирует переход, исходная база сохраняется и автоматический повтор приостанавливается. Для временных сетевых ошибок опрос продолжается. | `tests/shared-workspace.test.cjs`, `startup_rejected_label_keeps_original_and_allows_explicit_retry`, `tests/preview_upgrade.py` |
| Подготовка отчётов | `unified-base.js` → `native_analysis_index_type` с каналом прогресса или `native_analysis_index_page` постранично, затем `native_analysis_index_settings` | `commands/native_analysis_queries.rs` → `database/startup_indexes.rs` → `management/management_reports.rs` и `management/startup_page.rs`. Проверка ревизии выполняется для каждого пакета. При изменении данных заголовки проверяются заново. | `tests/sql-startup.test.cjs`, `startup_stream_tests` |
| Ручной импорт А/Б в Preview 12 | `unified-reports.js` → `native_import_sheets`, `native_parts_import_sources`, `native_parts_import_preview`, `native_parts_import_apply` | `import-core/src/manual.rs` выбирает столбцы. `shared/shared_parts_import.rs` проверяет названия и замечания до сохранения, сверяет файл, временную SQLite, подтверждения и версию. Две части дня образуют один отчёт. | `import-core/tests/reports.rs`, `manual_shared_sheet_reuse_revalidates_files_and_prepared_documents`, `manual_wide_rejects_private_work_in_preview_and_rechecks_consent` |
| Название работы при ручном импорте в общую базу | `unified-reports.js` получает `requiresUpdatedClients` и запрашивает `acceptUpdatedClients` перед записью несовместимых со старыми версиями названий. | `shared_parts_import.rs` и `commands/import/mod.rs` проверяют согласие. В `shared_folder_v2_parts.rs` и `shared_folder_v2_records.rs` название хранится дословно в строках, группах и справочнике. Проверяются длина, пустой текст и управляющие символы. Участники общей базы видят всё содержимое названия. Правила служебных полей сохранены. | `work_titles_all_punctuation_in_one_daily_workbook_matches_both_clients`, `work_titles_in_records_are_text_but_source_paths_stay_private`, `tests/unified-reports.test.cjs` |
| Неоднозначный ответ на запись | `bridge.js` → `native_parts_import_outcome` | `commands/import/mod.rs` и `shared/shared_live.rs` связывают результат с текущей базой, проверкой и попыткой. При неопределённости повтор блокируется. | `tests/unified-reports.test.cjs`, `manual_excel_recovers_an_exact_lost_ack_without_resubmission` |
| Сводка по дням | `analysis-summary.js` → `native_daily_analysis_summary` | `commands/native_analysis_queries.rs` → `analytics/daily/daily_source.rs`. Сравниваются интервалы base и current при одной revision. | `tests/test_f32_daily_summary_browser.py` и повторное открытие SQLite |
| Сравнение и страницы | `analysis-summary.js` → `native_daily_analysis_compare`, `native_daily_analysis_compare_window` | Та же область данных. Выбор работ и подразделения передаётся вместе с параметрами страницы. | `shared/tests/snapshot/daily_analysis.rs` |
| Динамика работ по дням, A, B или вместе | `period-dynamics.js` и `unified-analytics.js` при наличии data вызывают `dailyTrend` → `native_daily_analysis_trends` | `analysis_daily_trends` → `with_daily_analysis_scope` → `analytics/daily/daily_scope.rs`. Для источников читаются строки `main.daily_report_part_rows`. `target.kind` определяет форму ответа. | `tests/preview_webview.py` проверяет обе точки по ключу работы для трёх областей |
| Динамика сохранённых периодов | Те же модули без data → `nativeWorkTimelines` → `native_analysis_work_timelines` | `commands/native_analysis_queries.rs` → `analysis_work_timelines_grouped` → `with_work_timelines` в `analytics/trends.rs`. Периоды `temp.an_periods` и строки `report_rows` связываются через валидные отчёты. | `tests/test_period_dynamics_browser.py`, `../tests/fixtures/period-dynamics-desktop.js`, Rust-тесты storage-core |
| Выбор отчёта и личного варианта | При получении настроек `unified-base.js` вызывает `native_settings_bootstrap`. `report-picker.js` ждёт явного выбора. `report-presets.js` хранит варианты в `localStorage` под ключом проверенной области. | `main.rs` → `management/management.rs` → `management/report_preset_scope.rs`. В Windows область учитывает физический профиль, файл личной базы либо подтверждённую привязку общей базы и оба идентификатора источников из одного снимка. | `tests/report-presets.test.cjs`, `tests/test_workspace_browser.py` |
| Конструктор в личном профиле А/Б | `managed-reports.js` → `native_managed_report`. Запрос каталога не создаёт проект. Для расчёта, просмотра перед записью и сохранения нужны отдельные запросы. | `commands/personal/managed_reports.rs` проверяет окно, режим, токен и личный доступ, в том числе после выбора файла. `reports/managed/session.rs` работает с отдельным каталогом `managed-reports/store` и проекцией `managed-reports/cache/projection.sqlite3`. | `tests/managed-reports.test.cjs`, `reports/managed/tests/session_tests.rs` |

Для сохранённых периодов проверяются 1–50 ключей работ или групп, 1–100 подразделений и тип day, week или month. Для дневного запроса сохраняйте `data.source_id` при выборе части. Обе команды динамики используют `cancellable_read` и токен рабочей области. При разборе расхождений сопоставьте ревизию, фильтры, ключи, даты и группировку с точками графика. Отдельно проверьте отсутствующие данные и настоящий ноль.

## React в настольной оболочке

В каталоге `tauri` команда `npm ci` устанавливает инструменты сборки. React, React DOM и esbuild входят в `devDependencies`. В режиме `npm ci --omit=optional` установочный скрипт esbuild получает бинарный файл для текущей платформы. При первом запуске может потребоваться доступ к реестру npm. Команда `node prepare.cjs` упаковывает React локально. Установленному приложению не нужны Node.js, npm или CDN.

Сборка без React использует `npm ci --omit=dev` и `node prepare.cjs` с переменной окружения `ANALIZ_WORKSPACE=0`. TypeScript остаётся в `dependencies`, поскольку он разбирает исходники в обоих режимах. Обычная упаковка Preview явно включает React.

### Владение элементами

Оболочка создаёт кнопки с доступными именами и все элементы для монтирования до запуска скриптов. За маршрут отвечает `reference-desktop.js`. При повторном вызове `mount` возвращается уже созданное представление. Первый рендер синхронный, чтобы до измерения шапки появились подписи.

| Элемент | Назначение |
|---|---|
| `#navigationPlace`, `#divisionChart` | Независимые корни навигации и диаграммы |
| `.workspace-link[data-page]`, включая `#refSettings` | Подпись и значок React. Оболочка сохраняет обработчик кнопки и значок обновления |
| `#styleChoices`, `#appearancePreset` | Кнопки стилей и поле выбранного пресета |
| `#s1 .metric-card` | Ключ `data-metric` связывает сумму, количество и среднее с их значениями и иконками независимо от порядка |
| `#reportShell .filter-fold > summary`, `#s1 [data-print-report]`, `#s1 .data-card .card-heading button` | Необязательные иконки календаря, печати и экспорта |

Код оболочки может переносить целые узлы, менять атрибуты и обновлять собственные дочерние элементы, например `.metric-value` и `.metric-delta`. На узлах из таблицы нельзя вызывать `replaceChildren()`, `replaceWith()`, `remove()` или присваивать `innerHTML` и `outerHTML`. При отсоединении декоративного узла представление повторяет поиск при следующем обновлении. При сбое меню остаётся доступна обычная навигация. При смене маршрута React повторяет попытку.

### Диаграмма и диагностика

Показатель диаграммы меняется независимо от таблицы, без дополнительного запроса. При смене показателя таблицы диаграмма получает новый начальный показатель. Для каждого периода выбирается целый объект `available_total ?? total ?? null`. Пустое поле в доступных итогах остаётся пустым. Ноль, отсутствие наблюдения и неполный период отображаются раздельно.

Вызов `window.analizWorkspace.diagnostics()` возвращает неизменяемый снимок последних 50 записей текущего окна. В них входят время, вид сбоя, часть интерфейса, маршрут, категория ошибки либо ключ узла и имена компонентов. Исходные тексты исключений, пути к файлам и значения отчётов в журнал не попадают. Журнал не записывается на диск и не отправляется по сети.

## Как проверить выбор отчёта

1. Откройте тестовый личный профиль А/Б без созданных видов. Перейдите в меню «Отчёт», при необходимости раскройте список и нажмите Escape на одном из его пунктов. Фокус должен вернуться к кнопке. Вызовы `summary` и `analyze` до выбора отсутствуют. Чтение каталога не создаёт хранилище.
2. Выберите отчёт, сохраните личный вариант и повторно откройте ту же базу в том же профиле. Вариант доступен. В независимом профиле или копии базы он не появляется. Проверьте, что прежняя аналитика по-прежнему открывается.
3. В конструкторе проверьте на синтетических строках предпросмотр и отмену. Смена рабочей области между выбором и сохранением исключает применение прежнего подтверждения. Отдельно проверьте отмену выгрузки CSV. Выбор отчёта не даёт согласия на запись в общую базу.

## Как повторить поиск

В локальном индексе проекта выберите область `tauri` и запрос `native_analysis_work_timelines`. Повторите для `native_daily_analysis_trends`. Неполный индекс может показать только тесты. Сверьте реальные исходники локально и проследите порядок в `unified-build.cjs`.

```powershell
rg -n 'native_analysis_work_timelines|native_daily_analysis_trends' tauri/bridge.js tauri/src-tauri/src
rg -n 'nativeWorkTimelines|dailyTrend|nativeDailyAnalysisTrends' tauri -g '*.js'
rg -n 'with_daily_analysis_scope|daily_report_part_rows|with_work_timelines' tauri/src-tauri/src/analytics
```

При изменении цепочки обновите таблицу и сценарий в том же PR. `tests/architecture.test.cjs` сверяет имена, регистрацию и модули с текущей сборкой. [Порядок проверок и независимого ревью](PREVIEW_CHECKS.md).
