/* The menu owns the selected report. A route or a workspace notification
   alone must never choose a preset or start an analysis. */
(function () {
  'use strict';
  const byId = id => document.getElementById(id);
  const model = window.reportPresets;
  let catalog, busy = false;
  let active = null, current = null, openSummary, leaveSummary;
  let root, menu, trigger, type, choices, list;

  function place() {
    if (choices.hidden) return;
    const navigation = byId('desktopNavigation'), rail = navigation.getBoundingClientRect();
    const inset = rail.width > 100 && navigation.clientHeight > 760;
    const focus = choices.contains(document.activeElement) ? document.activeElement : null;
    list.style.removeProperty('max-height');
    choices.style.removeProperty('max-height');
    const multiple = !byId('managedViews').hidden;
    if (multiple && inset) {
      const railEnd = byId('railManagement').getBoundingClientRect().bottom;
      const scale = trigger.currentCSSZoom || 1;
      const room = Math.floor((rail.bottom - railEnd) / scale - navigation.scrollTop -
        parseFloat(getComputedStyle(navigation).paddingBottom) +
        (choices.hasAttribute('popover') ? -6 : choices.offsetHeight) - 2);
      if (room >= 140) choices.style.maxHeight = Math.min(room,350) + 'px';
    }
    if (!multiple && inset && !list.hidden) {
      // Preserve the space used by the lower sections, even with 100 variants.
      // A short rail can show the same list outside the flow instead.
      const area = byId('railManagement').getBoundingClientRect();
      const scale = trigger.currentCSSZoom || 1;
      const available = (rail.bottom - area.bottom) / scale - navigation.scrollTop -
        parseFloat(getComputedStyle(navigation).paddingBottom) - 2;
      const room = Math.floor(available + (choices.hasAttribute('popover') ? -type.offsetHeight - 4 :
        list.offsetHeight) - (choices.hasAttribute('popover') ? byId('reportStorage').offsetHeight : 0));
      if (room >= 88) list.style.maxHeight = Math.min(room,280) + 'px';
    }
    if (inset && (multiple ? choices.style.maxHeight : list.hidden || list.style.maxHeight)) {
      if (choices.matches(':popover-open')) choices.hidePopover();
      choices.removeAttribute('popover');
      if (focus && document.activeElement !== focus) focus.focus({preventScroll:true});
      return;
    }
    if (!choices.hasAttribute('popover')) choices.setAttribute('popover', 'manual');
    if (!choices.matches(':popover-open')) choices.showPopover();
    if (focus && document.activeElement !== focus) focus.focus({preventScroll:true});
    const box = trigger.getBoundingClientRect(), scale = choices.currentCSSZoom || 1;
    const left = rail.width ? rail.right + 6 : box.left;
    const top = rail.width ? box.top : byId('sharedHeader').getBoundingClientRect().bottom + 4;
    const fit = (value, size, limit) => Math.max(6, Math.min(value, limit - size - 6)) / scale + 'px';
    const panel = choices.getBoundingClientRect();
    choices.style.left = fit(left, panel.width, innerWidth);
    choices.style.top = fit(top, panel.height, innerHeight);
  }

  function expandType(value) {
    type.setAttribute('aria-expanded', String(value));
    list.hidden = !value;
    place();
  }

  function expand(value, focus = false) {
    trigger.setAttribute('aria-expanded', String(value));
    if (!value && choices.matches(':popover-open')) choices.hidePopover();
    choices.hidden = !value;
    if (value) {
      expandType(true);
      const managed = choices.querySelector('[data-managed-id][aria-current]');
      if (managed) managed.scrollIntoView({block:'nearest'});
      const selected = list.querySelector('[aria-current]');
      if (selected) list.scrollTop += selected.getBoundingClientRect().top / (list.currentCSSZoom || 1) -
        list.getBoundingClientRect().top / (list.currentCSSZoom || 1);
    }
    if (focus) (value ? type : trigger).focus({preventScroll:true});
  }

  function usable(owner = current) {
    return owner && current === owner && owner.snapshot && owner.snapshot === window.unifiedUI.snapshot &&
      owner.token === window.sharedWorkspace?.state?.workspace_token;
  }

  function draw() {
    const group = active ? type.textContent : window.managedReports.viewName;
    const name = active?.name || window.managedReports.active?.name || '';
    byId('reportSelectedType').textContent = group;
    byId('reportSelectedName').textContent = name;
    trigger.title = ['Отчёт', group, name].filter(Boolean).join(' · ');
    trigger.setAttribute('aria-label', trigger.title);
    const buttons = [];
    function add(text, action) {
      const button = document.createElement('button');
      button.type = 'button';
      button.textContent = text;
      button.title = text;
      button.disabled = !usable() || busy;
      button.addEventListener('click', () => window.reportEditor.guard(action, button, Boolean(button.dataset.presetId)));
      buttons.push(button);
      return button;
    }
    if (catalog && usable()) {
      const items = catalog.items;
      for (const item of items.filter(p => !p.archived)) {
        const button = add(item.name, () => select(item.id));
        button.dataset.presetId = item.id;
        if (item.description) button.title += ' · ' + item.description;
        if (item.id === active?.id) {
          button.setAttribute('aria-current', 'true');
          button.setAttribute('aria-label', 'Выбрано · ' + item.name);
        }
      }
      add('+ Создать вариант', () => edit(true)).id = 'reportCreate';
      if (active) add('Настроить выбор', () => edit(false)).id = 'reportCustomize';
      for (const item of items.filter(p => p.archived)) {
        const restore = add('Вернуть · ' + item.name, () => restoreItem(item.id));
        restore.dataset.restoreId = item.id;
      }
    }
    const warning = byId('reportStorage');
    warning.textContent = usable() ? catalog?.warning || '' : 'Ожидание подключения к базе';
    warning.hidden = !warning.textContent;
    list.replaceChildren(...buttons);
    place();
  }

  function select(id) {
    if (!usable() || busy) return;
    const item = catalog.items.find(p => p.id === id && !p.archived);
    if (!item) return;
    window.managedReports.release();
    active = item;
    root.removeAttribute('data-awaiting-report');
    expand(false);
    draw();
    window.referenceFilters.openPreset(item);
    openSummary(item);
  }

  function edit(create) {
    if (!usable() || busy) return;
    expand(false);
    window.reportEditor.open({catalog, active, create, apply:saveEdit, reload, exit:() => trigger.focus()});
  }

  async function reload() {
    if (!usable() || !catalog?.durable) throw Error('Обновите подключение к базе.');
    const owner = current;
    const fresh = await model.open(owner.scope, () => usable(owner));
    if (!usable(owner) || !fresh.durable) throw Error('Не удалось перечитать варианты.');
    catalog = fresh;
    draw();
    return catalog;
  }

  async function saveEdit(items, id, open, target = catalog) {
    if (!usable() || busy) throw Error('Дождитесь подключения к базе.');
    if (target !== catalog) throw Error('Список изменился. Перечитайте варианты.');
    const owner = current;
    busy = true;
    try {
      await target.save(items);
      if (!usable(owner) || target !== catalog) return;
    } finally {
      busy = false;
    }
    if (id === active?.id && items.find(p => p.id === id)?.archived) {
      active = null;
      root.setAttribute('data-awaiting-report', '');
      window.referenceFilters.releasePreset();
      leaveSummary();
      draw();
      expand(true, true);
    } else if (open) select(id);
    else draw();
  }

  async function restoreItem(id) {
    const items = catalog.items, item = items.find(p => p.id === id);
    if (!item?.archived) return;
    item.archived = false;
    item.rev++;
    try {
      await saveEdit(items,id,false);
      list.querySelector('[data-preset-id="' + id + '"]')?.focus();
    } catch (error) { window.unifiedUI.notice(error.message,true); }
  }

  async function reorder(ids, apply) {
    if (!active || !usable() || busy) return;
    const item = active, items = catalog.items;
    const record = items.find(p => p.id === item.id);
    if (!record || record.archived || record.rev !== item.rev) {
      window.unifiedUI.notice('Вариант изменился. Выберите его заново перед сохранением порядка.',true);
      return;
    }
    record.blocks = ids.map(id => item.blocks.find(b => b.id === id));
    apply();
    record.rev++;
    try {
      await saveEdit(items,record.id,false);
      if (active === item) active = record;
    } catch (error) {
      window.unifiedUI.notice(error.message + ' Порядок изменён только на экране.',true);
    }
  }

  async function configure(snapshot) {
    const workspace = window.sharedWorkspace?.state || {};
    const token = workspace.workspace_token;
    if (current && (token !== current.token || current.mode !== workspace.mode ||
        snapshot && snapshot.preset_scope !== current.scope)) {
      window.reportEditor.close(true);
      active = null;
      current = catalog = null;
      root.setAttribute('data-awaiting-report', '');
      leaveSummary();
      expand(true);
    }
    if (!snapshot) {
      window.managedReports.configure(null, () => false);
      if (current) current.snapshot = null;
      draw();
      return false;
    }
    if (!current) current = {token, mode:workspace.mode, scope:snapshot.preset_scope};
    const owner = current;
    owner.snapshot = snapshot;
    void window.managedReports.configure(snapshot, () => usable(owner));
    if (!catalog) {
      const result = await model.open(owner.scope, () => usable(owner));
      if (!usable(owner) || owner.snapshot !== snapshot) return false;
      catalog = result;
    }
    draw();
    return Boolean(active);
  }

  function init(open, leave) {
    openSummary = open;
    leaveSummary = leave;
    root = byId('refRoot');
    root.setAttribute('data-awaiting-report', '');
    menu = byId('reportPicker');
    trigger = byId('reportToggle');
    type = byId('reportType');
    choices = byId('reportChoices');
    list = byId('reportPresets');
    byId('reportEdit').addEventListener('click', () => edit(false));
    window.reportEditor.init();
    window.managedReports.init({draw,hide:()=>expand(false),activate:()=>{
      if (active) window.referenceFilters.releasePreset();
      active = null;
      root.setAttribute('data-awaiting-report','');
      leaveSummary();
      expand(false);
    }});
    menu.addEventListener('keydown', event => {
      if (choices.hidden || !['ArrowDown','ArrowUp','Home','End'].includes(event.key)) return;
      const options = [...choices.querySelectorAll('button:enabled')].filter(b=>b.getClientRects().length);
      if (!options.length) return;
      const index = options.indexOf(document.activeElement);
      const next = event.key === 'Home' ? 0 : event.key === 'End' ? options.length-1 :
        event.key === 'ArrowUp' ? (index <= 0 ? options.length-1 : index-1) : (index+1) % options.length;
      event.preventDefault();
      options[next].focus();
    });
    trigger.addEventListener('click', () => expand(choices.hidden));
    for (const event of ['focus','pointerenter']) {
      trigger.addEventListener(event, () => trigger.removeAttribute('data-dismissed'));
    }
    trigger.addEventListener('keydown', event => {
      if (event.key === 'Escape' && choices.hidden && getComputedStyle(trigger,'::before').content !== 'none') {
        trigger.setAttribute('data-dismissed','');
        event.preventDefault();
      }
    });
    type.addEventListener('click', () => expandType(list.hidden));
    document.addEventListener('keydown', event => {
      if (event.key !== 'Escape' || choices.hidden || event.defaultPrevented ||
          document.querySelector('dialog:modal') || !menu.contains(event.target) &&
          event.target !== document.body) return;
      event.preventDefault();
      expand(false, true);
      trigger.setAttribute('data-dismissed','');
    });
    // Closing the inline list on pointerdown moves the pressed link before
    // mouseup. Wait until the click has a stable target.
    document.addEventListener('click', event => {
      if (!choices.hidden && !menu.contains(event.target) && !event.target.closest('dialog')) expand(false);
    },true);
    window.addEventListener('resize', place);
    const resize = new ResizeObserver(place);
    resize.observe(trigger);
    resize.observe(byId('desktopNavigation'));
    byId('desktopNavigation').addEventListener('scroll', place, {passive:true});
    draw();
  }

  window.reportPicker = Object.freeze({init, configure, reorder, show:() => expand(true, true),
    get active() { return active; }});
})();
