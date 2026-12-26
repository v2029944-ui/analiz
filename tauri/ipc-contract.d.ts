// Generated from Rust by npm run generate:ipc.

export type Action = 'add' | 'replace' | 'unchanged';

export interface NativeManagedReportArgs {
  workspaceToken: string;
  request: ManagedRequest;
}

export interface SharedWorkspaceStatusArgs {

}

export interface NativePersonalSwitchSettingsArgs {
  workspaceToken: string;
  revision: number;
  action: string;
  archive?: string | null;
}

export interface SmokeGenerationArgs {
  action: string;
  workspaceToken: string;
  ticket?: string | null;
  sourceId?: string | null;
  decision?: unknown | null;
}

export interface SmokePersonalSwitchSettingsArgs {
  workspaceToken: string;
  revision: number;
  action: string;
  archive?: string | null;
}

export interface SmokePersonalRenameSourceArgs {
  workspaceToken: string;
  revision: number;
  sourceId: string;
  name: string;
}

export interface NativePersonalRenameSourceArgs {
  workspaceToken: string;
  revision: number;
  sourceId: string;
  name: string;
}

export interface SharedWorkspaceRenamePartsSourceArgs {
  workspaceToken: string;
  generation: number;
  sourceId: string;
  name: string;
}

export interface PartsActivationPreviewArgs {
  workspaceToken: string;
}

export interface PartsActivationApplyArgs {
  workspaceToken: string;
  preview: PartsActivationPreview;
  clientsConfirmed: boolean;
}

export interface SharedWorkspaceReturnArgs {
  workspaceToken: string;
  revision: number;
}

export interface NativePeriodSpanArgs {
  request: PeriodSpanRequest;
}

export interface NativeFilterPeriodsArgs {
  request: FilterPeriodRequest;
}

export interface NativeDynamicsGridArgs {
  request: DynamicsGridRequest;
}

export interface NativeDailyBoundsArgs {
  request: DailyBoundsRequest;
  workspaceToken?: string | null;
  control?: TauriIpcChannel<string> | null;
}

export interface NativeDailyFilterContextArgs {
  request: DailyFilterContextRequest;
  workspaceToken?: string | null;
  control?: TauriIpcChannel<string> | null;
}

export interface QualityMatrixPageArgs {
  revision: number;
  reportType: string;
  from: string;
  to: string;
  organizations: Array<string>;
  dailyData?: DailyDataScope | null;
  pageIndex?: number | null;
  workspaceToken?: string | null;
}

export interface QualityMatrixReportsArgs {
  revision: number;
  reportType: string;
  start: string;
  organization?: string | null;
  after?: string | null;
  limit: number;
  workspaceToken?: string | null;
}

export interface QualityMatrixReportsAtPageArgs {
  dailyData?: DailyDataScope | null;
  revision: number;
  reportType: string;
  start: string;
  organization?: string | null;
  pageIndex: number;
  limit: number;
  workspaceToken?: string | null;
}

export interface NativeReportYearArgs {
  request: CalendarRequest;
  workspaceToken?: string | null;
  control?: TauriIpcChannel<string> | null;
}

export interface NativeDailySourceRollupArgs {
  request: DailySourceRollupRequest;
  selectedNames?: string[] | { excludeGroups: string[] } | null;
  workspaceToken?: string | null;
  control?: TauriIpcChannel<string> | null;
}

export interface NativeDailyAnalysisCompareArgs {
  request: DailySummaryRequest;
  selectedNames?: string[] | { excludeGroups: string[] } | null;
  includeWorkLeaders?: boolean | null;
  workspaceToken?: string | null;
  control?: TauriIpcChannel<string> | null;
}

export interface NativeDailyAnalysisCompareWindowArgs {
  request: DailySummaryRequest;
  selectedNames?: string[] | { excludeGroups: string[] } | null;
  organization?: string | null;
  pageIndex: number;
  limit: number;
  workspaceToken?: string | null;
  control?: TauriIpcChannel<string> | null;
}

export interface NativeDailyAnalysisTrendsArgs {
  request: DailyTrendRequest;
  selectedNames?: string[] | { excludeGroups: string[] } | null;
  workspaceToken?: string | null;
  control?: TauriIpcChannel<string> | null;
}

export interface NativeDailyAnalysisSummaryArgs {
  request: DailySummaryRequest;
  selectedNames?: string[] | { excludeGroups: string[] } | null;
  workspaceToken?: string | null;
  control?: TauriIpcChannel<string> | null;
}

export interface NativeDailyStructureArgs {
  request: DailySummaryRequest;
  selectedNames?: string[] | { excludeGroups: string[] } | null;
  metric: string;
  structureLimit: number;
  workspaceToken?: string | null;
  control?: TauriIpcChannel<string> | null;
}

export interface UnifiedPatternPageArgs {
  request: AdvancedRequest;
  mode: string;
  windowSize: number;
  options: UnifiedPatternOptions;
  after?: string | null;
  pageIndex?: number | null;
  dailyData?: DailyDataScope | null;
  workspaceToken?: string | null;
  control?: TauriIpcChannel<string> | null;
}

export interface NativeImportFormArgs {
  form: ImportForm;
}

export interface NativeImportPeriodsArgs {
  kind: string;
  start: string;
  count: number;
}

export interface NativePartsWatchArgs {
  workspaceToken: string;
  action: PartsWatchAction;
}

export interface NativePartsImportSourcesArgs {
  workspaceToken: string;
}

export interface NativePartsImportPreviewArgs {
  control?: TauriIpcChannel<string> | null;
  source: string;
  options: PartsWorkbook;
  sourceId: string;
  workspaceToken: string;
  replaceLegacy?: boolean | null;
}

export interface NativePartsImportOutcomeArgs {
  workspaceToken: string;
  reviewToken: string;
  attemptId: string;
}

export interface NativePartsImportApplyArgs {
  attemptId?: string | null;
  control?: TauriIpcChannel<string> | null;
  source: string;
  options: PartsWorkbook;
  sourceId: string;
  reviewToken: string;
  confirmation: PartsImportConfirmation;
  workspaceToken: string;
  legacyChoice?: LegacyReplacementChoice | null;
}

export interface UnifiedNameOptionsArgs {
  revision: number;
  search: string;
  after?: string | null;
  limit: number;
  pageIndex?: number | null;
  selectedKeys?: Array<string> | null;
  allSeries?: boolean | null;
  parentKey?: string | null;
  workPicker?: boolean | null;
  excludedGroupKeys?: Array<string> | null;
  workspaceToken?: string | null;
}

export interface NativeImportSheetsArgs {
  source: string;
  rule?: Rule | null;
  workspaceToken?: string | null;
}

export interface NativeAnalysisIndexPageArgs {
  revision: number;
  reportType: string;
  after?: NativeReportCursor | null;
  limit: number;
  workspaceToken?: string | null;
}

export interface NativeAnalysisIndexTypeArgs {
  revision: number;
  reportType: string;
  control?: TauriIpcChannel<string> | null;
  workspaceToken?: string | null;
}

export interface NativeDeleteReportArgs {
  revision: number;
  id: string;
  workspaceToken?: string | null;
  expectedGeneration?: number | null;
}

export interface UnifiedClearReportsArgs {
  revision: number;
  workspaceToken?: string | null;
  expectedGeneration?: number | null;
}

export interface UnifiedReportDeletionCountArgs {
  revision: number;
  scope: UnifiedReportDeletion;
  workspaceToken?: string | null;
}

export interface UnifiedDeleteReportsArgs {
  revision: number;
  scope: UnifiedReportDeletion;
  confirmedCount: number;
  workspaceToken?: string | null;
  expectedGeneration?: number | null;
}

export interface UnifiedGroupSaveArgs {
  revision: number;
  handle?: string | null;
  id: string;
  name: string;
  works: Array<string>;
  workspaceToken?: string | null;
}

export interface UnifiedGroupTreeEditArgs {
  revision: number;
  action: GroupTreeAction;
  workspaceToken?: string | null;
  expectedGeneration?: number | null;
}

export interface UnifiedGroupsDeleteArgs {
  revision: number;
  handles?: Array<string> | null;
  confirmedCount: number;
  backup?: string | null;
  confirmed: boolean;
  workspaceToken?: string | null;
  expectedGeneration?: number | null;
}

export interface UnifiedWorkAssignArgs {
  revision: number;
  work: string;
  group?: string | null;
  workspaceToken?: string | null;
}

export interface UnifiedWorksAssignArgs {
  revision: number;
  works: Array<string>;
  group?: string | null;
  workspaceToken?: string | null;
}

export interface UnifiedGroupsExportArgs {
  revision: number;
  destination: string;
  workspaceToken?: string | null;
}

export interface NativeFolderImportSessionArgs {
  enabled: boolean;
  workspaceToken?: string | null;
}

export interface NativeFolderImportPreviewArgs {
  request: FolderImportRequest;
  workspaceToken?: string | null;
}

export interface NativeFolderImportApplyArgs {
  request: FolderImportRequest;
  reviewToken: string;
  workspaceToken?: string | null;
}

export interface NativeBackupSqliteArgs {
  destination: string;
  workspaceToken?: string | null;
}

export interface NativeRestorePendingArgs {
  workspaceToken?: string | null;
}

export interface NativeRestorePreviewArgs {
  source: string;
  workspaceToken?: string | null;
}

export interface NativeRestoreCopyArgs {
  source: string;
  verification: string;
  destination: string;
  workspaceToken?: string | null;
}

export interface NativeRestoreScheduleArgs {
  source: string;
  verification: string;
  revision?: number | null;
  workspaceToken?: string | null;
}

export interface NativeRestoreCancelArgs {
  workspaceToken?: string | null;
}

export interface NativeWideImportPreviewArgs {
  source: string;
  options: WideOptions;
  workspaceToken?: string | null;
}

export interface NativeWideImportApplyArgs {
  attemptId?: string | null;
  source: string;
  options: WideOptions;
  reviewToken: string;
  confirmation: NativeWideConfirmation;
  workspaceToken?: string | null;
  progress?: TauriIpcChannel<ImportProgress> | null;
  control?: TauriIpcChannel<string> | null;
}

export interface NativeLegacyImportPreviewArgs {
  source: string;
  options: LegacyOptions;
  workspaceToken?: string | null;
}

export interface NativeLegacyImportApplyArgs {
  attemptId?: string | null;
  source: string;
  options: LegacyOptions;
  reviewToken: string;
  confirmation: NativeWideConfirmation;
  workspaceToken?: string | null;
  progress?: TauriIpcChannel<ImportProgress> | null;
  control?: TauriIpcChannel<string> | null;
}

export interface UnifiedChangesPageArgs {
  request: AdvancedRequest;
  dailyData?: DailyDataScope | null;
  options: UnifiedChangeOptions;
  after?: string | null;
  pageIndex?: number | null;
  workspaceToken?: string | null;
  control?: TauriIpcChannel<string> | null;
}

export interface UnifiedChangesCsvArgs {
  request: AdvancedRequest;
  dailyData?: DailyDataScope | null;
  options: UnifiedChangeOptions;
  destination: string;
  workspaceToken?: string | null;
  control?: TauriIpcChannel<string> | null;
}

export interface ReferenceChangesPrintArgs {
  request?: ReferenceChangesRequest | null;
  dailyRequest?: DailyChangesRequest | null;
  batches: TauriIpcChannel<PrintEvent>;
  workspaceToken?: string | null;
}

export interface NativeDailyChangesArgs {
  request: DailyChangesRequest;
  workspaceToken?: string | null;
  control?: TauriIpcChannel<string> | null;
}

export interface NativeDailyChangesCsvArgs {
  request: DailyChangesRequest;
  destination: string;
  workspaceToken?: string | null;
  control?: TauriIpcChannel<string> | null;
}

export interface NativeDailySummaryCsvArgs {
  request: DailyChangesRequest;
  destination: string;
  pairedAverages?: boolean | null;
  workspaceToken?: string | null;
  control?: TauriIpcChannel<string> | null;
}

export interface ReferenceChangesCsvArgs {
  request: ReferenceChangesRequest;
  destination: string;
  workspaceToken?: string | null;
}

export interface ReferenceSummaryCsvArgs {
  request: ReferenceChangesRequest;
  destination: string;
  pairedAverages?: boolean | null;
  workspaceToken?: string | null;
}

export interface Column {
  index: number;
  title: string;
}

export interface Layout {
  sheet: string;
  header: number;
  start: number;
  columns: Array<Column>;
}

export interface RawRow {
  line: number;
  division: string;
  work: string;
  values: Array<number | null>;
}

export interface SheetRef {
  name: string;
  key: string;
}

export interface HeaderSample {
  sheets: Array<SheetRef>;
  sheet: string;
  columns: Array<Column>;
}

export interface Stamp {
  database: string;
  epoch: string;
  revision: number;
  head: string;
}

export interface Snapshot {
  stamp: Stamp;
  registry: Registry;
}

export interface Division {
  id: string;
  name: string;
}

export interface Source {
  id: string;
  name: string;
  archived: boolean;
}

export interface View {
  id: string;
  name: string;
  description: string;
  classic: boolean;
  archived: boolean;
  versions: Array<Definition>;
}

export interface Profile {
  id: string;
  name: string;
  view: string;
  archived: boolean;
  versions: Array<Mapping>;
}

export interface Registry {
  divisions: [Division, Division, Division, Division];
  sources: Array<Source>;
  views: Array<View>;
  profiles: Array<Profile>;
}

export interface Field {
  name: string;
  unit: string;
  required: boolean;
  nonnegative: boolean;
  digits: number;
}

export interface Definition {
  fields: Array<Field>;
  result: string;
  unit: string;
  digits: number;
  formula: Formula;
}

export interface Mapping {
  definition: number;
  layout: Layout;
}

export interface Period {
  first: string;
  last: string;
}

export interface Binding {
  view: string;
  definition: number;
  profile: string;
  version: number;
  source: string;
  period: Period;
}

export interface Query {
  view: string;
  definition: number;
  sources: Selection;
  window: Window;
}

export interface Metrics {
  rows: number;
  known: Array<number>;
  sums: Array<number | null>;
  result: number | null;
  paired_sum: number | null;
  paired_quantity: number | null;
  known_per_quantity: number | null;
}

export interface DivisionResult {
  id: string;
  metrics: Metrics;
}

export interface Summary {
  stamp: Stamp;
  period: Period | null;
  documents: number;
  days: number;
  divisions: Array<DivisionResult>;
  total: Metrics;
  excluded_versions: Array<number>;
  partial: Array<Period>;
}

export interface DetailPage {
  offset: number;
  limit: number;
}

export interface AnalysisOptions {
  trend: boolean;
  comparison: ComparisonRule;
  detail?: DetailPage | null;
}

export interface ReportInterval {
  period: Period;
  documents: number;
  metrics: Metrics;
}

export interface ReportLine {
  source: string;
  period: Period;
  division: string;
  work: string;
  metrics: Metrics;
  out_of_range: boolean;
}

export interface ReportAnalysis {
  summary: Summary;
  baseline: Summary | null;
  trend: Array<ReportInterval>;
  detail: Array<ReportLine>;
}

export interface ReportBlock {
  kind: string;
  title: string;
  caption: string;
  headers: Array<string>;
  rows: Array<Array<string>>;
  footer?: Array<string> | null;
}

export interface ReportSheet {
  meta: Array<[string, string]>;
  blocks: Array<ReportBlock>;
}

export interface Peer {
  binding: Binding;
  archived: boolean;
  same_file: boolean;
  same_facts: boolean;
  common_rows: number;
  metrics: Metrics;
}

export interface Preview {
  stamp: Stamp;
  binding: Binding;
  action: Action;
  needs_together: boolean;
  previous: Metrics | null;
  previous_version: number | null;
  previous_divisions: Array<DivisionResult>;
  incoming_divisions: Array<DivisionResult>;
  before: Metrics;
  incoming: Metrics;
  after: Metrics;
  sample: Array<RawRow>;
  peers: Array<Peer>;
}

export interface Approvals {
  replace: boolean;
  together: boolean;
}

export interface FilterPeriodRequest {
  kind: string;
  current: RangeQuery;
  rule: string;
  custom?: string | null;
  customEnd?: string | null;
  bounds?: RangeQuery | null;
}

export interface FilterPeriods {
  base: RangeQuery;
  previous: RangeQuery | null;
  next: RangeQuery | null;
  days: number;
  baseDays: number;
  months: number;
}

export interface PeriodSpanRequest {
  source: string;
  displayType: string;
  range: RangeQuery;
  base?: RangeQuery | null;
}

export interface PeriodSpan {
  days: number;
  baseDays: number | null;
  historyGrouping: string | null;
  changeMethod: string;
}

export interface DynamicsGridRequest {
  source: string;
  step: string;
  before: RangeQuery;
  after: RangeQuery;
}

export interface ChartPeriod {
  start: string;
  actualStart: string;
  end: string;
  days: number;
  partial: boolean;
}

export interface DynamicsGrid {
  before: Array<ChartPeriod>;
  after: Array<ChartPeriod>;
  chunkSize: number;
  beforeDays: number;
  afterDays: number;
}

export interface PersonalSourceRenameReceipt {
  revision: number;
  sources: Array<PartsSource>;
}

export interface DailyDataScope {
  source_id: string | null;
}

export interface DailySummaryRequest {
  revision: number;
  data: DailyDataScope;
  organizations: Array<string>;
  base: RangeQuery;
  current: RangeQuery;
}

export interface DailySummary {
  revision: number;
  data: DailyDataScope;
  base: RangeSummary;
  current: RangeSummary;
}

export interface DailyTrendRequest {
  revision: number;
  data: DailyDataScope;
  organizations: Array<string>;
  range: RangeQuery;
  grouping: string;
  target: DailyTrendTarget;
}

export interface DailyFilterScope {
  revision: number;
  data: DailyDataScope;
  organizations: Array<string>;
  range: RangeQuery;
}

export interface DailyBoundsRequest {
  revision: number;
  data: DailyDataScope;
  organizations: Array<string>;
}

export interface DailyFilterContextRequest {
  scope: DailyFilterScope;
  search: string;
  page_index: number;
  limit: number;
  selected_keys: Array<string>;
}

export interface DailyFilterDay {
  day: string;
  covered_organizations: number;
  missing_organizations: number;
}

export interface DailyFilterOrganization {
  name: string;
  covered_days: number;
}

export interface DailyFilterName {
  key: string;
  name: string;
  kind: string;
  available: boolean;
}

export interface DailyBounds {
  revision: number;
  data: DailyDataScope;
  sources: Array<PartsSource>;
  first_day: string | null;
  last_day: string | null;
}

export interface DailyFilterContext {
  revision: number;
  data: DailyDataScope;
  sources: Array<PartsSource>;
  first_day: string | null;
  last_day: string | null;
  days: Array<DailyFilterDay>;
  organizations: Array<DailyFilterOrganization>;
  candidates: Array<DailyFilterName>;
  candidate_count: number;
  selected: Array<DailyFilterName>;
}

export interface DailySourceRollupRequest {
  scope: DailyFilterScope;
  grouping: string;
  after?: string | null;
  limit: number;
}

export interface DailyRollupPage {
  granularity: string;
  points: Array<DailyRollupPoint>;
  next_cursor: string | null;
}

export interface DailyRollupPoint {
  start: string;
  days: number;
  missing: number;
  available_reports: number;
  complete: boolean;
  total: AnalysisTotals;
  available_total: AnalysisTotals;
  source_quality?: string;
  quantity_missing_rows: boolean;
  amount_missing_rows: boolean;
}

export interface CalendarRequest {
  revision: number;
  year: number;
  data?: DailyDataScope | null;
  organizations: Array<string>;
}

export interface ReportYear {
  months: Array<ReportMonth>;
  annual: DailyRollupPoint;
  known_quality: boolean;
}

export interface ReportDay {
  point: DailyRollupPoint;
  status: string;
  warned: boolean;
  unknown_quality: boolean;
  outside_selection: boolean;
  zero: boolean;
}

export interface ReportMonth {
  days: Array<ReportDay>;
  point: DailyRollupPoint;
  status: string;
  loaded: number;
  reports: number;
  warnings: number;
  sources: Array<string>;
  warned: boolean;
  unknown_quality: boolean;
}

export interface QualityMatrixPeriod {
  start: string;
  end: string;
  unassigned_invalid: number;
}

export interface QualityMatrixCell {
  start: string;
  available: boolean;
  matching_reports: number;
  invalid_reports: number;
  duplicate_reports: number;
  overlap_reports: number;
  shifted_reports: number;
  warned_reports: number;
  count: number | null;
  amount: number | null;
  numeric_zero: boolean;
  has_activity: boolean;
}

export interface QualityMatrixRow {
  organization: string;
  cells: Array<QualityMatrixCell>;
}

export interface QualityMatrixPage {
  revision: number;
  report_type: string;
  page_index: number;
  page_size: number;
  total_periods: number;
  periods: Array<QualityMatrixPeriod>;
  rows: Array<QualityMatrixRow>;
}

export interface QualityMatrixReport {
  id: string;
  start: string;
  end: string;
  source_name: string | null;
  valid: boolean;
  issue: string | null;
  warned: boolean;
  duplicate: boolean;
  overlap: boolean;
  shifted: boolean;
}

export interface QualityMatrixReportsPage {
  total_rows: number;
  revision: number;
  rows: Array<QualityMatrixReport>;
  next: string | null;
}

export interface WorkspaceStatus {
  personal_database_path: string;
  mode: string;
  folder: string | null;
  generation: number | null;
  available: boolean;
  error: string | null;
  pending: boolean;
  report_parts: boolean;
  auto_import_blocked: boolean;
  manual_retry_only: boolean;
  daily_source_filters: boolean;
  personal_excel: boolean;
  parts_only?: boolean;
  parts_restore_available?: boolean;
  parts_folder_available?: boolean;
  diagnostic_personal_excel?: boolean;
  diagnostic_personal_switch?: boolean;
  personal_switch_available?: boolean;
  shared_parts_activation_smoke?: boolean;
  shared_parts_activation_available?: boolean;
  shared_parts_return_available?: boolean;
  workspace_token: string;
  retention_enabled: boolean;
  retention_limit: number | null;
  retention_warning: string | null;
  startup?: SharedStartupTimings;
}

export interface PersonalSwitchStatus {
  schema: number;
  pendingVersion: number | null;
  targetSchema: number | null;
  canCancel: boolean;
  archiveChoiceRequired?: boolean;
}

export interface SharedStartupTimings {
  verification_ms: number;
  checkout_ms: number;
}

export interface PartsActivationPreview {
  folder: string;
  generation: number;
  revision: number;
  digest: string;
}

export interface PartsActivationReceipt {
  status: WorkspaceStatus;
  backupPath: string;
}

export interface SharedWorkspaceReturnReceipt {
  folder: string;
  generation: number;
  revision: number;
  digest: string;
  v6Backup: string;
  v6Verification: string;
}

export interface TimelinePoint {
  interval: ChartPeriod;
  metric_status: MetricStatus;
  first_start: string;
  last_start: string;
  has_activity: boolean;
  start: string;
  periods: number;
  missing: number;
  total: AnalysisTotals;
  available_total: AnalysisTotals;
}

export interface TimelineSummary {
  granularity: string;
  points: Array<TimelinePoint>;
  zero_buckets_with_nonzero_works: Array<string>;
  buckets_with_reports: Array<string>;
}

export interface OrganizationTrendSeries {
  organization: string;
  points: Array<TimelinePoint>;
}

export interface OrganizationTrends {
  granularity: string;
  selected_organizations: number;
  series: Array<OrganizationTrendSeries>;
  buckets_with_reports: Array<string>;
}

export interface WorkTrendSummary {
  key: string;
  name: string;
  kind: string;
  granularity: string;
  points: Array<TimelinePoint>;
}

export interface ComparisonDashboard {
  summary: ComparisonSummary;
  divisions: Array<DivisionPeriodChange>;
  organization_ranges: OrganizationComparisonRanges;
  top_amount: Array<ComparisonValue>;
  top_count: Array<ComparisonValue>;
  amount_leaders: WorkLeaders;
  count_leaders: WorkLeaders;
  top_average: Array<ComparisonValue>;
}

export interface OrganizationComparisonRanges {
  before: Array<OrganizationSummary>;
  after: Array<OrganizationSummary>;
}

export interface OrganizationDifferences {
  amount: [number | null, number | null];
  count: [number | null, number | null];
  average: [number | null, number | null];
}

export interface OrganizationSummary {
  metric_status: MetricStatus;
  available_reports: number;
  org: string;
  amount_share: number | null;
  differences?: OrganizationDifferences;
  average_source_work?: string;
  complete: boolean;
  missing: number;
  amount_missing_rows: boolean;
  quantity_missing_rows: boolean;
  total: AnalysisTotals;
  available_total: AnalysisTotals;
}

export interface AdvancedRequest {
  revision: number;
  source: string;
  displayType: string;
  organizations: Array<string>;
  selectedNames: string[] | { excludeGroups: string[] };
  query: ChangeQuery;
}

export interface UnifiedPatternOptions {
  range_window?: boolean;
  baseline?: RangeQuery | null;
  search: string;
  status: string;
}

export interface PatternPage {
  total_rows: number;
  rows: Array<unknown>;
  next: string | null;
  used: number;
  expected: number;
  previous_used: number;
  baseline_from: string;
  baseline_to: string;
  current_from: string;
  current_to: string;
  current_complete: boolean;
  current_amount_incomplete: boolean;
}

export interface UnifiedChangeOptions {
  metrics: Array<string>;
  mode: string;
  search: string;
  direction: string;
  sort: string;
}

export interface UnifiedChangeSummary {
  rows: number;
  grown: number;
  fallen: number;
  new: number;
  gone: number;
  top_count: ChangeValue | null;
  top_amount: ChangeValue | null;
  top_average: ChangeValue | null;
  rows_with_missing_amount: number;
  totals: ChangesSummary;
}

export interface UnifiedChangesPage {
  rows: Array<ChangeValue>;
  next: string | null;
  total_rows: number;
  summary: UnifiedChangeSummary;
  missing_examples: Array<ChangePair>;
  first_base: string | null;
  last_current: string | null;
}

export interface ChangeQuery {
  method: string;
  from: string;
  to: string;
  percent: number;
  min_count: number;
  min_amount: number;
}

export interface ChangeValue {
  key: string;
  name: string;
  kind: string;
  org: string;
  baseStart: string;
  currentStart: string;
  status: string;
  count: ChangeMeasure | null;
  amount: ChangeMeasure | null;
  average: AverageChange;
  observedAmountBefore?: number;
  observedAmountAfter?: number;
}

export interface ChangesSummary {
  count: ChangeMeasure | null;
  amount: ChangeMeasure | null;
  average: AverageChange;
  rows: number;
  new: number;
  gone: number;
  existing: number;
  missing_pairs: number;
  partial_pairs: number;
  import_warning_pairs: number;
  invalid_reports: number;
  duplicate_issues: number;
  overlap_issues: number;
}

export interface ChangePair {
  current_start: string;
  base_start: string;
  org: string;
  missing_base: boolean;
  missing_current: boolean;
  import_warning: boolean;
}

export interface ComparisonSummary {
  before: RangeSummary;
  after: RangeSummary;
  values: number;
  summary_average: AverageChange;
  count: ChangeMeasure | null;
  amount: ChangeMeasure | null;
  average: AverageChange;
}

export interface ComparisonValue {
  key: string;
  name: string;
  kind: string;
  status: string | null;
  count: ChangeMeasure | null;
  amount: ChangeMeasure | null;
  average: AverageChange;
  available?: AnalysisTotals;
  observed_before?: AnalysisTotals;
  observed_after?: AnalysisTotals;
}

export interface DivisionPeriodChange {
  organization: string;
  before: AnalysisTotals;
  after: AnalysisTotals;
  before_complete: boolean;
  after_complete: boolean;
  before_observed: boolean;
  after_observed: boolean;
  count: ChangeMeasure | null;
  amount: ChangeMeasure | null;
}

export interface WorkLeaders {
  up: Array<WorkLeader>;
  down: Array<WorkLeader>;
}

export interface WorkLeader {
  name: string;
  delta: number;
  percent: number | null;
  is_new: boolean;
}

export interface ChangeMeasure {
  base: number;
  current: number;
  delta: number;
  percent: number | null;
  negative: boolean;
  smallBase: boolean;
  notable: boolean;
  significant: boolean;
}

export interface AverageChange extends Partial<AverageFlags> {
  base: number | null;
  current: number | null;
  delta: number | null;
  percent: number | null;
}

export interface AverageFlags {
  negative: boolean;
  smallBase: boolean;
  notable: boolean;
  significant: boolean;
}

export interface RangeQuery {
  from: string;
  to: string;
}

export interface RangeSummary {
  metric_status: MetricStatus;
  single_missing: MissingPeriod | null;
  complete: boolean;
  periods: number;
  organizations: number;
  missing: number;
  values: number;
  total: AnalysisTotals;
  available_reports: number;
  available_total: AnalysisTotals;
  amount_missing_rows: boolean;
  quantity_missing_rows: boolean;
  report_rows: number;
  priced_rows: number;
  invalid_reports: number;
  duplicate_issues: number;
  overlap_issues: number;
  import_warning_reports: number;
}

export interface MissingPeriod {
  org: string;
  start: string;
}

export interface AnalysisTotals {
  count: number | null;
  amount: number | null;
  average: number | null;
  summary_average?: number;
  partial_average_quantity?: number;
}

export interface MetricStatus {
  count: string;
  amount: string;
  average: string;
}

export interface PartsSource {
  id: string;
  name: string;
}

export interface IncompletePreviewAmount {
  knownAmount: number | null;
}

export interface PartsDayReview {
  day: string;
  replaces: boolean;
  previousAmount: number | null;
  sourceAmount: number | null;
  combinedAmount: number | null;
  previousIncompleteAmount?: IncompletePreviewAmount;
  sourceIncompleteAmount?: IncompletePreviewAmount;
  combinedIncompleteAmount?: IncompletePreviewAmount;
}

export interface LegacyReplacementReview {
  reportId: string;
  day: string;
  previousAmount: number | null;
  activeAmount: number | null;
  missingSource: string;
}

export interface PartsJointDay {
  manualColumns: boolean;
  matchingFileOrData: boolean;
  replaces: boolean;
}

export interface PartsImportReview {
  requiresUpdatedClients: boolean;
  reviewToken: string;
  revision: number;
  source: PartsSource;
  sourceName: string;
  reportCount: number;
  changedCount: number;
  replacementCount: number;
  otherSourceCount: number;
  otherSource?: PartsSource;
  jointDays: Record<string, PartsJointDay>;
  quality: QualityCounts;
  sampleDays: Array<PartsDayReview>;
  workReductions: Record<string, Record<string, Record<string, [number, number]>>>;
  legacyReplacement?: LegacyReplacementReview;
  legacyPreviousIncompleteAmount?: IncompletePreviewAmount;
}

export interface PartsWatchRule {
  source: string;
  folder: string;
  name: string;
  signature: string;
  revision: number;
  sourceId: string;
  reviewToken: string;
  options: WideOptions;
}

export interface ImportForm {
  kind: string;
  date: string;
  organizations: Array<string>;
  layout: ImportLayout;
}

export interface LegacyForm {
  sheet: string;
  mappings?: Array<ColumnSet> | null;
  periodDates?: Array<string> | null;
}

export interface ColumnSet {
  header: string;
  work: string;
  count: string;
  amount: string;
}

export interface WideForm {
  year: string;
  sheets: Array<string>;
  selected?: Array<SheetChoice> | null;
  mapping: string;
}

export interface SheetChoice {
  name: string;
  period: string;
}

export interface PartsWatchFile {
  name: string;
  label: string;
  state: string | null;
  reason: string | null;
  action: string | null;
}

export interface PartsWatchStatus {
  folder: string | null;
  enabled: boolean;
  files: Array<PartsWatchFile>;
  imported: number;
  error: string | null;
}

export interface PartsImportConfirmation {
  replacePart: boolean;
  acceptOtherSource: boolean;
  acceptQuality: boolean;
  acceptUpdatedClients?: boolean;
}

export interface UnifiedNameOption {
  key: string;
  name: string;
  kind: string;
  ancestor_keys?: Array<string>;
  has_children?: boolean;
}

export interface UnifiedWorkCounts {
  selected: number;
  total: number;
}

export interface UnifiedNameOptions {
  has_omitted_names: boolean;
  rows: Array<UnifiedNameOption>;
  next: string | null;
  total_rows: number;
  work_counts?: UnifiedWorkCounts;
}

export interface SheetMapping {
  workCol: number;
  headerRow: number;
  firstDayCol: number;
  totalCountCol?: number | null;
  totalAmountCol?: number | null;
}

export interface Rule {
  type: string;
  start: string;
  sheet?: string;
  format?: string;
  year?: number;
  sheets?: Array<string>;
  mappings?: Record<string, SheetMapping>;
}

export interface NativeWorksheet {
  name: string;
  component: string;
  dailyWide?: boolean;
  layout: string | null;
  classicDaily: boolean;
}

export interface NativeReportCursor {
  start: string;
  id: string;
}

export interface NativeAnalysisProgress {
  processed: number;
  next: NativeReportCursor | null;
  done: boolean;
}

export interface ManagementReceipt {
  revision: number;
  deleted: number;
  cleanup_error: string | null;
}

export interface RestorePreview {
  reportCount: number;
  bytes: number;
  verification: string;
}

export interface ScheduledRestore {
  reportCount: number;
  restartRequired: boolean;
}

export interface FolderImportRequest {
  session: string;
  folder: string;
  revision: number;
  name: string;
  signature: string;
}

export interface ImportReceipt {
  operation_id: string;
  revision: number;
  reports: number;
  rows: number;
  replaced: number;
}

export interface ImportCounts {
  new_reports: number;
  replacements: number;
  cross_type_overlaps: number;
}

export interface QualityCounts {
  reports: number;
  rows: number;
  issues: number;
  invalid: number;
  skipped: number;
  omitted_rows: number;
  mismatches: number;
  other_notices: number;
  controls: number;
  mismatch_reports: number;
  source_issues: number;
  relevant_source_issues: number;
  deferred_source_issues: number;
}

export interface SourceDiagnostics {
  issues: number;
  relevant: number;
  deferred: number;
  sha256: string;
}

export interface NativePeriodRange {
  kind: string;
  from: string;
  to: string;
  mixedWeekStarts?: boolean;
}

export interface NativeReportSample {
  id: string;
  kind: string;
  start: string;
  end: string;
  rows: number;
  issues: number;
}

export interface NativeWideReview {
  requiresUpdatedClients: boolean;
  reviewToken: string;
  sourceName: string;
  sourceHash: string;
  revision: number;
  reportCount: number;
  periodRange: NativePeriodRange | null;
  rowCount: number;
  processedCellCount: number;
  catalogEntries: number;
  conflicts: ImportCounts;
  periodReplacementBlocked?: boolean;
  quality: QualityCounts;
  diagnostics: SourceDiagnostics;
  qualityPeriodMonths: Record<string, number>;
  qualityPeriodsPartial: boolean;
  sampleReports: Array<NativeReportSample>;
  sampleReportIssues: Array<unknown>;
  sampleSourceIssues: unknown;
}

export interface WideMapping {
  work_col: number;
  header_row: number;
  first_day_col: number;
  total_count_col?: number | null;
  total_amount_col?: number | null;
}

export interface WideSequentialPeriod {
  year: number;
  quarter?: number | null;
}

export interface WideOptions {
  kind?: string;
  start?: string | null;
  year?: number | null;
  sheets?: Array<string>;
  mappings?: Record<string, WideMapping>;
  sequential_periods?: Record<string, WideSequentialPeriod>;
  organizations?: [string, string, string, string];
}

export interface TripleMapping {
  header_row: number;
  work_col: number;
  count_col: number;
  amount_col: number;
}

export interface LegacyOptions {
  sheet: string;
  kind: string;
  start: string;
  organizations: [string, string, string, string];
  mappings?: Array<TripleMapping> | null;
  periodDates?: Array<string> | null;
}

export interface NativeWideConfirmation {
  acceptUpdatedClients?: boolean;
  replaceExact: boolean;
  acceptCrossType: boolean;
  acceptQuality: boolean;
  backupDestination?: string | null;
}

export interface ImportProgress {
  phase: string;
  bytes: number;
  reports: number;
  elapsed_millis: number;
}

export interface ReferenceChangesRequest {
  revision: number;
  reportType: string;
  from: string;
  to: string;
  baseFrom: string;
  baseTo: string;
  organizations: Array<string>;
  metric: string;
  percent: number;
  minCount: number;
  minAmount: number;
  kind: string;
  search: string;
  sort: string;
  page: number;
}

export interface DailyChangesRequest {
  scope: DailySummaryRequest;
  metric: string;
  percent: number;
  min_count: number;
  min_amount: number;
  kind: string;
  search: string;
  sort: string;
  page: number;
}

export interface ReferenceChangesPage {
  rows: Array<ReferenceChangeRow>;
  total: number;
  searched: number;
  significant: number;
  default_total: number;
  searched_up: number;
  searched_down: number;
  counts: ReferenceChangeCounts;
  leader: ReferenceChangeRow | null;
  comparable: Array<string>;
  partial_fallback: boolean;
}

export interface ReferenceChangeRow {
  name: string;
  org: string;
  before: number | null;
  after: number | null;
  delta: number | null;
  percent: number | null;
}

export interface ReferenceChangeCounts {
  up: number;
  down: number;
  new: number;
  gone: number;
}

export type Edit =
  | { kind: 'add_source'; name: string }
  | { kind: 'update_source'; id: string; name: string; index: number; archived: boolean }
  | { kind: 'rename_division'; id: string; name: string }
  | { kind: 'add_view'; name: string; description: string; definition: Definition }
  | { kind: 'update_view'; id: string; name: string; description: string; archived: boolean }
  | { kind: 'define'; view: string; definition: Definition }
  | { kind: 'add_profile'; view: string; name: string; mapping: Mapping }
  | { kind: 'remap'; profile: string; mapping: Mapping }
  | { kind: 'update_profile'; id: string; name: string; archived: boolean };

export type Formula =
  | { op: 'sum'; field: number }
  | { op: 'ratio'; numerator: number; denominator: number; factor: string };

export type Selection =
  | { kind: 'all' }
  | { kind: 'only'; ids: Array<string> };

export type Window =
  | { kind: 'fixed'; period: Period }
  | { kind: 'last_day' };

export type ComparisonRule =
  | { kind: 'off' }
  | { kind: 'previous' }
  | { kind: 'previous_month' }
  | { kind: 'fixed'; period: Period };

export type ManagedRequest =
  | { kind: 'catalog' }
  | { kind: 'create'; divisions: [string, string, string, string] }
  | { kind: 'edit'; stamp: Stamp; edit: Edit }
  | { kind: 'summary'; stamp: Stamp; query: Query }
  | { kind: 'analyze'; stamp: Stamp; query: Query; options: AnalysisOptions }
  | { kind: 'verify_output'; stamp: Stamp }
  | { kind: 'choose_csv'; stamp: Stamp; sheet: ReportSheet }
  | { kind: 'save_csv'; stamp: Stamp; ticket: string }
  | { kind: 'choose'; stamp: Stamp; folder: boolean }
  | { kind: 'inspect'; stamp: Stamp; selection: string; index: number; sheet?: string | null; header: number }
  | { kind: 'preview'; stamp: Stamp; selection: string; index: number; binding: Binding }
  | { kind: 'apply'; stamp: Stamp; review: string; approvals: Approvals }
  | { kind: 'dismiss'; selection: string };

export type ManagedReply =
  | { kind: 'catalog'; state?: Snapshot | null; scope?: string | null; notice?: string | null }
  | { kind: 'summary'; summary: Summary }
  | { kind: 'analysis'; data: ReportAnalysis }
  | { kind: 'current'; stamp: Stamp }
  | { kind: 'destination'; ticket: string }
  | { kind: 'saved' }
  | { kind: 'files'; selection: string; files: Array<string> }
  | { kind: 'sample'; sample: HeaderSample }
  | { kind: 'review'; review: string; preview: Preview }
  | { kind: 'cancelled' };

export type PrintEvent =
  | { kind: 'ready'; control: string }
  | { kind: 'rows'; offset: number; rows: Array<ReferenceChangeRow> }
  | { kind: 'done' };

export type DailyTrendTarget =
  | { kind: 'total' }
  | { kind: 'organizations' }
  | { kind: 'works'; keys: Array<string>; organization?: string | null };

export type DailyTrendResult =
  | { kind: 'total'; timeline: TimelineSummary }
  | { kind: 'organizations'; timelines: OrganizationTrends }
  | { kind: 'works'; timelines: Array<WorkTrendSummary> };

export type PartsWatchAction =
  | { kind: 'register'; rule: PartsWatchRule }
  | { kind: 'enable'; folder: string }
  | { kind: 'scan' }
  | { kind: 'pause' }
  | { kind: 'reset' };

export type ImportLayout =
  | { kind: 'legacy'; form: LegacyForm }
  | { kind: 'wide'; form: WideForm };

export type PartsWorkbook =
  | { kind: 'legacy'; options: LegacyOptions }
  | { kind: 'wide'; options: WideOptions };

export type LegacyReplacementChoice =
  | { kind: 'without_backup' }
  | { kind: 'with_backup'; destination: string };

export type UnifiedReportDeletion =
  | { kind: 'selected'; ids: Array<string> }
  | { kind: 'period'; from: string; to: string };

export type GroupTreeAction =
  | { kind: 'create'; id: string; name: string; parent?: string | null }
  | { kind: 'move'; group: string; parent?: string | null }
  | { kind: 'delete'; group: string; delete_descendants: boolean; confirmed: boolean; backup?: string | null };

export interface IpcCommands {
  native_managed_report: { args: NativeManagedReportArgs; result: ManagedReply };
  shared_workspace_status: { args: SharedWorkspaceStatusArgs; result: WorkspaceStatus };
  native_personal_switch_settings: { args: NativePersonalSwitchSettingsArgs; result: PersonalSwitchStatus };
  smoke_generation: { args: SmokeGenerationArgs; result: unknown };
  smoke_personal_switch_settings: { args: SmokePersonalSwitchSettingsArgs; result: PersonalSwitchStatus };
  smoke_personal_rename_source: { args: SmokePersonalRenameSourceArgs; result: PersonalSourceRenameReceipt };
  native_personal_rename_parts_source: { args: NativePersonalRenameSourceArgs; result: PersonalSourceRenameReceipt };
  shared_workspace_rename_parts_source: { args: SharedWorkspaceRenamePartsSourceArgs; result: WorkspaceStatus };
  shared_workspace_parts_activation_preview: { args: PartsActivationPreviewArgs; result: PartsActivationPreview };
  shared_workspace_parts_activation_apply: { args: PartsActivationApplyArgs; result: PartsActivationReceipt };
  shared_workspace_return_to_v4: { args: SharedWorkspaceReturnArgs; result: SharedWorkspaceReturnReceipt | null };
  native_period_span: { args: NativePeriodSpanArgs; result: PeriodSpan };
  native_filter_periods: { args: NativeFilterPeriodsArgs; result: FilterPeriods };
  native_dynamics_grid: { args: NativeDynamicsGridArgs; result: DynamicsGrid };
  native_daily_bounds: { args: NativeDailyBoundsArgs; result: DailyBounds };
  native_daily_filter_context: { args: NativeDailyFilterContextArgs; result: DailyFilterContext };
  native_quality_matrix_page: { args: QualityMatrixPageArgs; result: QualityMatrixPage };
  native_quality_matrix_reports: { args: QualityMatrixReportsArgs; result: QualityMatrixReportsPage };
  native_quality_matrix_reports_at_page: { args: QualityMatrixReportsAtPageArgs; result: QualityMatrixReportsPage };
  native_report_year: { args: NativeReportYearArgs; result: ReportYear };
  native_daily_source_rollup: { args: NativeDailySourceRollupArgs; result: DailyRollupPage };
  native_daily_analysis_compare: { args: NativeDailyAnalysisCompareArgs; result: ComparisonDashboard };
  native_daily_analysis_compare_window: { args: NativeDailyAnalysisCompareWindowArgs; result: { rows: ComparisonValue[]; total_rows: number } };
  native_daily_analysis_trends: { args: NativeDailyAnalysisTrendsArgs; result: DailyTrendResult };
  native_daily_analysis_summary: { args: NativeDailyAnalysisSummaryArgs; result: DailySummary };
  native_daily_structure: { args: NativeDailyStructureArgs; result: unknown };
  unified_pattern_page: { args: UnifiedPatternPageArgs; result: PatternPage };
  native_import_form: { args: NativeImportFormArgs; result: PartsWorkbook };
  native_import_periods: { args: NativeImportPeriodsArgs; result: Array<string> };
  native_parts_watch: { args: NativePartsWatchArgs; result: PartsWatchStatus };
  native_parts_import_sources: { args: NativePartsImportSourcesArgs; result: Array<PartsSource> };
  native_parts_import_preview: { args: NativePartsImportPreviewArgs; result: PartsImportReview };
  native_parts_import_outcome: { args: NativePartsImportOutcomeArgs; result: unknown };
  native_parts_import_apply: { args: NativePartsImportApplyArgs; result: PartsImportReview };
  unified_name_options: { args: UnifiedNameOptionsArgs; result: UnifiedNameOptions };
  native_import_sheets: { args: NativeImportSheetsArgs; result: Array<NativeWorksheet> };
  native_analysis_index_page: { args: NativeAnalysisIndexPageArgs; result: NativeAnalysisProgress };
  native_analysis_index_type: { args: NativeAnalysisIndexTypeArgs; result: number };
  native_delete_report: { args: NativeDeleteReportArgs; result: ManagementReceipt };
  unified_clear_reports: { args: UnifiedClearReportsArgs; result: ManagementReceipt };
  unified_report_deletion_count: { args: UnifiedReportDeletionCountArgs; result: number };
  unified_delete_reports: { args: UnifiedDeleteReportsArgs; result: ManagementReceipt };
  unified_group_save: { args: UnifiedGroupSaveArgs; result: ManagementReceipt };
  unified_group_tree_edit: { args: UnifiedGroupTreeEditArgs; result: ManagementReceipt };
  unified_groups_delete: { args: UnifiedGroupsDeleteArgs; result: ManagementReceipt };
  unified_work_assign: { args: UnifiedWorkAssignArgs; result: ManagementReceipt };
  unified_works_assign: { args: UnifiedWorksAssignArgs; result: ManagementReceipt };
  unified_groups_export: { args: UnifiedGroupsExportArgs; result: null };
  native_folder_import_session: { args: NativeFolderImportSessionArgs; result: string | null };
  native_folder_import_preview: { args: NativeFolderImportPreviewArgs; result: NativeWideReview };
  native_folder_import_apply: { args: NativeFolderImportApplyArgs; result: ImportReceipt };
  native_backup_sqlite: { args: NativeBackupSqliteArgs; result: number };
  native_restore_pending: { args: NativeRestorePendingArgs; result: boolean };
  native_restore_preview: { args: NativeRestorePreviewArgs; result: RestorePreview };
  native_restore_copy: { args: NativeRestoreCopyArgs; result: RestorePreview };
  native_restore_schedule: { args: NativeRestoreScheduleArgs; result: ScheduledRestore };
  native_restore_cancel: { args: NativeRestoreCancelArgs; result: boolean };
  native_wide_import_preview: { args: NativeWideImportPreviewArgs; result: NativeWideReview };
  native_wide_import_apply: { args: NativeWideImportApplyArgs; result: ImportReceipt };
  native_legacy_import_preview: { args: NativeLegacyImportPreviewArgs; result: NativeWideReview };
  native_legacy_import_apply: { args: NativeLegacyImportApplyArgs; result: ImportReceipt };
  unified_changes_page: { args: UnifiedChangesPageArgs; result: UnifiedChangesPage };
  unified_changes_csv: { args: UnifiedChangesCsvArgs; result: null };
  reference_changes_print: { args: ReferenceChangesPrintArgs; result: Array<string> };
  native_daily_changes: { args: NativeDailyChangesArgs; result: ReferenceChangesPage };
  native_daily_changes_csv: { args: NativeDailyChangesCsvArgs; result: null };
  native_daily_summary_csv: { args: NativeDailySummaryCsvArgs; result: null };
  reference_changes_csv: { args: ReferenceChangesCsvArgs; result: null };
  reference_summary_csv: { args: ReferenceSummaryCsvArgs; result: null };
}
