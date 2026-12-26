/* Data for the screen, CSV and print document. All display rounding happens
   here, after native aggregation, never on intermediate per-source ratios. */
(function () {
  'use strict';
  const {number,period,title,explain,withUnit} = window.managedElements;
  const missing = '—';
  const indices = (headers, start = 1) => headers.map((_,i)=>i).slice(start);

  // Use the decimal operands from the same IPC snapshot. A binary64 subtraction
  // can lose an exact half at the requested precision (201/200 - 1).
  function fraction(value) {
    const [mantissa,exponent='0'] = String(value).split('e');
    const [whole,tail=''] = mantissa.split('.');
    const units = BigInt(whole+tail);
    const scale = tail.length - Number(exponent);
    return scale < 0 ? [units * 10n ** BigInt(-scale),1n] : [units,10n ** BigInt(scale)];
  }

  function operand(value, ratio) {
    if (!ratio) return fraction(value);
    // Preserve the ratio of the native sums even for repeating decimals.
    const [[n,p],[d,q],[factor,r]] = ratio.map(fraction);
    if (d <= 0n || factor <= 0n) throw Error('Недопустимые значения для сравнения.');
    return [n*q*factor,p*d*r];
  }

  function rounded(n,d,digits) {
    const scale = 10n ** BigInt(digits);
    // Round the magnitude once, with ties away from zero.
    const magnitude = ((n < 0n ? -n : n)*scale + d/2n)/d;
    const suffix = digits ? ','+String(magnitude%scale).padStart(digits,'0') : '';
    return (n < 0n ? '-' : '')+number(magnitude/scale,0)+suffix;
  }

  function resultRatio(spec,metrics,classic) {
    // Native nulls include incomplete pairs and excluded rows. Never infer a
    // result from sums when the calculation did not produce one.
    if (metrics?.result == null) return null;
    if (classic) return [metrics.paired_sum,metrics.paired_quantity,1];
    const f = spec.formula;
    return f.op === 'ratio' ? [metrics.sums[f.numerator],metrics.sums[f.denominator],Number(f.factor)] : null;
  }

  function display(value,digits,ratio) {
    if (value == null || !ratio) return number(value,digits);
    return rounded(...operand(value,ratio),digits);
  }

  function result(spec,metrics,classic) {
    const value = metrics.result;
    const unit = value == null || !spec.unit ? '' : ' '+spec.unit;
    return display(value,spec.digits,resultRatio(spec,metrics,classic))+unit;
  }

  function difference(current, base, digits, currentRatio, baseRatio) {
    if (current == null || base == null) return [missing,missing];
    const change = current - base;
    const relative = base > 0 ? change / base * 100 : null;
    if (!Number.isFinite(change) || relative != null && !Number.isFinite(relative)) {
      throw Error('Изменение показателя вне допустимого диапазона.');
    }
    const [a,p] = operand(current,currentRatio), [b,q] = operand(base,baseRatio);
    const delta = a*q-b*p;
    return [rounded(delta,p*q,digits),b > 0n ? rounded(100n*delta,p*b,2) : missing];
  }

  function notices(data, spec, classic) {
    const warnings = [];
    if (!data.documents) warnings.push('Нет целых документов за этот период. Измените отбор или загрузите книгу.');
    if (data.partial.length) warnings.push('За пределы периода выходят и исключены '+data.partial.map(period).join(', ')+'.');
    if (data.excluded_versions.length) warnings.push('Отдельно хранятся данные других версий ('+
      data.excluded_versions.join(', ')+'). Для них настройте отдельный вариант.');
    if (data.total.known.some(n=>n<data.total.rows)) {
      warnings.push('Есть пропуски. В суммах учтены известные значения. Прочерк означает отсутствие результата.');
    }
    if (spec.formula.op === 'ratio' && data.documents && data.total.result == null) {
      warnings.push(classic ? 'Нет полных пар с положительным общим количеством.' :
        'Для отношения нужны заполненные поля и положительный общий знаменатель.');
    }
    return warnings;
  }

  function ordered(data, names, sort) {
    const rows = data.divisions.map(row => ({...row,name:names.get(row.id)}));
    if (rows.length !== 4 || rows.some(r=>!r.name) || new Set(rows.map(r=>r.id)).size !== 4) {
      throw Error('Изменились подразделения. Обновите данные.');
    }
    if (sort !== 'default') rows.sort((a,b)=>{
      const x=a.metrics.result, y=b.metrics.result;
      if (x == null || y == null) return Number(x == null)-Number(y == null);
      return sort === 'up' ? x-y : y-x;
    });
    return rows;
  }

  function build(registry, view, item, analysis, page) {
    const {summary:data,baseline,trend,detail} = analysis;
    const spec = view.versions[item.definition-1];
    const names = new Map(registry.divisions.map(d=>[d.id,d.name]));
    const sources = new Map(registry.sources.map(s=>[s.id,s.name+(s.archived?' (архив)':'')]));
    const label = (map,id) => {
      if (!map.has(id)) throw Error('Изменились подписи отчёта. Обновите данные.');
      return map.get(id);
    };
    const selection = item.sources.kind === 'all' ? 'Все источники' :
      item.sources.ids.map(id=>label(sources,id)).join(', ');
    const scope = period(data.period)+' · '+selection+' · Документов '+data.documents+
      ' · Дней '+data.days+' · Ревизия '+data.stamp.revision;
    const warnings = notices(data,spec,view.classic);
    const rows = ordered(data,names,item.sort);
    const field = item.metric === 'result' ? spec : spec.fields[item.metric];
    const metricName = withUnit(item.metric === 'result' ? spec.result : field.name,field.unit);
    const metric = m => item.metric === 'result' ? m.result : m.sums[item.metric];
    const ratio = m => item.metric === 'result' ? resultRatio(spec,m,view.classic) : null;
    const format = m => m ? display(metric(m),field.digits,ratio(m)) : missing;
    const columns = [...spec.fields.map(f=>withUnit(f.name,f.unit)),withUnit(spec.result,spec.unit)];
    if (view.classic) columns.push('Известная сумма / всё количество');
    const values = (m,outOfRange=false) => [
      ...m.sums.map((v,i)=>number(v,spec.fields[i].digits)),
      outOfRange?'Вне диапазона':display(m.result,spec.digits,resultRatio(spec,m,view.classic)),
      ...(view.classic?[outOfRange?'Вне диапазона':display(m.known_per_quantity,2,[m.sums[0],m.sums[1],1])]:[])
    ];
    const blocks = item.blocks.map(kind=>{
      if (kind === 'table') {
        const headers = ['Подразделение',...columns];
        return {kind,title:'Показатели по подразделениям',caption:'',headers,
          rows:rows.map(r=>[r.name,...values(r.metrics)]),footer:['Итого',...values(data.total)],
          resultIndex:spec.fields.length+1,numbers:indices(headers)};
      }
      if (kind === 'chart') {
        return {kind,title:metricName,caption:'',headers:['Подразделение',metricName],
          rows:rows.map(r=>[r.name,format(r.metrics)]),footer:['Итого',format(data.total)],
          bars:rows.map(r=>metric(r.metrics)),style:window.managedPresets.layout(item).chart,numbers:[1]};
      }
      if (kind === 'trend') {
        return {kind,title:'Динамика',caption:'По полным периодам документов. Даты без данных пропущены.',
          headers:['Период',metricName,'Документов'],numbers:[1,2],
          rows:trend.map(t=>[period(t.period),format(t.metrics),String(t.documents)]),
          footer:['Итого',format(data.total),String(data.documents)],bars:trend.map(t=>metric(t.metrics))};
      }
      if (kind === 'comparison') {
        const previous = new Map(baseline?.divisions.map(r=>[r.id,r.metrics])||[]);
        const baseLabel = baseline ? period(baseline.period) : 'период не определён';
        const pair = (name,m,prior)=>{
          const value = metric(m), old = prior ? metric(prior) : null;
          return [name,format(m),format(prior),
            ...difference(value,old,field.digits,ratio(m),ratio(prior))];
        };
        const note = baseline ? notices(baseline,spec,view.classic)
          .map(text=>text.startsWith('Нет целых документов')?'За базовый период нет полных документов.':'За базовый период — '+text)
          .join(' ') : '';
        const caption = [metricName+'. Сейчас — '+period(data.period)+'. База — '+baseLabel+'.',
          'Изменение в процентах доступно при положительной базе.',note].filter(Boolean).join(' ');
        return {kind,title:'Сравнение',caption,numbers:[1,2,3,4],
          headers:['Подразделение','Сейчас','База',field.unit==='%'?'Разница, п. п.':withUnit('Разница',field.unit),'Изменение, %'],
          rows:rows.map(r=>pair(r.name,r.metrics,previous.get(r.id))),
          footer:pair('Итого',data.total,baseline?.total)};
      }
      if (kind !== 'detail') throw Error('Неизвестный блок сводки.');
      const headers = ['Период','Источник','Подразделение','Работа',...columns];
      const lines = items=>items.map(line=>[period(line.period),label(sources,line.source),
        label(names,line.division),line.work,...values(line.metrics,line.out_of_range)]);
      const count = data.total.rows;
      if (!page || detail.length !== Math.min(page.limit, Math.max(0,count-page.offset))) {
        throw Error('Детализация неполна. Обновите сводку.');
      }
      return {kind,title:'Детализация',caption:'Всего строк '+count+'. Итог по всему отбору.',
        headers,rows:lines(detail),footer:['Итого','','','',...values(data.total)],
        numbers:indices(headers,4),page:{...page,count},lines};
    });
    const meta = [
      ['Вид',title(view)+' · версия '+item.definition],['Вариант',item.name],['Отбор',scope],
      ...(item.description?[['Описание',item.description]]:[]),
      ['Показатель',spec.result],['Формула',explain(spec,view.classic)],['Результат',result(spec,data.total,view.classic)],
      ...warnings.map(text=>['Внимание',text])
    ];
    return {meta,blocks};
  }

  window.managedProjection=Object.freeze({build,difference,result});
})();
