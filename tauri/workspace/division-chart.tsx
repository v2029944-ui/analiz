import {useState} from 'react';
import {axis, series, type ChartData} from './chart-model';

const tickFormat = new Intl.NumberFormat('ru-RU', {notation: 'compact', maximumSignificantDigits: 3});

export function DivisionChart(data: ChartData) {
  // The plot is an independent view. Its key resets this choice when the table metric changes.
  const [metric, setMetric] = useState(data.metric);
  const [highlight, setHighlight] = useState<string | null>(null);
  const rows = series(data, metric);
  const numbers = rows.flatMap(row => row.values.flatMap(d => d.value != null && Number.isFinite(d.value) ? [d.value] : []));
  const dates = [data.baseline, data.period];
  const {ticks, position} = axis(numbers);
  const zero = position(0);
  const partial = rows.some(row => row.values.some(d => d.partial && d.value !== null));
  const missing = rows.some(row => row.values.some(d => d.value === null));
  if (!rows.length) return null;
  return <section className="card division-plot" data-chart-metric={metric} aria-labelledby="divisionChartTitle">
    <div className="plot-heading">
      <h2 id="divisionChartTitle">Сравнение подразделений</h2>
      <div className="plot-switch" role="group" aria-label="Показатель диаграммы">
        {(['amount', 'count'] as const).map(key =>
          <button key={key} type="button" aria-pressed={metric === key}
            onClick={() => {setHighlight(null); setMetric(key);}}>
            {key === 'amount' ? 'Сумма' : 'Количество'}
          </button>)}
      </div>
    </div>
    <div className="plot-legend">{dates.map((date, index) =>
      <span key={index}><i aria-hidden="true"/>{date}</span>)}</div>
    {numbers.length ? <div className="plot-area">
      <div className="plot-scale" aria-hidden="true">
        {ticks.map(tick => <div key={tick} style={{bottom: position(tick)+'%'}} data-zero={tick === 0}>
          <span>{tickFormat.format(tick)}</span>
        </div>)}
      </div>
      <div className="plot-columns">
        {rows.map(({name, values}, index) => {
          const labels = values.map(({value, partial}) => value === null ? 'Нет данных'
            : data.format(value, metric) + (partial ? ' · частично' : ''));
          return <div key={name} className="plot-pair" tabIndex={0} role="img"
            aria-label={name + '. ' + labels.map((label, i) => dates[i] + ' — ' + label).join('. ')}
            onPointerEnter={() => setHighlight(name)} onPointerLeave={() => setHighlight(null)}
            onFocus={() => setHighlight(name)} onBlur={() => setHighlight(null)}
            onKeyDown={event => {if (event.key === 'Escape') setHighlight(null);}}>
            {values.map(({value, partial}, i) => {
              const y = value == null ? zero : position(value);
              return <div key={i} className="plot-bar" aria-hidden="true"
                data-partial={partial} data-down={value != null && value < 0}
                style={{bottom: Math.min(y, zero)+'%', height: Math.abs(y - zero)+'%'}}>
                {(value == null || value === 0) && <span>{value == null ? '—' : '0'}</span>}
              </div>;
            })}
            <span className="plot-name" aria-hidden="true">{name}</span>
            {highlight === name && <div className="plot-tip" aria-hidden="true"
              data-align={index < rows.length / 2 ? 'start' : 'end'}>
              <strong>{name}</strong>
              {labels.map((label, i) => <div key={i}><i/>{dates[i]}<b>{label}</b></div>)}
            </div>}
          </div>;
        })}
      </div>
    </div> : <p className="plot-empty">В этих периодах нет данных по выбранному показателю.</p>}
    {data.showNumbers && <details className="plot-numbers">
      <summary>Значения по подразделениям</summary>
      <dl>{rows.map(({name, values}) => <div key={name}>
        <dt>{name}</dt>
        <dd>{values.map(({value, partial}, i) =>
          dates[i] + ' — ' + (value === null ? 'Нет данных' :
            data.format(value, metric) + (partial ? ' · частично' : ''))).join(' · ')}</dd>
      </div>)}</dl>
    </details>}
    {numbers.length > 0 && (partial || missing) &&
      <p className="plot-note">{partial && 'Штриховка — частичные данные. '}{missing && 'Прочерк — нет данных.'}</p>}
  </section>;
}
