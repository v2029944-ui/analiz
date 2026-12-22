// Installed by the isolated ci-webview2 fixture only. No paths or grants from the page.
(function () {
  'use strict';
  const day = '2024-01-06';
  const options = {kind: 'legacy', options: {
    sheet: 'xl/worksheets/sheet1.xml', kind: 'day', start: day, periodDates: [day],
    organizations: ['СМУ16', 'АВТО', 'ТРАК', 'ЦЕНТР'],
    mappings: [{header_row: 1, work_col: 1, count_col: 2, amount_col: 3}]
  }};
  const warnings = {
    replace: 'Заменить ранее загруженные данные выбранного источника за этот день.',
    other: 'Учитывать вместе с данными другого источника за этот день. Возможен двойной учёт.',
    quality: 'Сохранить отчёт с замечаниями проверки.',
    ambiguous: 'Источник не определён однозначно. Подтверждаю выбранный источник.'
  };
  const format = new Intl.NumberFormat('ru-RU', {minimumFractionDigits: 2, maximumFractionDigits: 2});
  function node(tag, text, id) {
    const el = document.createElement(tag);
    if (text) el.textContent = text;
    if (id) el.id = 'generation' + id;
    return el;
  }
  function button(id, text, action) {
    const el = node('button', text, id);
    el.type = 'button';
    el.onclick = () => { if (!el.disabled && !el.hidden) action(); };
    return el;
  }
  function amount(el, value) {
    el.dataset.amount = Number.isFinite(value) ? String(value) : '';
    el.textContent = el.dataset.amount ? format.format(value) : '—';
  }

  window.openGenerationPanel = async function () {
    if (document.getElementById('generationPanel')) return false;
    for (const id of ['refRoot', 'startupStatus']) {
      const el = document.getElementById(id);
      if (el) el.hidden = true;
    }
    const panel = node('main', '', 'Panel');
    const status = node('p', '', 'Status');
    status.setAttribute('role', 'status');
    const connection = node('strong', '', 'Connection'), role = node('strong', '', 'Role');
    const number = node('strong', '', 'Number'), first = node('strong', '', 'Day'), next = node('strong', '', 'Next');
    const info = node('p'), totals = node('p'), commands = node('p');
    info.append(connection, ' · Поколение ', number, ' · Права — ', role);
    totals.append('Сумма за 06.01.2024 — ', first, ' · за 07.01.2024 — ', next);
    const sources = node('fieldset', '', 'Sources'), review = node('section', '', 'Review');
    const controls = node('p');
    const refresh = button('Refresh', 'Прочитать состояние', () => run('Читаем состояние…'));
    const sync = button('Sync', 'Синхронизировать', () => workspace('sync', 'Синхронизируем…'));
    const connect = button('Connect', 'Подключить', () => workspace('connect', 'Подключаем…'));
    const disconnect = button('Disconnect', 'Отключить', () => workspace('disconnect', 'Отключаем…'));
    const preview = button('Preview', 'Проверить input.xlsx', () => run('Проверяем книгу…', checkBook));
    const apply = button('Apply', 'Подтвердить и сохранить', () => run('Сохраняем…', saveBook));
    const cancel = button('Cancel', 'Отменить операцию', () => resolve('cancel'));
    const recover = button('Recover', 'Получить результат без повторной записи', () => resolve('recover'));
    commands.append(refresh, ' ', sync, ' ', disconnect, ' ', connect);
    controls.append(apply, ' ', recover, ' ', cancel);
    panel.append(node('h1', 'Тестовый режим · изолированная общая база'),
      node('p', 'Только синтетические данные. Рабочие базы отключены.'), info, totals,
      commands, sources, node('p', 'Тестовый файл input.xlsx за 06.01.2024.'), preview, review, controls, status);
    document.body.append(panel);

    let busy = false, snapshot = null, checked = null;
    let closed = false;
    window.addEventListener('pagehide', () => { closed = true; }, {once: true});
    const active = () => !closed && panel.isConnected && document.getElementById('refRoot')?.hidden !== false;
    async function invoke(command, args = {}) {
      if (!active()) throw Error('Тестовый экран закрыт.');
      const result = await window.__TAURI__.core.invoke(command, args);
      if (!active()) throw Error('Тестовый экран закрыт.');
      return result;
    }
    function smoke(action, workspaceToken, args = {}) {
      return invoke('smoke_generation', {action, workspaceToken, ...args});
    }
    async function read() {
      const status = await invoke('shared_workspace_status');
      const workspaceToken = status.workspace_token;
      if (status.mode !== 'isolated' || !workspaceToken) throw Error('Нет изолированного сеанса.');
      const state = await smoke('state', workspaceToken);
      if (Boolean(state.pending) !== status.pending || (status.available && !state.connected))
        throw Error('Состояние изменилось. Прочитайте его заново.');
      const choices = status.available && state.writable
        ? await invoke('native_parts_import_sources', {workspaceToken}) : [];
      return {...state, status, workspaceToken, choices};
    }
    function selected() {
      return sources.querySelector('input:checked')?.value;
    }
    function update() {
      const ready = snapshot?.status.available && snapshot.writable;
      const pending = snapshot?.pending;
      refresh.disabled = busy || !!checked;
      connect.disabled = busy || !snapshot || snapshot.connected;
      disconnect.disabled = sync.disabled = busy || !snapshot?.connected || !!pending;
      sources.disabled = busy || !ready || !!pending;
      preview.disabled = sources.disabled || !selected();
      cancel.hidden = !pending;
      recover.hidden = !pending || snapshot.status.available;
      cancel.disabled = recover.disabled = busy || !snapshot?.connected || !snapshot.writable;
      apply.hidden = !checked;
      for (const input of review.querySelectorAll('input')) input.disabled = busy;
      apply.disabled = busy || !checked || !ready || selected() !== checked.args.sourceId ||
        !!review.querySelector('input:not(:checked)');
      panel.setAttribute('aria-busy', String(busy));
    }
    sources.onchange = review.onchange = update;
    function render() {
      const s = snapshot, pending = s?.pending;
      connection.textContent = !s ? 'Состояние неизвестно' : !s.connected ? 'Отключено' :
        s.status.available ? 'Подключено' : 'Данные недоступны';
      role.textContent = !s ? '—' : s.writable ? 'Чтение и запись' : 'Только чтение';
      number.textContent = s?.status.generation ?? '—';
      amount(first, s?.day);
      amount(next, s?.next);
      sources.replaceChildren(node('legend', 'Источник отчёта'));
      for (const choice of s?.choices || []) {
        const input = node('input'), label = node('label');
        input.type = 'radio';
        input.name = 'generationSource';
        input.value = choice.id;
        input.checked = pending?.selected === choice.id;
        label.append(input, ' ', choice.name);
        sources.append(label, ' ');
      }
      if (!sources.querySelector('input')) sources.append('Нет доступных источников для записи.');
      review.replaceChildren();
      if (s?.status.error) review.append(node('p', s.status.error));
      if (!pending) return;
      if (!checked) {
        review.append(node('p', 'Осталась незавершённая операция. Автоматической записи нет. ' +
          (s.status.available ? 'Отмените её и проверьте книгу заново.' :
            'Получите результат ранее отправленной записи или отмените неопубликованную операцию.')));
        return;
      }
      const {source, sampleDays, quality} = checked.result;
      const value = node('strong');
      amount(value, sampleDays[0].sourceAmount);
      const summary = node('p', 'Источник «' + source.name + '». Сумма из файла — ');
      summary.append(value, '. Замечаний — ' + quality.issues + '.');
      review.append(summary, node('strong', 'Проверьте условия перед записью в тестовую базу.'));
      for (const [name, text] of Object.entries(warnings)) {
        if (!checked.required[name]) continue;
        const input = node('input', '', name[0].toUpperCase() + name.slice(1));
        input.type = 'checkbox';
        input.name = name;
        const line = node('p'), label = node('label');
        label.append(input, ' ', text);
        line.append(label);
        review.append(line);
      }
    }
    async function checkBook() {
      const {workspaceToken, choices} = snapshot, sourceId = selected();
      if (!choices.some(choice => choice.id === sourceId)) throw Error('Выберите источник отчёта.');
      const args = {workspaceToken, sourceId, source: 'input.xlsx', options};
      const result = await invoke('native_parts_import_preview', args);
      return {args, result};
    }
    function accept(result, args) {
      const {pending, workspaceToken} = snapshot;
      if (args.workspaceToken !== workspaceToken || result.source.id !== args.sourceId ||
          result.sampleDays.length !== 1 || result.sampleDays[0].day !== day)
        throw Error('Изменились данные, сеанс или источник. Повторите проверку.');
      if (!result.changedCount && !pending) return 'Изменений нет. Повторная запись не нужна.';
      if (!pending?.ticket || pending.approved || pending.subject !== day || pending.required.remove ||
          pending.selected !== args.sourceId || !snapshot.choices.some(choice =>
            choice.id === args.sourceId && choice.name === result.source.name) ||
          !result.reviewToken || !result.changedCount || !snapshot.status.available || !snapshot.writable)
        throw Error('Не удалось подтвердить состояние проверки.');
      const required = {...pending.required};
      required.replace ||= result.replacementCount > 0;
      required.other ||= result.otherSourceCount > 0;
      required.quality ||= result.quality.issues > 0 || result.quality.mismatch_reports > 0 ||
        result.quality.relevant_source_issues > 0;
      checked = {args, result, ticket: pending.ticket, required};
      return 'Книга проверена. Подтвердите условия или отмените операцию.';
    }
    async function saveBook() {
      const {args, result, ticket, required} = checked;
      const {workspaceToken, sourceId} = args;
      const decision = {remove: false};
      for (const name of Object.keys(warnings)) {
        decision[name] = !!review.querySelector('input[name="' + name + '"]:checked');
        if (required[name] && !decision[name]) throw Error('Подтвердите условия записи.');
      }
      const {pending, writable} = await smoke('state', workspaceToken);
      if (!writable || pending?.ticket !== ticket || pending.approved || pending.selected !== sourceId ||
          selected() !== sourceId) throw Error('Проверка устарела. Прочитайте состояние заново.');
      await smoke('confirm', workspaceToken, {ticket, sourceId, decision});
      await invoke('native_parts_import_apply', {...args, reviewToken: result.reviewToken, confirmation: {
        replacePart: decision.replace, acceptOtherSource: decision.other, acceptQuality: decision.quality
      }});
      return 'Данные сохранены.';
    }
    function resolve(action) {
      return run(action === 'cancel' ? 'Отменяем…' : 'Получаем результат…', async () => {
        await smoke(action, snapshot.workspaceToken, {ticket: snapshot.pending.ticket});
        return action === 'cancel' ? 'Операция отменена.' : 'Результат получен без повторной записи.';
      });
    }
    function workspace(action, text) {
      return run(text, async () => {
        const args = {workspaceToken: snapshot.workspaceToken};
        if (action === 'connect') args.folder = 'fixture';
        await invoke('shared_workspace_' + action, args);
      });
    }
    async function run(text, action) {
      if (busy || !active()) return false;
      busy = true;
      update();
      status.textContent = text;
      let result, error = '';
      try {
        result = await action?.();
      } catch (e) {
        error = e?.message || String(e);
      }
      // A lost receipt never retries a mutation. Only read the authoritative state.
      checked = null;
      snapshot = null;
      try {
        snapshot = await read();
        if (!active()) return false;
        if (result?.args) result = accept(result.result, result.args);
      } catch (e) {
        error += ' ' + (e?.message || String(e));
      } finally {
        busy = false;
        if (active()) {
          render();
          status.textContent = error ? 'Ошибка. ' + error : result || 'Состояние обновлено.';
          update();
        }
      }
      return !error;
    }
    return run('Читаем состояние…');
  };
})();
