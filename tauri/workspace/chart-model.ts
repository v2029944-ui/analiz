import type {AnalysisTotals, ComparisonDashboard, OrganizationSummary} from '../ipc-contract';

type Metric = 'amount' | 'count';
export interface ChartData {
  result: ComparisonDashboard;
  organizations: (OrganizationSummary & {observed: AnalysisTotals | null})[];
  metric: Metric;
  showNumbers?: boolean;
  period: string;
  baseline: string;
  format: (value: number | null, metric: Metric) => string;
}

export function series({result, organizations}: ChartData, metric: Metric) {
  const previous = new Map(result.organization_ranges.before.map(row => [row.org, row]));
  const partial = (row: OrganizationSummary) => !row.complete ||
    (metric === 'count' ? row.quantity_missing_rows : row.amount_missing_rows);
  return organizations.map(row => {
    const base = previous.get(row.org);
    return {
      name: row.org,
      values: [
        {value: (base?.available_total ?? base?.total)?.[metric] ?? null, partial: base ? partial(base) : true},
        {value: row.observed?.[metric] ?? null, partial: partial(row)}
      ]
    };
  });
}

export function axis(values: number[]) {
  const lo = Math.min(0, ...values), hi = Math.max(0, ...values);
  const step = (hi - lo || 1) / 4;
  const unit = 10 ** Math.floor(Math.log10(step));
  const interval = ([1, 2, 2.5, 5].find(n => n * unit >= step) ?? 10) * unit;
  const start = Math.floor(lo / interval);
  const end = Math.ceil(hi / interval) || (lo === 0 ? 4 : 0);
  const ticks = Array.from({length: end - start + 1}, (_, i) => (start + i) * interval);
  const position = (n: number) => (n / interval - start) / (end - start) * 100;
  return {ticks, position};
}
