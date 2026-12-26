/* Local preferences for the separate report database. Only stable IDs,
   display settings and explicit selection rules can be serialized here. */
(function () {
  'use strict';
  const prefix = 'analiz.managed.presets.v1.';
  const id = value => typeof value === 'string' && /^[0-9a-f]{32}$/.test(value);
  const key = value => typeof value === 'string' && /^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/.test(value);
  const shape = (obj, keys) => Boolean(obj && typeof obj === 'object' && !Array.isArray(obj) &&
    Object.keys(obj).length === keys.length && keys.every(field => Object.hasOwn(obj,field)));
  const unique = items => Array.isArray(items) && new Set(items).size === items.length;
  const column = value => Number.isInteger(value) && value >= 0 && value < 32;
  const calendar = window.referenceCalendar;
  const nameKey = value => value.toLowerCase().trim().replace(/[.,;:]+$/, '').replace(/\s+/g,' ');

  function blank(view) {
    return {
      id: crypto.randomUUID(), name:'Новый вариант', description:'', view:view.id,
      definition:view.versions.length, period:{kind:'month'}, sources:{kind:'all'},
      blocks:['table','chart'], metric:'result', sort:'default', archived:false,
      presentation:{layout:'stacked',chart:'bar',comparison:{kind:'off'}}
    };
  }

  function duplicate(item) {
    return {...structuredClone(item), id:crypto.randomUUID(), name:(item.name.slice(0,67)+' · копия'), archived:false};
  }

  function ordered(items, item, index) {
    const old=items.find(p=>p.id===item.id);
    if (old && old.view!==item.view) throw Error('Вариант относится к другому виду.');
    const siblings=items.filter(p=>p.view===item.view && p.id!==item.id);
    if (!Number.isInteger(index) || index<0 || index>siblings.length) {
      throw Error('Уточните порядок вариантов этого вида.');
    }
    siblings.splice(index,0,item);
    const slots = old ? items : [...items,item];
    let next=0;
    return slots.map(p=>p.view===item.view?siblings[next++]:p);
  }

  const layout = item => Object.hasOwn(item,'presentation') ? item.presentation : {layout:'auto',chart:'bar',comparison:{kind:'off'}};

  function checkLayout(item) {
    const settings = layout(item);
    if (!shape(settings,['layout','chart','comparison']) || !['auto','stacked'].includes(settings.layout) ||
        !['bar','dot'].includes(settings.chart)) {
      throw Error('Проверьте расположение блоков и вид графика.');
    }
    const rule = settings.comparison;
    const valid = shape(rule,['kind']) && ['off','previous','previousMonth'].includes(rule.kind) ||
      shape(rule,['kind','first','last']) && rule.kind === 'fixed' &&
      calendar.valid(rule.first) && calendar.valid(rule.last) && rule.first <= rule.last;
    if (!valid || item.blocks.includes('comparison') !== (rule.kind !== 'off')) {
      throw Error('Проверьте правило и обе даты сравнения.');
    }
  }

  function options(item, offset = 0) {
    checkLayout(item);
    const trend = item.blocks.includes('trend');
    const detail = item.blocks.includes('detail') ? {offset,limit:50} : null;
    const rule = layout(item).comparison;
    if (!trend && !detail && rule.kind === 'off') return null;
    const comparison = rule.kind === 'fixed' ? {kind:'fixed',period:{first:rule.first,last:rule.last}} :
      {kind:rule.kind === 'previousMonth' ? 'previous_month' : rule.kind};
    return {trend,comparison,detail};
  }

  function validate(items) {
    if (!Array.isArray(items)) throw Error('Неизвестный список вариантов.');
    const ids = new Set(), names = new Set();
    for (const item of items) {
      const keys = ['id','name','description','view','definition','period','sources','blocks','metric','sort','archived'];
      if (item && Object.hasOwn(item,'presentation')) keys.push('presentation');
      if (!shape(item,keys) ||
          !key(item.id) || ids.has(item.id) || !id(item.view) ||
          !Number.isSafeInteger(item.definition) || item.definition < 1 || typeof item.archived !== 'boolean') {
        throw Error('Нарушена привязка личного варианта.');
      }
      ids.add(item.id);
      if (typeof item.name !== 'string' || !nameKey(item.name) || item.name !== item.name.trim() ||
          item.name.length > 80 || /[\0\r\n]/.test(item.name) || typeof item.description !== 'string' ||
          item.description.length > 300 || item.description.includes('\0')) {
        throw Error('Укажите название до 80 знаков и описание до 300 знаков.');
      }
      const name = item.view + ':' + nameKey(item.name);
      if (names.has(name)) throw Error('В этом виде уже есть такое название. Проверьте архив.');
      names.add(name);
      const {sources,period,blocks,metric} = item;
      if (!(shape(sources,['kind']) && sources.kind === 'all') &&
          !(shape(sources,['kind','ids']) && sources.kind === 'only' &&
            unique(sources.ids) && sources.ids.length && sources.ids.every(id))) {
        throw Error('Выберите источники или укажите «Все».');
      }
      if (!(shape(period,['kind']) && ['month','previousWeek','lastDay'].includes(period.kind)) &&
          !(shape(period,['kind','first','last']) && period.kind === 'fixed' &&
            calendar.valid(period.first) && calendar.valid(period.last) && period.first <= period.last)) {
        throw Error('Проверьте правило периода и обе даты.');
      }
      if (!unique(blocks) || !blocks.length || blocks.some(b => !['chart','table','trend','comparison','detail'].includes(b)) ||
          !['default','up','down'].includes(item.sort) || !(metric === 'result' || column(metric))) {
        throw Error('Выберите блоки сводки и показатель графика.');
      }
      checkLayout(item);
    }
  }

  function query(item, registry, today) {
    validate([item]);
    const view = registry.views.find(v => v.id === item.view);
    const definition = view?.versions[item.definition-1];
    if (!definition) throw Error('Версия вида отсутствует. Настройте копию варианта.');
    if (item.metric !== 'result' && !definition.fields[item.metric]) {
      throw Error('Показатель больше недоступен. Настройте вариант.');
    }
    if (item.sources.kind === 'only' && item.sources.ids.some(id => !registry.sources.some(s => s.id === id))) {
      throw Error('Сохранённый источник отсутствует. Выберите источники заново.');
    }
    const {period} = item;
    let range = {kind:'last_day'};
    if (period.kind !== 'lastDay') {
      const [first,last] = window.reportPresets.dates({period:period.kind,from:period.first,to:period.last}, today);
      range = {kind:'fixed',period:{first,last}};
    }
    return {view:item.view,definition:item.definition,sources:structuredClone(item.sources),window:range};
  }

  function open(scope, valid) {
    if (typeof scope !== 'string' || !/^[a-f0-9]{64}$/.test(scope)) {
      throw Error('Не удалось установить область личных настроек.');
    }
    const storageKey = prefix + scope;
    let store, original, saved = [], warning = '';
    try {
      store = window.localStorage;
      original = store.getItem(storageKey);
      if (original !== null) {
        const data = JSON.parse(original);
        if (!shape(data,['format','scope','items']) || data.format !== 1 || data.scope !== scope) {
          throw Error('Неизвестная версия настроек.');
        }
        validate(data.items);
        saved = data.items;
      }
      if (!window.navigator.locks?.request) throw Error('Не удалось установить блокировку.');
    } catch {
      warning = 'Личные настройки недоступны или повреждены. Запись отключена, исходные данные сохранены.';
    }

    async function save(items) {
      if (warning) throw Error(warning);
      validate(items);
      const next = structuredClone(items);
      const data = JSON.stringify({format:1,scope,items:next});
      if (data.length > 1500000) throw Error('Список вариантов слишком велик для локального сохранения.');
      await window.navigator.locks.request(storageKey, () => {
        if (!valid()) throw Error('Вариант не сохранён. Проверьте правки после обновления данных и сохраните ещё раз.');
        if (store.getItem(storageKey) !== original) {
          throw Error('Варианты изменены в другом окне. Обновите список.');
        }
        try {
          store.setItem(storageKey,data);
          if (store.getItem(storageKey) !== data) throw Error();
        } catch {
          throw Error('Не удалось подтвердить сохранение варианта. Проверьте свободное место.');
        }
        original = data;
        saved = next;
      });
    }
    return Object.freeze({get items() {return structuredClone(saved);}, warning, save});
  }
  window.managedPresets = Object.freeze({blank,duplicate,ordered,validate,query,open,layout,options});
})();
