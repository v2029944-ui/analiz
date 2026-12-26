/* Personal UI preferences only. No database path, permissions, import
   confirmations, facts or calculated results belong in this record. */
(function () {
  'use strict';
  const calendar = window.referenceCalendar;
  const prefix = 'analiz.report.presets.v1.';
  const scopePattern = /^[a-f0-9]{64}$/;
  const idPattern = /^(standard|chart|[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12})$/;
  const titles = Object.freeze({table:'Подразделения',chart:'График',changes:'Изменения по работам'});
  const columns = Object.freeze(['org','amount','count','share','average','delta']);
  const defaultFilters = () => ({
    period:'latest', kind:'week', mode:'range', from:null, to:null,
    rule:'prev', custom:null, customEnd:null, metric:'amount',
    sourceId:null, organizations:null, works:'all', keys:[], chartGroupDetails:false
  });
  const layout = (first = 'table') => (first === 'chart' ? ['chart','changes','table'] : ['table','chart','changes'])
    .map(id => ({id, visible:true, print:id === 'table', width:id === 'table' ? 'full' : 'half'}));

  // Keep a leading changes block in place. Otherwise switch the leading
  // table or chart with its counterpart, keeping the default pair together.
  function switchOrder([a,b,c]) {
    if (a === 'changes') return [a,c,b];
    return b === 'changes' ? [c,a,b] : [b,c,a];
  }

  function standard(first) {
    return {id:'standard', name:'Стандартная', description:'', rev:1, archived:false,
      type:'performed', definition:1, filters:defaultFilters(), metrics:true, printMetrics:true,
      blocks:layout(first), chartMetric:'auto', sort:'amount', ascending:false};
  }

  function dates(filters, today, latest) {
    switch (filters.period) {
      case 'latest': return calendar.period(latest || today, filters.kind);
      case 'lastDay':
        if (!calendar.valid(latest)) throw Error('В выбранной области нет данных о последнем дне.');
        return [latest,latest];
      case 'month': return calendar.period(today,'month');
      case 'previousWeek': return calendar.period(calendar.day(today,-7),'week');
      case 'fixed': return [filters.from,filters.to];
      default: throw Error('Неизвестное правило периода.');
    }
  }

  const shape = (value, keys) => value && typeof value === 'object' && !Array.isArray(value) &&
    Object.keys(value).length === keys.length && keys.every(key => Object.hasOwn(value,key));
  const string = (value, max) => typeof value === 'string' && value.length <= max && !value.includes('\0');
  const positive = n => Number.isSafeInteger(n) && n > 0;
  const set = (values, max) => Array.isArray(values) && values.length <= max &&
    values.every(v => string(v,2048) && v.trim()) && new Set(values).size === values.length;
  function checkFilters(f) {
    if (!shape(f,Object.keys(defaultFilters())) ||
        !['day','week','month','year'].includes(f.kind) || !['range','single'].includes(f.mode) ||
        !['latest','lastDay','month','previousWeek','fixed'].includes(f.period) ||
        !['prev','prevWeek','prevMonth','year','custom'].includes(f.rule) ||
        !['amount','count'].includes(f.metric) || typeof f.chartGroupDetails !== 'boolean' ||
        !(f.sourceId === null || string(f.sourceId,128) && f.sourceId.trim()) ||
        !(f.organizations === null || set(f.organizations,100) && f.organizations.length) ||
        !set(f.keys,50) || !['all','selected','exclude'].includes(f.works) ||
        (f.works === 'all') !== !f.keys.length ||
        f.works === 'exclude' && f.keys.some(key => !key.startsWith('group:'))) {
      throw Error('Проверьте отборы. Нельзя сохранить пустой или неполный выбор.');
    }
    if (f.period === 'fixed' ? !calendar.valid(f.from) || !calendar.valid(f.to) || f.from > f.to :
        f.from !== null || f.to !== null) throw Error('Проверьте границы периода.');
    if (f.rule === 'custom' ? !calendar.valid(f.custom) ||
        f.customEnd !== null && (!calendar.valid(f.customEnd) || f.customEnd < f.custom) :
        f.custom !== null || f.customEnd !== null) throw Error('Проверьте период сравнения.');
    if (f.period === 'lastDay' && f.works !== 'all') {
      throw Error('Последний день доступен для всех работ. Для отбора работ закрепите даты.');
    }
  }

  function check(items) {
    if (!Array.isArray(items) || !items.length || items.length > 250 ||
        !items.some(p => p?.id === 'standard' && !p.archived)) throw Error('Проверьте список предустановок.');
    const ids = new Set(), names = new Set();
    for (const p of items) {
      if (!shape(p,Object.keys(standard())) || p.type !== 'performed' || p.definition !== 1 ||
          !positive(p.rev) || !string(p.id,36) || !idPattern.test(p.id) || ids.has(p.id) ||
          typeof p.archived !== 'boolean' || !string(p.description,300) ||
          !columns.includes(p.sort) || !['auto','amount','count'].includes(p.chartMetric) ||
          typeof p.ascending !== 'boolean' ||
          typeof p.metrics !== 'boolean' || typeof p.printMetrics !== 'boolean') {
        throw Error('Проверьте версию и настройки предустановки.');
      }
      if (!string(p.name,80) || !p.name.trim() || p.name !== p.name.trim() || /[\r\n]/.test(p.name)) {
        throw Error('Задайте название от 1 до 80 знаков.');
      }
      const name = p.name.normalize().toLocaleLowerCase('ru');
      if (names.has(name)) throw Error('Такое название уже есть. Укажите другое.');
      ids.add(p.id);
      names.add(name);
      checkFilters(p.filters);
      if (!Array.isArray(p.blocks) || p.blocks.length !== 3 ||
          p.blocks.some(b => !shape(b,['id','visible','print','width']) || !Object.hasOwn(titles,b.id) ||
            typeof b.id !== 'string' || typeof b.visible !== 'boolean' || typeof b.print !== 'boolean' ||
            !['full','half'].includes(b.width)) || new Set(p.blocks.map(b => b.id)).size !== 3) {
        throw Error('Проверьте состав блоков.');
      }
      if (!p.metrics && !p.blocks.some(b => b.visible)) throw Error('Добавьте хотя бы один блок.');
    }
  }

  function initial(order) {
    return [standard(order), {...standard('chart'), id:'chart', name:'Сначала график'}];
  }

  // Claim the old global preference and its initial value in ONE atomic item.
  // A later save supersedes the initial layout only in that verified scope.
  function claim(store, scope) {
    const key = prefix + 'first';
    const previous = store.getItem(key);
    if (previous !== null) {
      const record = JSON.parse(previous);
      if (!shape(record,['scope','order']) || !scopePattern.test(record.scope) ||
          !['chart','table'].includes(record.order)) throw Error('Неизвестный порядок.');
      return record.scope === scope ? record.order : 'table';
    }
    const order = store.getItem('analiz.summary.order') === 'chart' ? 'chart' : 'table';
    const text = JSON.stringify({scope,order});
    store.setItem(key,text);
    if (store.getItem(key) !== text) throw Error('Не удалось перенести порядок.');
    return order;
  }

  function catalog(scope, store, original, items, warning, valid) {
    const key = prefix + scope;
    let saved = structuredClone(items);
    async function save(next) {
      check(next);
      const candidate = structuredClone(next);
      if (!valid()) throw Error('База изменилась. Откройте варианты заново.');
      if (store) await window.navigator.locks.request(prefix, () => {
        if (!valid()) throw Error('База изменилась. Откройте варианты заново.');
        const text = JSON.stringify({version:1,scope,items:candidate});
        if (text.length > 1500000) throw Error('Список слишком велик для локального сохранения.');
        let actual;
        try { actual = store.getItem(key); } catch { throw Error('Не удалось проверить предыдущую запись.'); }
        if (actual !== original) throw Error('Варианты изменены в другом окне. Перечитайте их или сохраните копию.');
        try {
          store.setItem(key,text);
          if (store.getItem(key) !== text) throw Error();
        } catch { throw Error('Не удалось сохранить настройки. Проверьте доступ и место на диске.'); }
        original = text;
      });
      saved = candidate;
    }
    return Object.freeze({durable:Boolean(store), warning, save, get items() {return structuredClone(saved);}});
  }

  async function open(scope, valid = () => true) {
    if (typeof scope !== 'string' || !scopePattern.test(scope) || !window.navigator?.locks?.request) {
      return catalog(null,null,null,initial(),'Привязка не подтверждена. Варианты доступны только в этом сеансе.',valid);
    }
    try {
      return await window.navigator.locks.request(prefix, () => {
        if (!valid()) throw Error();
        const store = window.localStorage;
        const original = store.getItem(prefix + scope);
        if (original === null) return catalog(scope,store,null,initial(claim(store,scope)),'',valid);
        if (original.length > 1500000) throw Error();
        const value = JSON.parse(original);
        if (!shape(value,['version','scope','items']) || value.version !== 1 || value.scope !== scope) throw Error();
        check(value.items);
        return catalog(scope,store,original,value.items,'',valid);
      });
    } catch {
      return catalog(null,null,null,initial(),'Не удалось проверить локальные настройки. Исходная запись сохранена. Изменения действуют только в этом сеансе.',valid);
    }
  }

  window.reportPresets = Object.freeze({open, check, standard, dates, layout, switchOrder, titles, columns});
})();
