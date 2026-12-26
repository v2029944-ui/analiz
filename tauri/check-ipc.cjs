'use strict';

const fs = require('node:fs');
const path = require('node:path');

const rust = path.join(__dirname, 'src-tauri/src');
const output = path.join(__dirname, 'ipc-contract.d.ts');
const unifiedCommands = 'commands/unified_commands.rs';
const unifiedResponses = 'analytics/presentation/unified_analytics.rs';
const advancedResponses = 'analytics/presentation/advanced_analysis.rs';
const importForm = 'commands/import/form.rs';
const importCommands = 'commands/import/mod.rs';
const analysisCommands = 'commands/native_analysis_queries.rs';
const advancedCommands = 'commands/native_advanced_analysis.rs';
const importApply = 'import/import_apply.rs';
const preparedImport = '../../import-core/src/prepared.rs';
const wideImport = '../../import-core/src/wide.rs';
const legacyImport = '../../import-core/src/legacy_layout.rs';
const referenceCommands = 'commands/native_reference_changes.rs';
const groupCommands = 'commands/unified_management.rs';
const referenceChanges = 'analytics/presentation/reference_changes.rs';
const dailySource = 'analytics/daily/daily_source.rs';
const coverage = 'analytics/presentation/analysis_coverage.rs';
const calendarYear = 'analytics/calendar/year.rs';
const calendarPlan = 'analytics/calendar/mod.rs';
const dailyContext = 'analytics/daily/daily_filter_context.rs';
const sharedRuntime = 'shared/shared_runtime.rs';
const sharedCommands = 'commands/native_shared_runtime.rs';
const analytics = 'analytics/analytics.rs';
const ranges = 'analytics/ranges.rs';
const comparison = 'analytics/comparison.rs';
const changes = 'analytics/changes.rs';
const trends = 'analytics/trends.rs';

const partsImport = "shared/shared_parts_import.rs";
const partsWatch = "commands/import/parts_watch.rs";

const managed = 'reports/managed/';
const designStructs = (file, types, derives = 'Serialize') =>
  types.split(' ').map(name => [name, managed + file + '.rs', derives]);
const structures = [
  ...designStructs('mod', 'Column Layout', 'Serialize, Deserialize'),
  ...designStructs('mod', 'RawRow'),
  ...designStructs('workbook', 'SheetRef HeaderSample'),
  ...designStructs('database', 'Stamp', 'Serialize, Deserialize'),
  ...designStructs('database', 'Snapshot'),
  ...designStructs('registry', 'Division Source View Profile Registry'),
  ...designStructs('registry', 'Field Definition Mapping', 'Serialize, Deserialize'),
  ...designStructs('document', 'Period Binding', 'Serialize, Deserialize'),
  ...designStructs('summary', 'Query', 'Deserialize'),
  ...designStructs('summary', 'Metrics DivisionResult Summary'),
  ...designStructs('summary', 'DetailPage AnalysisOptions', 'Deserialize'),
  ...designStructs('summary', 'ReportInterval ReportLine ReportAnalysis'),
  ...designStructs('exchange/report_csv', 'ReportBlock ReportSheet', 'Deserialize'),
  ...designStructs('import', 'Peer Preview'),
  ...designStructs('import', 'Approvals', 'Deserialize'),
  ['FilterPeriodRequest', calendarPlan, 'Deserialize'],
  ['FilterPeriods', calendarPlan],
  ['PeriodSpanRequest', calendarPlan, 'Deserialize'],
  ['PeriodSpan', calendarPlan],
  ['DynamicsGridRequest', calendarPlan, 'Deserialize'],
  ['ChartPeriod', calendarPlan],
  ['DynamicsGrid', calendarPlan],
  ['PersonalSourceRenameReceipt', 'reports/part_sources.rs', 'Serialize'],
  ['DailyDataScope', 'analytics/daily/daily_scope.rs', 'Serialize, Deserialize'],
  ['DailySummaryRequest', dailySource, 'Deserialize'],
  ['DailySummary', dailySource],
  ['DailyTrendRequest', dailySource, 'Deserialize'],
  ['DailyFilterScope', dailyContext, 'Deserialize'],
  ['DailyBoundsRequest', dailyContext, 'Deserialize'],
  ['DailyFilterContextRequest', dailyContext, 'Deserialize'],
  ['DailyFilterDay', dailyContext],
  ['DailyFilterOrganization', dailyContext],
  ['DailyFilterName', dailyContext],
  ['DailyBounds', dailyContext],
  ['DailyFilterContext', dailyContext],
  ['DailySourceRollupRequest', dailyContext, 'Deserialize'],
  ['DailyRollupPage', trends],
  ['DailyRollupPoint', trends],
  ['CalendarRequest', calendarYear, 'Deserialize'],
  ['ReportYear', calendarYear],
  ['ReportDay', calendarYear],
  ['ReportMonth', calendarYear],
  ['QualityMatrixPeriod', coverage],
  ['QualityMatrixCell', coverage],
  ['QualityMatrixRow', coverage],
  ['QualityMatrixPage', coverage],
  ['QualityMatrixReport', coverage],
  ['QualityMatrixReportsPage', coverage],
  ['WorkspaceStatus', sharedRuntime],
  ['PersonalSwitchStatus', 'database/personal_wal_start.rs', 'Serialize'],
  ['SharedStartupTimings', sharedRuntime],
  ['PartsActivationPreview', sharedRuntime, 'Serialize, Deserialize'],
  ['PartsActivationReceipt', sharedRuntime],
  ['SharedWorkspaceReturnReceipt', sharedCommands],
  ['TimelinePoint', trends],
  ['TimelineSummary', trends],
  ['OrganizationTrendSeries', trends],
  ['OrganizationTrends', trends],
  ['WorkTrendSummary', trends],
  ['ComparisonDashboard', comparison],
  ['OrganizationComparisonRanges', comparison],
  ['OrganizationDifferences', ranges],
  ['OrganizationSummary', ranges],
  ['AdvancedRequest', advancedCommands, 'Deserialize'],
  ['UnifiedPatternOptions', advancedResponses, 'Deserialize'],
  ['PatternPage', advancedResponses],
  ['UnifiedChangeOptions', unifiedResponses, 'Serialize, Deserialize'],
  ['UnifiedChangeSummary', unifiedResponses],
  ['UnifiedChangesPage', unifiedResponses],
  ['ChangeQuery', changes, 'Serialize, Deserialize'],
  ['ChangeValue', changes],
  ['ChangesSummary', changes],
  ['ChangePair', changes],
  ['ComparisonSummary', comparison],
  ['ComparisonValue', comparison],
  ['DivisionPeriodChange', comparison],
  ['WorkLeaders', comparison],
  ['WorkLeader', comparison],
  ['ChangeMeasure', changes],
  ['AverageChange', changes],
  ['AverageFlags', changes],
  ['RangeQuery', analytics, 'Serialize, Deserialize'],
  ['RangeSummary', ranges],
  ['MissingPeriod', ranges],
  ['AnalysisTotals', analytics],
  ['MetricStatus', analytics],
  ['PartsSource', 'reports/part_sources.rs'],
  ['IncompletePreviewAmount', partsImport],
  ['PartsDayReview', partsImport],
  ['LegacyReplacementReview', partsImport],
  ['PartsJointDay', partsImport],
  ['PartsImportReview', partsImport],
  ['PartsWatchRule', partsWatch, 'Deserialize'],
  ['ImportForm', importForm, 'Deserialize'],
  ['LegacyForm', importForm, 'Deserialize'],
  ['ColumnSet', importForm, 'Deserialize'],
  ['WideForm', importForm, 'Deserialize'],
  ['SheetChoice', importForm, 'Deserialize'],
  ['PartsWatchFile', partsWatch],
  ['PartsWatchStatus', partsWatch],
  ['PartsImportConfirmation', partsImport, 'Deserialize'],
  ['UnifiedNameOption', unifiedResponses],
  ['UnifiedWorkCounts', unifiedResponses],
  ['UnifiedNameOptions', unifiedResponses],
  ['SheetMapping', 'storage.rs', 'Deserialize'],
  ['Rule', 'storage.rs', 'Deserialize'],
  ['NativeWorksheet', importCommands],
  ['NativeReportCursor', 'main.rs', 'Serialize, Deserialize'],
  ['NativeAnalysisProgress', analysisCommands],
  ['ManagementReceipt', 'management/management.rs'],
  ['RestorePreview', 'database/recovery.rs'],
  ['ScheduledRestore', 'database/activation.rs'],
  ['FolderImportRequest', 'storage.rs', 'Deserialize'],
  ['ImportReceipt', importApply],
  ['ImportCounts', importApply],
  ['QualityCounts', preparedImport],
  ['SourceDiagnostics', preparedImport],
  ['NativePeriodRange', importCommands],
  ['NativeReportSample', importCommands],
  ['NativeWideReview', importCommands],
  ['WideMapping', wideImport, 'Deserialize'],
  ['WideSequentialPeriod', wideImport, 'Deserialize'],
  ['WideOptions', wideImport, 'Deserialize'],
  ['TripleMapping', legacyImport, 'Deserialize'],
  ['LegacyOptions', legacyImport, 'Deserialize'],
  ['NativeWideConfirmation', importCommands, 'Deserialize'],
  ['ImportProgress', importApply],
  ['ReferenceChangesRequest', referenceChanges, 'Deserialize'],
  ['DailyChangesRequest', referenceChanges, 'Deserialize'],
  ['ReferenceChangesPage', referenceChanges],
  ['ReferenceChangeRow', referenceChanges],
  ['ReferenceChangeCounts', referenceChanges]
];
const strictKind = 'tag="kind",rename_all="snake_case",deny_unknown_fields';
const taggedUnions = [
  ['Edit', managed + 'registry.rs', strictKind, 'Clone, Debug, Serialize, Deserialize'],
  ['Formula', managed + 'registry.rs', 'tag="op",rename_all="snake_case",deny_unknown_fields',
    'Clone, Debug, PartialEq, Serialize, Deserialize'],
  ['Selection', managed + 'summary.rs', strictKind, 'Clone, Debug, Serialize, Deserialize, PartialEq, Eq'],
  ['Window', managed + 'summary.rs', strictKind, 'Clone, Debug, Serialize, Deserialize, PartialEq, Eq'],
  ['ComparisonRule', managed + 'summary.rs', strictKind],
  ['ManagedRequest', managed + 'session.rs', strictKind],
  ['ManagedReply', managed + 'session.rs', 'tag="kind",rename_all="snake_case"', 'Serialize'],
  ['PrintEvent', referenceCommands, 'tag="kind",rename_all="camelCase"', 'Serialize'],
  ['DailyTrendTarget', dailySource, 'tag="kind",rename_all="snake_case",deny_unknown_fields'],
  ['DailyTrendResult', dailySource, 'tag="kind",rename_all="snake_case"', 'Serialize'],
  ['PartsWatchAction', partsWatch, 'tag="kind",rename_all="snake_case",deny_unknown_fields'],
  ['ImportLayout', importForm, 'tag="kind",rename_all="snake_case",deny_unknown_fields'],
  ['PartsWorkbook', partsImport, 'tag="kind",rename_all="snake_case",deny_unknown_fields', 'Serialize, Deserialize'],
  ['LegacyReplacementChoice', partsImport, 'tag="kind",rename_all="snake_case",deny_unknown_fields'],
  ['UnifiedReportDeletion', 'management/unified_data_admin.rs', 'tag="kind",rename_all="snake_case",deny_unknown_fields'],
  ['GroupTreeAction', groupCommands, 'tag="kind",rename_all="snake_case"']
];
const commands = [
  ['native_managed_report', 'commands/personal/managed_reports.rs', 'NativeManagedReportArgs', 'ManagedReply'],
  ['shared_workspace_status', sharedCommands, 'SharedWorkspaceStatusArgs', 'WorkspaceStatus'],
  ['native_personal_switch_settings', 'commands/personal/personal_switch_settings.rs', 'NativePersonalSwitchSettingsArgs',
    'PersonalSwitchStatus', 'String', '#[cfg(not(feature = "ci-webview2"))] personal_switch_settings::'],
  ['smoke_generation', 'commands/isolated_smoke.rs', 'SmokeGenerationArgs',
    'serde_json::Value', 'String', '#[cfg(feature = "ci-webview2")] isolated_smoke::'],
  ['smoke_personal_switch_settings', 'commands/personal/personal_switch_smoke.rs', 'SmokePersonalSwitchSettingsArgs',
    'PersonalSwitchStatus', 'String', '#[cfg(feature = "ci-webview2")] personal_switch_smoke::'],
  ['smoke_personal_rename_source', 'commands/personal/personal_switch_smoke.rs', 'SmokePersonalRenameSourceArgs',
    'PersonalSourceRenameReceipt', 'String', '#[cfg(feature = "ci-webview2")] personal_switch_smoke::'],
  ['native_personal_rename_parts_source', sharedCommands, 'NativePersonalRenameSourceArgs',
    'PersonalSourceRenameReceipt', 'String', 'native_shared_runtime::'],
  ['shared_workspace_rename_parts_source', sharedCommands, 'SharedWorkspaceRenamePartsSourceArgs', 'WorkspaceStatus'],
  ['shared_workspace_parts_activation_preview', sharedCommands, 'PartsActivationPreviewArgs', 'PartsActivationPreview'],
  ['shared_workspace_parts_activation_apply', sharedCommands, 'PartsActivationApplyArgs', 'PartsActivationReceipt'],
  ['shared_workspace_return_to_v4', sharedCommands, 'SharedWorkspaceReturnArgs', 'Option<SharedWorkspaceReturnReceipt>', 'String', 'native_shared_runtime::'],
  ['native_period_span', analysisCommands, 'NativePeriodSpanArgs', 'storage::PeriodSpan'],
  ['native_filter_periods', analysisCommands, 'NativeFilterPeriodsArgs', 'storage::FilterPeriods'],
  ['native_dynamics_grid', analysisCommands, 'NativeDynamicsGridArgs', 'storage::DynamicsGrid'],
  ['native_daily_bounds', analysisCommands, 'NativeDailyBoundsArgs', 'storage::DailyBounds', 'AnalysisReadError'],
  ['native_daily_filter_context', analysisCommands, 'NativeDailyFilterContextArgs', 'storage::DailyFilterContext', 'AnalysisReadError'],
  ['native_quality_matrix_page', 'commands/native_coverage.rs', 'QualityMatrixPageArgs', 'QualityMatrixPage'],
  ['native_quality_matrix_reports', 'commands/native_coverage.rs', 'QualityMatrixReportsArgs', 'QualityMatrixReportsPage'],
  ['native_quality_matrix_reports_at_page', 'commands/native_pagination.rs', 'QualityMatrixReportsAtPageArgs', 'QualityMatrixReportsPage'],
  ['native_report_year', analysisCommands, 'NativeReportYearArgs', 'storage::ReportYear', 'AnalysisReadError'],
  ['native_daily_source_rollup', analysisCommands, 'NativeDailySourceRollupArgs', 'storage::DailyRollupPage', 'AnalysisReadError'],
  ['native_daily_analysis_compare', analysisCommands, 'NativeDailyAnalysisCompareArgs', 'storage::ComparisonDashboard', 'AnalysisReadError'],
  ['native_daily_analysis_compare_window', analysisCommands, 'NativeDailyAnalysisCompareWindowArgs', 'storage::SqlPage<storage::ComparisonValue>', 'AnalysisReadError'],
  ['native_daily_analysis_trends', analysisCommands, 'NativeDailyAnalysisTrendsArgs', 'storage::DailyTrendResult', 'AnalysisReadError'],
  ['native_daily_analysis_summary', analysisCommands, 'NativeDailyAnalysisSummaryArgs', 'storage::DailySummary', 'AnalysisReadError'],
  ['native_daily_structure', analysisCommands, 'NativeDailyStructureArgs', 'serde_json::Value', 'AnalysisReadError'],
  ['unified_pattern_page', unifiedCommands, 'UnifiedPatternPageArgs', 'PatternPage', 'AnalysisReadError'],
  ['native_import_form', importForm, 'NativeImportFormArgs', 'PartsWorkbook'],
  ['native_import_periods', importForm, 'NativeImportPeriodsArgs', 'Vec<String>'],
  ['native_parts_watch', partsWatch, 'NativePartsWatchArgs', 'PartsWatchStatus'],
  ['native_parts_import_sources', importCommands, 'NativePartsImportSourcesArgs', 'Vec<PartsSource>'],
  ['native_parts_import_preview', importCommands, 'NativePartsImportPreviewArgs', 'PartsImportReview'],
  ['native_parts_import_outcome', importCommands, 'NativePartsImportOutcomeArgs', 'serde_json::Value'],
  ['native_parts_import_apply', importCommands, 'NativePartsImportApplyArgs', 'PartsImportReview'],
  ['unified_name_options', unifiedCommands, 'UnifiedNameOptionsArgs', 'UnifiedNameOptions'],
  ['native_import_sheets', importCommands, 'NativeImportSheetsArgs', 'Vec<NativeWorksheet>'],
  ['native_analysis_index_page', analysisCommands, 'NativeAnalysisIndexPageArgs', 'NativeAnalysisProgress'],
  ['native_analysis_index_type', analysisCommands, 'NativeAnalysisIndexTypeArgs', 'usize'],
  ['native_delete_report', 'commands/native_management.rs', 'NativeDeleteReportArgs', 'ManagementReceipt'],
  ['unified_clear_reports', unifiedCommands, 'UnifiedClearReportsArgs', 'ManagementReceipt'],
  ['unified_report_deletion_count', unifiedCommands, 'UnifiedReportDeletionCountArgs', 'i64'],
  ['unified_delete_reports', unifiedCommands, 'UnifiedDeleteReportsArgs', 'ManagementReceipt'],
  ['unified_group_save', groupCommands, 'UnifiedGroupSaveArgs', 'ManagementReceipt'],
  ['unified_group_tree_edit', groupCommands, 'UnifiedGroupTreeEditArgs', 'ManagementReceipt'],
  ['unified_groups_delete', groupCommands, 'UnifiedGroupsDeleteArgs', 'ManagementReceipt'],
  ['unified_work_assign', groupCommands, 'UnifiedWorkAssignArgs', 'ManagementReceipt'],
  ['unified_works_assign', groupCommands, 'UnifiedWorksAssignArgs', 'ManagementReceipt'],
  ['unified_groups_export', groupCommands, 'UnifiedGroupsExportArgs', '()'],
  ['native_folder_import_session', importCommands, 'NativeFolderImportSessionArgs', 'Option<String>'],
  ['native_folder_import_preview', importCommands, 'NativeFolderImportPreviewArgs', 'NativeWideReview'],
  ['native_folder_import_apply', importCommands, 'NativeFolderImportApplyArgs', 'ImportReceipt'],
  ['native_backup_sqlite', 'main.rs', 'NativeBackupSqliteArgs', 'i64'],
  ['native_restore_pending', 'main.rs', 'NativeRestorePendingArgs', 'bool'],
  ['native_restore_preview', 'main.rs', 'NativeRestorePreviewArgs', 'storage::RestorePreview'],
  ['native_restore_copy', 'main.rs', 'NativeRestoreCopyArgs', 'storage::RestorePreview'],
  ['native_restore_schedule', 'main.rs', 'NativeRestoreScheduleArgs', 'storage::ScheduledRestore'],
  ['native_restore_cancel', 'main.rs', 'NativeRestoreCancelArgs', 'bool'],
  ['native_wide_import_preview', importCommands, 'NativeWideImportPreviewArgs', 'NativeWideReview'],
  ['native_wide_import_apply', importCommands, 'NativeWideImportApplyArgs', 'ImportReceipt'],
  ['native_legacy_import_preview', importCommands, 'NativeLegacyImportPreviewArgs', 'NativeWideReview'],
  ['native_legacy_import_apply', importCommands, 'NativeLegacyImportApplyArgs', 'ImportReceipt'],
  ['unified_changes_page', unifiedCommands, 'UnifiedChangesPageArgs', 'UnifiedChangesPage', 'AnalysisReadError'],
  ['unified_changes_csv', unifiedCommands, 'UnifiedChangesCsvArgs', '()'],
  ['reference_changes_print', referenceCommands, 'ReferenceChangesPrintArgs', 'Vec<String>'],
  ['native_daily_changes', referenceCommands, 'NativeDailyChangesArgs', 'ReferenceChangesPage', 'AnalysisReadError'],
  ['native_daily_changes_csv', referenceCommands, 'NativeDailyChangesCsvArgs', '()', 'AnalysisReadError'],
  ['native_daily_summary_csv', referenceCommands, 'NativeDailySummaryCsvArgs', '()', 'AnalysisReadError'],
  ['reference_changes_csv', referenceCommands, 'ReferenceChangesCsvArgs', '()'],
  ['reference_summary_csv', referenceCommands, 'ReferenceSummaryCsvArgs', '()']
];
const primitives = {
  String: 'string',
  "&'static str": 'string',
  bool: 'boolean',
  f64: 'number',
  i64: 'number',
  i32: 'number',
  u64: 'number',
  u16: 'number',
  u8: 'number',
  '[Division; 4]': '[Division, Division, Division, Division]',
  u32: 'number',
  usize: 'number',
  u128: 'number',
  '[String; 4]': '[string, string, string, string]',
  '()': 'null'
};
const structureNames = new Set([...structures, ...taggedUnions].map(([name]) => name));
structureNames.add('Action');
const qualifiedTypes = {
  'crate::storage::DailyDataScope': 'DailyDataScope',
  'storage::FilterPeriods': 'FilterPeriods',
  'storage::PeriodSpan': 'PeriodSpan',
  'storage::PeriodSpanRequest': 'PeriodSpanRequest',
  'storage::FilterPeriodRequest': 'FilterPeriodRequest',
  'storage::DynamicsGrid': 'DynamicsGrid',
  'storage::DynamicsGridRequest': 'DynamicsGridRequest',
  'crate::storage::Rule': 'Rule',
  'crate::storage::FolderImportRequest': 'FolderImportRequest',
  'crate::storage::UnifiedReportDeletion': 'UnifiedReportDeletion',
  'storage::RestorePreview': 'RestorePreview',
  'storage::ScheduledRestore': 'ScheduledRestore',
  'storage::DailySummary': 'DailySummary',
  'storage::DailyBoundsRequest': 'DailyBoundsRequest',
  'storage::DailyFilterContextRequest': 'DailyFilterContextRequest',
  'storage::DailyBounds': 'DailyBounds',
  'storage::DailyFilterContext': 'DailyFilterContext',
  'storage::DailySourceRollupRequest': 'DailySourceRollupRequest',
  'storage::CalendarRequest': 'CalendarRequest',
  'storage::ReportYear': 'ReportYear',
  'storage::DailyRollupPage': 'DailyRollupPage',
  'storage::DailyTrendRequest': 'DailyTrendRequest',
  'storage::DailyTrendResult': 'DailyTrendResult',
  'storage::ComparisonDashboard': 'ComparisonDashboard',
  'storage::SqlPage<storage::ComparisonValue>': '{ rows: ComparisonValue[]; total_rows: number }',
  'storage::DailySummaryRequest': 'DailySummaryRequest',
  'native_name_selection::Selection': 'string[] | { excludeGroups: string[] }',
  JavaScriptChannelId: 'TauriIpcChannel<ImportProgress>',
  'tauri::ipc::Channel<PrintEvent>': 'TauriIpcChannel<PrintEvent>',
  'serde_json::Value': 'unknown',
  Value: 'unknown'
};
const readRust = file => fs.readFileSync(path.join(rust, file), 'utf8').replace(/\r\n/g, '\n');
const camelCase = name => name.replace(/_([a-z])/g, (_, letter) => letter.toUpperCase());
const compactAttribute = attribute => attribute.replace(/\s*([=,])\s*/g, '$1');

function fieldType(rustType) {
  if (Object.hasOwn(primitives, rustType)) return primitives[rustType];
  if (Object.hasOwn(qualifiedTypes, rustType)) return qualifiedTypes[rustType];
  if (structureNames.has(rustType)) return rustType;
  const boxed = /^Box<(.+)>$/.exec(rustType);
  if (boxed) return fieldType(boxed[1]);
  const option = /^Option<(.+)>$/.exec(rustType);
  if (option) return `${fieldType(option[1])} | null`;
  const pair = /^\[(.+);\s*2\]$/.exec(rustType);
  if (pair) return `[${fieldType(pair[1])}, ${fieldType(pair[1])}]`;
  const list = /^Vec<(.+)>$/.exec(rustType);
  if (list) return `Array<${fieldType(list[1])}>`;
  const map = /^(?:HashMap|(?:std::collections::)?BTreeMap)<String,\s*(.+)>$/.exec(rustType);
  if (map) return `Record<string, ${fieldType(map[1])}>`;
  throw new Error(`Unsupported IPC field type: ${rustType}`);
}

function property(name, rustType, {optional = false, omitNull = false} = {}) {
  const option = /^Option<(.+)>$/.exec(rustType);
  const type = fieldType(option ? option[1] : rustType);
  return `  ${name}${optional ? '?' : ''}: ${type}${option && !omitNull ? ' | null' : ''};`;
}

function interfaceDeclaration(name, fields) {
  return `export interface ${name} {\n${fields.join('\n')}\n}`;
}

// Read only the Rust/serde forms used by these contracts. Unknown attributes fail the check.
function structDeclaration(name, file, direction = 'Serialize', configuration) {
  const definition = new RegExp(
    `^((?:#\\[[^\\n]+\\]\\n)+)(?:pub(?:\\(crate\\))? )?struct ${name} \\{([^}]+)\\n\\}`,
    'm'
  ).exec(readRust(file));
  const attributes = definition?.[1].trim().split('\n') ?? [];
  const derives = attributes.flatMap(attribute =>
    /^#\[derive\(([^)]+)\)\]$/.exec(attribute)?.[1].split(/,\s*/) ?? []);
  if (!direction.split(', ').every(trait => derives.some(derive => derive.replace(/^serde::/, '') === trait))) {
    throw new Error(`Missing expected ${direction} definition for ${name}`);
  }
  if (configuration && !attributes.includes(configuration)) throw new Error(`Missing configuration for ${name}`);
  const serdeAttributes = attributes.filter(attribute => attribute !== configuration && !attribute.startsWith('#[derive('));
  if (serdeAttributes.length > 1 || serdeAttributes.some(attribute =>
    !/^#\[serde\((?:rename_all="camelCase"(?:,deny_unknown_fields)?|deny_unknown_fields|default)\)\]$/.test(compactAttribute(attribute)))) {
    throw new Error(`Unsupported serde declaration for ${name}: ${serdeAttributes.join(' ')}`);
  }
  const camel = serdeAttributes.some(attribute => attribute.includes('rename_all'));
  const defaultInput = direction === 'Deserialize' && serdeAttributes.includes('#[serde(default)]');
  const fields = [];
  let rename;
  let flatten = false;
  let extendsClause = '';
  let optional = false;
  let omitNull = false;
  let skipped = false;
  // rustfmt may wrap a long serde attribute over several lines. Keep every
  // argument for the strict attribute checks below.
  const body = definition[2].replace(/#\[serde\(([^()[\]]*)\)\]/g, (_, args) =>
    '#[serde(' + args.trim().replace(/\s*\n\s*/g, ' ') + ')]');
  for (const line of body.trim().split('\n').map(line => line.trim())) {
    if (line.startsWith('//')) continue;
    // Only a standalone serde(skip) on one response field omits it from IPC.
    // Reject stacked attributes and a dangling skip instead of hiding the next field.
    if (skipped) {
      if (!/^(?:pub )?\w+: (?:[\w<> ,;[\]]|::)+,$/.test(line)) {
        throw new Error(`Unsupported serde declaration for ${name}: ${line}`);
      }
      skipped = false;
      continue;
    }
    const serde = compactAttribute(line);
    if (direction === 'Serialize' && serde === '#[serde(skip)]' && !flatten && !rename && !optional) {
      skipped = true;
      continue;
    }
    if (direction === 'Serialize' && serde === '#[serde(flatten)]') {
      flatten = true;
      continue;
    }
    // Deserialization defaults do not make a field optional in responses.
    if (direction === 'Serialize' && serde === '#[serde(default)]') continue;
    const renamed = /^#\[serde\(rename="(\w+)"(,skip_serializing_if="Option::is_none")?\)\]$/.exec(serde);
    if (renamed) {
      rename = renamed[1];
      optional = omitNull = Boolean(renamed[2]);
      continue;
    }
    if (direction === 'Serialize' && /^#\[serde\(skip_serializing_if="(?:Vec::is_empty|Option::is_none|std::ops::Not::not)"\)\]$/.test(serde)) {
      optional = omitNull = true;
      continue;
    }
    if (direction === 'Deserialize' && /^#\[serde\(default(?:,skip_serializing_if="Option::is_none"(?:,deserialize_with="present_option")?)?\)\]$/.test(serde)) {
      optional = true;
      omitNull = serde.includes('deserialize_with');
      continue;
    }
    const field = /^(?:pub )?(\w+): (.+),$/.exec(line);
    if (!field) throw new Error(`Unsupported serde declaration for ${name}: ${line}`);
    const key = rename || (camel ? camelCase(field[1]) : field[1]);
    const optionalInput = direction === 'Deserialize' && field[2].startsWith('Option<');
    if (flatten) {
      const wrapped = /^Option<(\w+)>$/.exec(field[2]);
      if (!wrapped || extendsClause) throw new Error(`Unsupported flattened field for ${name}: ${line}`);
      extendsClause = ` extends Partial<${fieldType(wrapped[1])}>`;
    } else {
      fields.push(property(key, field[2], {optional: optional || optionalInput || defaultInput, omitNull}));
    }
    flatten = false;
    rename = undefined;
    optional = false;
    omitNull = false;
  }
  if (skipped) throw new Error(`Dangling serde skip for ${name}`);
  return interfaceDeclaration(name + extendsClause, fields);
}

function taggedUnionDeclaration(name, file, serde, direction = 'Deserialize') {
  const definition = new RegExp(
    `^#\\[derive\\((?:Debug, (?:Clone, )?)?(?:serde::)?${direction}\\)\\]\\n#\\[serde\\(([^\\n]+)\\)\\]\\npub enum ${name} \\{\\n([^]*?)^\\}`,
    'm'
  ).exec(readRust(file));
  if (!definition || compactAttribute(definition[1]) !== serde) {
    throw new Error(`Unsupported serde declaration for ${name}`);
  }
  // Record variants may use a trailing comma on the last field when wrapped.
  const body = definition[2].replace(/\{([^{}]*)\}/g, (_, contents) => {
    const fields = contents.trim().replace(/,$/, '').replace(/\s*\n\s*/g, ' ');
    return fields ? '{ ' + fields + ' }' : '{}';
  });
  const key = serde.startsWith('tag="op",') ? 'op' : 'kind';
  const variants = body.trim().split('\n').map(line => {
    const variant = /^(\w+)(?: \{(?: (.+) )?\})?,$/.exec(line.trim());
    if (!variant) throw new Error(`Unsupported ${name} variant: ${line}`);
    const tag = variant[1][0].toLowerCase() + variant[1].slice(1).replace(/[A-Z]/g, letter => '_' + letter.toLowerCase());
    const fields = (variant[2]?.split(', ') ?? []).map(field => {
      // One lossless binary64 coefficient. Refuse any other adapter or
      // wire type, including a silent change back to a JSON number.
      if (name === 'Formula' && tag === 'ratio' &&
          compactAttribute(field) === '#[serde(with="coefficient")] factor: f64') {
        const adapter = /^mod coefficient \{\n([^]*?)^\}/m.exec(readRust(file))?.[1];
        if (!adapter?.includes('out.serialize_str(&text)') || !adapter.includes('String::deserialize(input)')) {
          throw new Error('Unsupported Formula coefficient adapter');
        }
        return 'factor: string';
      }
      const match = /^(\w+): (.+)$/.exec(field);
      if (!match) throw new Error(`Unsupported ${name} field: ${field}`);
      const [ , fieldName, rustType ] = match;
      const optional = rustType.startsWith('Option<') ? '?' : '';
      return `${fieldName}${optional}: ${fieldType(rustType)}`;
    });
    return `  | { ${[`${key}: '${tag}'`, ...fields].join('; ')} }`;
  });
  return `export type ${name} =\n${variants.join('\n')};`;
}

// command_args! deserializes each member from the same flat invocation.
function expandCommandArgs(source, line) {
  const group = /^args: (\w+Args),?$/.exec(line);
  if (!group) return [line];
  const definition = new RegExp('^command_args!\\(' + group[1] + ' \\{\\n([^}]+)\\}\\);', 'm').exec(source);
  if (!definition) throw new Error('Missing command arguments for ' + group[1]);
  return definition[1].trim().split('\n').map(member => {
    const field = /^(\w+): (.+) => "(\w+)",$/.exec(member.trim());
    if (!field || field[3] !== camelCase(field[1])) {
      throw new Error('IPC contract changed in ' + group[1] + ' ' + member.trim());
    }
    return field[1] + ': ' + field[2];
  });
}

function commandDeclaration(command, file, args, result, error = 'String') {
  const source = readRust(file);
  const signature = new RegExp(
    `^#\\[tauri::command\\]\\n(?:pub )?async fn ${command}\\(([^)]*)\\) -> Result<([^,\\n]+), ${error}> \\{`,
    'm'
  ).exec(source);
  if (!signature || signature[2] !== result) {
    throw new Error(`Expected the ${command} command to return ${result} with default Tauri argument casing`);
  }
  const fields = [];
  for (const line of signature[1].trim().split(/,\s*(?=\w+:)|\n/).map(line => line.trim()).filter(Boolean).flatMap(line => expandCommandArgs(source, line))) {
    const field = /^(\w+): (.+?)(?:,)?$/.exec(line);
    if (!field) throw new Error(`Unsupported ${command} argument: ${line}`);
    if (/^(?:tauri::)?(?:AppHandle|Webview|WebviewWindow)$/.test(field[2])) continue;
    if (field[1] === 'control' && field[2] === 'Option<JavaScriptChannelId>') {
      fields.push('  control?: TauriIpcChannel<string> | null;');
    } else {
      fields.push(property(camelCase(field[1]), field[2], {optional: field[2].startsWith('Option<')}));
    }
  }
  return interfaceDeclaration(args, fields);
}

const handler = /\.invoke_handler\(tauri::generate_handler!\[([^]+?)\]\)/.exec(readRust('main.rs'));
const registered = new Set(handler?.[1].split(',').map(name => name.trim().replace(/\s+/g, ' ')));
for (const [command, , , , , registration = ''] of commands) {
  if (!registered.has(registration + command)) throw new Error(`IPC command is not registered: ${command}`);
}

function managedAction() {
  const action = /^#\[derive\(Clone, Copy, Debug, PartialEq, Eq, Serialize\)\]\n#\[serde\(rename_all = "snake_case"\)\]\npub enum Action \{\n((?: +[A-Z][a-z]+,\n)+)\}/m
    .exec(readRust(managed + 'import.rs'));
  if (!action) throw Error('Unexpected import action');
  const names = action[1].trim().split(',').filter(Boolean).map(value => "'" + value.trim().toLowerCase() + "'");
  return 'export type Action = ' + names.join(' | ') + ';';
}
const declarations = [
  managedAction(),
  ...commands.map(command => commandDeclaration(...command)),
  ...structures.map(structure => structDeclaration(...structure)),
  ...taggedUnions.map(union => taggedUnionDeclaration(...union)),
  interfaceDeclaration('IpcCommands', commands.map(([command, , args, result]) =>
    `  ${command}: { args: ${args}; result: ${fieldType(result)} };`))
];
const contract = '// Generated from Rust by npm run generate:ipc.\n\n' + declarations.join('\n\n') + '\n';

if (process.argv.includes('--write')) {
  fs.writeFileSync(output, contract);
} else if (fs.readFileSync(output, 'utf8').replace(/\r\n/g, '\n') !== contract) {
  throw new Error('IPC contract changed. Run npm run generate:ipc and update affected bridge calls.');
}
