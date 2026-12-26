/* A draft edits a detached copy. Only Save can replace a personal record. */
(function () {
  'use strict';
  const byId = id => document.getElementById(id);
  const model = window.reportPresets;
  let panel, dialog, session, draft, original, pending, saving = false;
  const dirty = () => session && (session.create || session.before !== session.initialBefore ||
    JSON.stringify(draft) !== JSON.stringify(original));

  function field(label, value, action) {
    const node = document.createElement('label'), input = document.createElement('input');
    input.type = 'checkbox';
    input.checked = value;
    input.addEventListener('change', () => { action(input.checked); preview(); });
    node.append(input,' ' + label);
    return node;
  }

  function preview() {
    const box = byId('editPreview');
    box.replaceChildren();
    const add = (name,width) => {
      const block = document.createElement('span');
      block.textContent = name;
      block.dataset.width = width;
      box.append(block);
    };
    if (draft.metrics) add('Итоги','full');
    for (const block of draft.blocks) if (block.visible) add(model.titles[block.id],block.width);
    if (!box.childElementCount) box.textContent = 'Добавьте хотя бы один блок.';
  }

  function blocks() {
    const list = byId('editBlocks');
    list.replaceChildren();
    draft.blocks.forEach((block, index) => {
      const row = document.createElement('div'), title = model.titles[block.id];
      row.dataset.block = block.id;
      row.append(field(title,block.visible,v => { block.visible = v; }),
        field('В печати',block.print,v => { block.print = v; }));
      const action = (label, kind, fn, disabled = false) => {
        const button = document.createElement('button');
        button.type = 'button';
        button.className = 'btn';
        button.textContent = label;
        button.dataset.action = kind;
        button.disabled = disabled;
        button.setAttribute('aria-label', title + ' · ' + label);
        button.addEventListener('click', () => {
          fn();
          blocks();
          const moved = list.querySelector('[data-block="' + block.id + '"]');
          const target = moved.querySelector('[data-action="' + kind + '"]');
          (target.disabled ? moved.querySelector('button:enabled') : target).focus();
        });
        row.append(button);
      };
      const move = step => draft.blocks.splice(index + step,0,...draft.blocks.splice(index,1));
      action('Выше','up',() => move(-1),index === 0);
      action('Ниже','down',() => move(1),index === draft.blocks.length-1);
      action(block.width === 'full' ? 'На половину' : 'На всю ширину','width',() => {
        block.width = block.width === 'full' ? 'half' : 'full';
      });
      list.append(row);
    });
    preview();
  }

  function read() {
    const f = draft.filters;
    session.before = byId('editPosition').value;
    draft.chartMetric = byId('editChartMetric').value;
    draft.name = byId('editName').value;
    draft.description = byId('editDescription').value;
    draft.metrics = byId('editMetrics').checked;
    draft.printMetrics = byId('editPrintMetrics').checked;
    draft.sort = byId('editSort').value;
    draft.ascending = byId('editAscending').checked;
    f.period = byId('editPeriod').value;
    f.metric = byId('editMetric').value;
    f.rule = byId('editRule').value;
    f.custom = f.rule === 'custom' ? byId('editBaseFrom').value : null;
    f.customEnd = f.rule === 'custom' ? byId('editBaseTo').value || null : null;
    f.from = f.period === 'fixed' ? byId('editFrom').value : null;
    f.to = f.period === 'fixed' ? byId('editTo').value : null;
    byId('editDates').hidden = f.period !== 'fixed';
    byId('editBase').hidden = f.rule !== 'custom';
    preview();
  }

  function message(text) {
    const error = byId('editError');
    error.hidden = !text;
    error.textContent = text;
    byId('editReload').hidden = !text || !session?.catalog.durable;
    if (text) error.scrollIntoView({block:'nearest'});
  }

  function display() {
    const f = draft.filters;
    const scope = window.referenceFilters.scope;
    const position = byId('editPosition');
    const other = session.catalog.items.filter(p => !p.archived && p.id !== draft.id);
    position.replaceChildren(...other.map((p,i) => new Option((i+1) + ' · Перед «' + p.name + '»',p.id)),
      new Option((other.length+1) + ' · В конце',''));
    position.value = session.before;
    if (position.selectedIndex < 0) position.value = '';
    byId('editChartMetric').value = draft.chartMetric;
    byId('editName').value = draft.name;
    byId('editDescription').value = draft.description;
    byId('editPeriod').value = f.period;
    byId('editFrom').value = f.from || scope?.from || '';
    byId('editTo').value = f.to || scope?.to || '';
    byId('editDates').hidden = f.period !== 'fixed';
    byId('editRule').value = f.rule;
    byId('editBaseFrom').value = f.custom || scope?.baseFrom || '';
    byId('editBaseTo').value = f.customEnd || '';
    byId('editBase').hidden = f.rule !== 'custom';
    byId('editMetric').value = f.metric;
    byId('editMetrics').checked = draft.metrics;
    byId('editPrintMetrics').checked = draft.printMetrics;
    byId('editSort').value = draft.sort;
    byId('editAscending').checked = draft.ascending;
    byId('editScope').textContent = [
      f.sourceId === null ? 'Общий итог' : window.referenceFilters.sourceName(f.sourceId) || 'Недоступный источник',
      f.organizations?.join(', ') ?? 'Все подразделения',
      f.works === 'all' ? 'Все работы' : (f.works === 'exclude' ? 'Исключено групп ' : 'Выбрано позиций ') + f.keys.length
    ].join(' · ');
    byId('editCapture').disabled = !window.referenceFilters.capturePreset();
    byId('editArchive').hidden = session.create || draft.id === 'standard';
    byId('editCopy').hidden = session.create;
    byId('editSave').textContent = session.catalog.durable ? 'Сохранить' : 'Сохранить до выхода';
    byId('editStorage').textContent = session.catalog.warning;
    byId('editStorage').hidden = !session.catalog.warning;
    blocks();
    message('');
  }

  function freshCopy(item) {
    const items = session.catalog.items;
    let name = item.name.slice(0,64) + ' · копия';
    for (let i = 2; items.some(p => p.name === name); i++) name = item.name.slice(0,64) + ' · копия ' + i;
    return {...structuredClone(item),name,id:crypto.randomUUID(),rev:1,archived:false};
  }

  function open(options) {
    session = options;
    const menu = options.catalog.items.filter(p => !p.archived);
    const index = menu.findIndex(p => p.id === options.active?.id);
    session.initialBefore = session.before = options.create || index < 0 ? '' : menu[index+1]?.id || '';
    original = structuredClone(options.active || model.standard());
    if (options.create) {
      original = freshCopy(original);
      original.name = '';
      const applied = window.referenceFilters.capturePreset();
      if (applied) {
        original.filters = applied;
        Object.assign(original,window.referenceResults.divisionSort);
        original.chartMetric = window.referenceResults.chartMetric;
      }
    }
    draft = structuredClone(original);
    panel.hidden = false;
    byId('refRoot').setAttribute('data-report-editor','');
    display();
    byId('editName').focus();
    byId('editName').select();
  }

  function close(changed = false) {
    if (!session) return;
    if (changed && dirty()) window.unifiedUI.notice('База изменилась. Черновик прежней базы закрыт без сохранения.',true);
    if (dialog.open) dialog.close();
    panel.hidden = true;
    panel.inert = false;
    byId('refRoot').removeAttribute('data-report-editor');
    if (changed) {
      for (const field of panel.querySelectorAll('input:not([type="checkbox"]), textarea')) field.value = '';
      byId('editScope').textContent = '';
    }
    pending = session = draft = original = null;
    saving = false;
  }

  function guard(action, opener, selecting = false) {
    if (saving) return;
    if (!dirty()) {
      close();
      return action();
    }
    pending = {action,opener,selecting};
    dialog.showModal();
    byId('discardStay').focus();
  }

  function stay() {
    const opener = pending?.opener;
    pending = null;
    dialog.close();
    if (opener?.isConnected) opener.focus();
  }

  function leave() {
    const action = pending?.action || session.exit;
    close();
    action();
  }

  async function save(archive = false) {
    if (!session || saving) return;
    const owner = session;
    const next = pending?.action === owner.exit ? null : pending?.action;
    const selecting = pending?.selecting;
    pending = null;
    if (dialog.open) dialog.close();
    panel.inert = saving = true;
    try {
      read();
      const items = owner.catalog.items, index = items.findIndex(p => p.id === draft.id);
      const item = structuredClone(draft);
      item.name = item.name.trim();
      if (!owner.create) {
        if (index < 0 || items[index].archived || items[index].rev !== original.rev) throw Error('Исходный вариант изменён. Перечитайте список.');
        item.rev++;
        item.archived = archive;
        items.splice(index,1);
      }
      const insertAt = owner.create || owner.before !== owner.initialBefore
        ? items.findIndex(p => p.id === owner.before && !p.archived) : index;
      items.splice(insertAt < 0 ? items.length : insertAt,0,item);
      await owner.apply(items,item.id,!selecting && !archive,owner.catalog);
      if (session !== owner) return;
      close();
      if (next) next();
      else if (!archive) document.querySelector('#s1 h1').focus({preventScroll:true});
    } catch (error) {
      if (session !== owner) return;
      panel.inert = saving = false;
      message(error.message);
      byId('editName').focus({preventScroll:true});
    }
  }

  function init() {
    panel = byId('reportEditor');
    dialog = byId('reportDiscard');
    panel.addEventListener('input', event => {
      if (['editFrom','editTo'].includes(event.target.id)) {
        draft.filters.kind = 'day';
        draft.filters.mode = 'range';
      }
      if (event.target.id === 'editPeriod') {
        const period = event.target.value;
        draft.filters.kind = ({latest:'week',month:'month',previousWeek:'week'})[period] || 'day';
        draft.filters.mode = period === 'fixed' || period === 'latest' ? 'range' : 'single';
      }
      read();
    });
    byId('editCapture').onclick = () => {
      const filters = window.referenceFilters.capturePreset();
      if (!filters) return message('Дождитесь применения фильтров.');
      draft.filters = filters;
      Object.assign(draft,window.referenceResults.divisionSort);
      draft.chartMetric = window.referenceResults.chartMetric;
      display();
    };
    byId('editAll').onclick = () => {
      Object.assign(draft.filters,{sourceId:null,organizations:null,works:'all',keys:[],chartGroupDetails:false});
      display();
    };
    byId('editDefault').onclick = () => {
      Object.assign(draft,{blocks:model.layout(),metrics:true,printMetrics:true,chartMetric:'auto',sort:'amount',ascending:false});
      display();
    };
    byId('editReset').onclick = () => {
      session.before = session.initialBefore;
      draft = structuredClone(original);
      display();
    };
    byId('editCopy').onclick = async () => {
      const owner = session;
      try {
        if (!byId('editReload').hidden) {
          const fresh = await owner.reload();
          if (session !== owner) return;
          owner.catalog = fresh;
        }
        owner.create = true;
        owner.initialBefore = owner.before = '';
        draft = freshCopy(draft);
        original = structuredClone(draft);
        display();
        byId('editName').select();
      } catch (error) { if (session === owner) message(error.message); }
    };
    byId('editReload').onclick = async () => {
      const owner = session;
      try {
        const fresh = await owner.reload();
        if (session !== owner) return;
        owner.catalog = fresh;
        if (owner.create) {
          // A new item has no disk revision. Keep the draft on top of
          // the freshly read list so the next save includes the other window.
          display();
          byId('editName').focus();
          return;
        }
        const active = fresh.items.find(p => p.id === draft.id && !p.archived);
        if (!active) return message('Вариант недоступен. Сохраните отдельную копию.');
        open({...owner, catalog:fresh, active, create:false});
      } catch (error) { if (session === owner) message(error.message); }
    };
    byId('editArchive').onclick = () => save(true);
    byId('editSave').onclick = () => save();
    byId('editCancel').onclick = () => guard(session.exit,byId('editCancel'));
    byId('discardSave').onclick = () => save();
    byId('discardStay').onclick = stay;
    byId('discardLeave').onclick = leave;
    dialog.addEventListener('cancel', event => { event.preventDefault(); stay(); });
    document.addEventListener('keydown', event => {
      if (event.key !== 'Escape' || !session || dialog.open || event.defaultPrevented ||
          document.querySelector('dialog:modal') || event.target.closest?.('#reportPicker') || CSS.supports('selector(select:open)') && event.target.closest?.('select:open')) return;
      event.preventDefault();
      guard(session.exit,event.target);
    });
    document.addEventListener('click', event => {
      const target = event.target.closest?.('#sharedHeader button:not(#reportPicker button)');
      if (!session || !target || target.closest('#navigationPlace')) return;
      event.preventDefault();
      event.stopPropagation();
      guard(() => target.click(),target);
    },true);
  }

  window.reportEditor = Object.freeze({init, open, close, guard});
})();
