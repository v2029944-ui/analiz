/* The active workspace is selected by Rust. Every data request captures its identity. */
(function () {
  'use strict';
  // These requests bypass bridge.tracked. Report only their names, without
  // changing IPC, locking or forwarding paths and workspace tokens to the UI.
  const workspaceRequests = new Set();
  function announceWorkspaceRequests() {
    try {
      window.dispatchEvent?.(new CustomEvent('workspace-activity-change', {
        detail: [...workspaceRequests].map(item => item.name)
      }));
    } catch { /* An activity observer must not affect a database request. */ }
  }
  function raw(name, args = {}) {
    if (!name.startsWith('shared_workspace_')) return window.__TAURI__.core.invoke(name, args);
    return workspaceRequest(name, args);
  }
  async function workspaceRequest(name, args) {
    const item = {name};
    workspaceRequests.add(item);
    announceWorkspaceRequests();
    try { return await window.__TAURI__.core.invoke(name, args); }
    finally {
      workspaceRequests.delete(item);
      announceWorkspaceRequests();
    }
  }
  let state = null, bootstrap = null, ready = false, timer = null, busy = false;
  let automaticCheck = null, statusRefresh = null, activationBackup = null;
  let transfer = null, renderedTransferPage = null;
  const transferBatchLimit = 25;
  const selectedTransferIds = new Set();
  const statusMessage = error => window.analizUserError ? window.analizUserError(error) : error?.message || String(error);

  function accepted(result) {
    if (!result || !['personal','shared'].includes(result.mode) || typeof result.workspace_token !== 'string' ||
        !result.workspace_token || typeof result.available !== 'boolean' || typeof result.pending !== 'boolean' ||
        (result.mode === 'shared' && typeof result.folder !== 'string')) {
      throw Error('Приложение не смогло определить активную базу.');
    }
    return Object.freeze({...result});
  }

  function initial() {
    if (state) return Promise.resolve(state);
    if (!bootstrap) bootstrap = raw('shared_workspace_status')
      .then(result => (state = accepted(result))).finally(() => { bootstrap = null; });
    return bootstrap;
  }

  function refreshChangedWorkspace(selected) {
    if (statusRefresh || selected.workspace_token !== state?.workspace_token) return;
    // The failed caller may itself be refreshing the UI. Let it unwind first.
    statusRefresh = raw('shared_workspace_status')
      .then(result => {
        if (selected.workspace_token === state?.workspace_token) return apply(result);
      })
      .catch(error => render(statusMessage(error)))
      .finally(() => { statusRefresh = null; });
  }

  // The import already has a verified receipt. Read the local generation before
  // refreshing the view so the next preview starts on our own committed head.
  // A late reply must never restore an old selection or clear a pending write.
  async function afterManualImport(token) {
    const selected = state;
    if (selected?.mode !== 'shared' || selected.workspace_token !== token) return;
    const fresh = accepted(await raw('shared_workspace_status'));
    if (state !== selected || fresh.workspace_token !== token || fresh.mode !== 'shared' ||
        fresh.folder !== selected.folder || !fresh.available || fresh.pending ||
        !selected.available || selected.pending || !Number.isSafeInteger(fresh.generation) ||
        fresh.generation <= selected.generation) return;
    state = fresh;
    render();
  }

  async function invoke(command, args) {
    const selected = state || await initial();
    if (!selected.available || selected.pending) throw Error(selected.error ? statusMessage(selected.error) : 'Общая база временно недоступна.');
    let response;
    try {
      response = await raw(command, {...args, workspaceToken: selected.workspace_token});
    } catch (error) {
      if (error?.code === 'workspace_changed') refreshChangedWorkspace(selected);
      throw error;
    }
    if (selected.workspace_token !== state?.workspace_token) throw Error('Активная база изменилась. Повторите действие.');
    return response;
  }

  const node = id => document.getElementById(id);
  const sharedActivationControl = selected => selected?.mode === 'shared' && !selected.parts_only &&
    (selected.shared_parts_activation_available === true || selected.shared_parts_activation_smoke === true);
  const canActivateParts = selected => sharedActivationControl(selected) && selected.available &&
    !selected.pending && !selected.report_parts && Number.isSafeInteger(selected.generation) && selected.generation > 0;
  const supportsSharedReturn = selected => selected?.mode === 'shared' && !selected.parts_only && selected.report_parts &&
    (selected.shared_parts_return_available === true || selected.shared_parts_activation_smoke === true) &&
    Number.isSafeInteger(selected.retention_limit);
  const saveInProgress = () => Boolean(window.tauriOperations?.updating || window.tauriOperations?.saves);
  let partsSettingsKey = null;
  async function renderPartsSettings() {
    const panel = node('reportPartsSettings');
    if (!panel) return;
    const selected = state;
    const personal = selected?.mode === 'personal' && (selected.personal_excel === true || selected.diagnostic_personal_excel === true);
    const revision = personal ? window.unifiedUI?.revision : null;
    panel.hidden = !selected?.report_parts && !personal;
    const fields = node('reportPartsNames'), message = node('reportPartsSettingsStatus');
    if (panel.hidden || !selected.available || selected.pending || (personal && !Number.isSafeInteger(revision))) {
      partsSettingsKey = null;
      fields.replaceChildren();
      message.textContent = panel.hidden ? '' : personal ? 'Загрузка источников…' : 'Общая база недоступна.';
      return;
    }
    const key = selected.workspace_token + ':' + (personal ? revision : selected.generation);
    const current = () => state?.workspace_token === selected.workspace_token &&
      (personal ? window.unifiedUI?.revision === revision : state.generation === selected.generation);
    if (partsSettingsKey === key) return;
    partsSettingsKey = key;
    fields.replaceChildren();message.textContent = 'Загрузка источников…';
    try {
      const sources = await invoke('native_parts_import_sources', {});
      if (partsSettingsKey !== key || !current()) return;
      sources.forEach((source, index) => {
        const row = document.createElement('div'), label = document.createElement('label');
        const input = document.createElement('input'), save = document.createElement('button');
        label.textContent = 'Название источника ' + (index === 0 ? 'А' : 'Б');
        input.value = source.name;input.maxLength = 200;input.required = true;label.append(input);
        save.className = 'button secondary';save.type = 'button';save.textContent = 'Сохранить название';
        save.disabled = true;
        input.addEventListener('input', () => {save.disabled = input.value.trim() === source.name;});
        save.addEventListener('click', async () => {
          const name = input.value.trim();
          if (!name) {message.textContent = 'Введите непустое название источника.';input.focus();return;}
          if (!current()) {
            message.textContent = (personal ? 'Личная' : 'Общая') + ' база обновилась. Проверьте названия источников.';return;
          }
          if (busy || saveInProgress()) return;
          const restoreFocus = document.activeElement === save;
          busy = true;
          input.disabled = save.disabled = true;
          let failed = false;
          try {
            if (personal) {
              const rename = selected.diagnostic_personal_excel === true
                ? window.desktopAPI.smokePersonalRenameSource : window.desktopAPI.nativePersonalRenamePartsSource;
              const result = await rename({
                workspaceToken:selected.workspace_token,revision,sourceId:source.id,name
              });
              if (!current()) return;
              const snapshot = await window.unifiedUI.refreshWorkspace();
              if (state?.workspace_token === selected.workspace_token && snapshot?.revision === result.revision) {
                await renderPartsSettings();
                if (state?.workspace_token === selected.workspace_token && window.unifiedUI.revision === result.revision)
                  message.textContent = 'Название источника сохранено.';
              }
            } else {
              const result = await window.desktopAPI.sharedWorkspaceRenamePartsSource({
                workspaceToken:selected.workspace_token,generation:selected.generation,sourceId:source.id,name
              });
              if (state?.workspace_token !== selected.workspace_token) return;
              await apply(result, true);
              if (state?.workspace_token === result.workspace_token) message.textContent = 'Название источника сохранено.';
            }
          } catch (error) {
            failed = true;
            if (current()) message.textContent = statusMessage(error);
          } finally {
            busy = false;
            input.disabled = false;
            save.disabled = input.value.trim() === source.name;
            schedule();
            if (failed && restoreFocus && partsSettingsKey === key && input.isConnected &&
                (document.activeElement === document.body || document.activeElement === save) &&
                input.getClientRects().length) input.focus({preventScroll:true});
          }
        });
        row.append(label, save);fields.append(row);
      });
      message.textContent = '';
    } catch (error) {
      if (partsSettingsKey === key) {partsSettingsKey = null;message.textContent = statusMessage(error);}
    }
  }

  function render(error) {
    const status = node('sharedWorkspaceStatus'), message = node('sharedWorkspaceMessage');
    let label;
    if (state?.mode === 'shared') {
      const connection = state.pending ? 'Ожидается подтверждение сохранения' :
        !state.available ? 'Связь с общей базой отсутствует' : 'Общая база подключена';
      label = connection + (Number.isSafeInteger(state.generation) ? ' · версия ' + state.generation : '');
    } else label = state ? 'Общая папка не подключена.' : 'Не удалось определить активную базу.';
    const mode = node('sharedWorkspaceMode');
    const summary = state?.mode === 'personal' ? 'в личную базу' :
      state?.pending ? 'Общая база · сохранение ожидает отправки' :
      state?.mode === 'shared' ? (state.available ? 'в общую базу' : 'Общая база недоступна') : 'База не определена';
    mode.textContent = summary;
    const shared = state?.mode === 'shared', local = state?.mode === 'personal';
    node('personalDatabaseCard').dataset.selected = String(local);
    node('sharedDatabaseCard').dataset.selected = String(shared);
    node('personalDatabaseSelection').textContent = local ? '✓ Используется сейчас' : '';
    const path = node('personalDatabasePath');
    path.textContent = state?.personal_database_path || '';
    path.hidden = !path.textContent;
    node('sharedDatabaseSelection').textContent = shared ? '✓ Используется сейчас' : '';
    const sharedPath = node('sharedDatabasePath');
    sharedPath.textContent = shared ? state.folder : '';
    sharedPath.hidden = !sharedPath.textContent;
    node('sharedWorkspaceDisconnect').hidden = !shared;
    node('sharedWorkspaceDisconnect').disabled = busy || Boolean(state?.pending);
    node('sharedWorkspaceConnect').textContent = shared ? 'Выбрать другую общую папку' : 'Подключить общую папку';
    if (state?.parts_only) {
      node('sharedDatabaseHelp').textContent = 'Выберите папку с базой A/B или пустую папку и подтвердите создание новой базы. Базы без A/B открывайте в версии 1.x.';
      node('databaseImportHelp').textContent = state.parts_folder_available
        ? 'В разделе «Отчёты» выберите папку Excel, проверьте дневные файлы и укажите для каждого источник А или Б. Автоимпорт включается на этот сеанс. Коллеги увидят отчёты после синхронизации.'
        : 'Добавляйте отчёты вручную. Папочный автоимпорт для A/B недоступен. Коллеги увидят отчёты после синхронизации.';
    }
    if (status.textContent !== label) status.textContent = label;
    const detail = error || (state?.error ? statusMessage(state.error) : '');
    if (message.textContent !== detail) message.textContent = detail;
    message.hidden = !message.textContent;
    node('sharedWorkspaceConnect').disabled = busy || Boolean(state?.pending);
    node('sharedWorkspaceRetry').hidden = !error && Boolean(state?.available) && !state?.pending;
    node('sharedWorkspaceRetry').textContent = state?.pending ? 'Повторить отправку' : 'Повторить подключение';
    node('sharedWorkspaceRetry').disabled = busy;
    node('sharedWorkspaceDiscard').hidden = !state?.pending;
    node('sharedWorkspaceDiscard').disabled = busy;
    const reset = node('sharedWorkspaceReset');
    if (reset) {
      reset.hidden = !shared || state.pending;
      reset.disabled = busy || Boolean(window.tauriOperations?.updating || window.tauriOperations?.saves);
    }
    const activate = node('sharedWorkspaceActivateParts');
    if (activate) {
      activate.hidden = !sharedActivationControl(state) || Boolean(state.report_parts);
      activate.disabled = busy || !canActivateParts(state) || saveInProgress();
    }
    const activationUnavailable = node('sharedPartsActivationUnavailable');
    if (activationUnavailable) {
      activationUnavailable.hidden = !shared || state.parts_only || !state.available || state.pending ||
        state.report_parts || sharedActivationControl(state);
    }
    const returnButton = node('sharedWorkspaceReturnToV4');
    if (returnButton) {
      returnButton.hidden = !supportsSharedReturn(state);
      returnButton.disabled = busy || !state?.available || state.pending || saveInProgress() ||
        !Number.isSafeInteger(window.unifiedUI?.revision);
    }
    const returnStatus = node('sharedPartsReturnUnavailable');
    if (returnStatus) returnStatus.hidden = !shared || state.parts_only || !state.report_parts || supportsSharedReturn(state);
    const backup = node('sharedPartsActivationBackup');
    if (backup) {
      const text = activationBackup && 'Проверенная резервная копия до включения источников: ' + activationBackup;
      if (backup.textContent !== (text || '')) backup.textContent = text || '';
      backup.hidden = !text;
    }
    const retention = node('sharedSnapshotRetention'), retentionStatus = node('sharedSnapshotRetentionStatus');
    if (retention && retentionStatus) {
      retention.hidden = !shared || !Number.isSafeInteger(state?.retention_limit);
      retention.disabled = busy || !state?.available || state.pending;
      retention.textContent = state?.retention_enabled ? 'Выключить очистку снимков' : 'Включить очистку снимков';
      const warning = state?.retention_warning ? 'Очистка снимков: ' + statusMessage(state.retention_warning) : '';
      const description = state?.retention_enabled ? (state.report_parts
        ? 'Автоочистка включена. Сохраняются последние ' + state.retention_limit + ' снимка и два проверенных снимка активации.'
        : 'Автоочистка включена. В папке будет храниться до ' + state.retention_limit + ' снимков.') : '';
      const retentionText = [description, warning].filter(Boolean).join(' ');
      if (retentionStatus.textContent !== retentionText) retentionStatus.textContent = retentionText;
      retentionStatus.hidden = !shared || !retentionText;
    }
    renderTransfer();
  }

  function schedule() {
    clearTimeout(timer);
    if (state?.manual_retry_only) return;
    if (ready && (!state || state.mode === 'shared')) timer = setTimeout(() => {
      automaticCheck = check(false).finally(() => { automaticCheck = null; });
      return automaticCheck;
    }, 5000);
  }

  async function apply(result, force = false) {
    const previous = state;
    state = accepted(result);
    if (previous?.folder !== state.folder) activationBackup = null;
    void renderPartsSettings();
    if (previous?.workspace_token !== state.workspace_token) { transfer = null; selectedTransferIds.clear(); }
    if (previous && (previous.workspace_token !== state.workspace_token || (previous.available && !state.available))) {
      const sameSharedFolder = previous.mode === 'shared' && state.mode === 'shared' && previous.folder === state.folder;
      window.nativeFolderAutoImport?.forgetWorkspaceSession(sameSharedFolder && (state.report_parts || state.pending));
    }
    window.nativeFolderAutoImport?.setPartsMode?.(Boolean(state.auto_import_blocked || state.report_parts));
    if (force || !previous || state.workspace_token !== previous.workspace_token ||
        state.available !== previous.available || state.pending !== previous.pending) {
      render();
      await window.unifiedUI.refreshWorkspace();
    }
  }

  async function check(manual) {
    if (busy || (!manual && state?.manual_retry_only)) return;
    if (window.tauriOperations?.updating) { schedule(); return; }
    const previous = state;
    busy = true;
    let error = '';
    try {
      let result;
      try { result = await raw('shared_workspace_sync'); }
      catch (failure) {
        if (state !== previous) return;
        if (previous?.mode !== 'shared') throw failure;
        // Preserve the configured folder on transport failure and block stale reads/writes.
        result = {...previous, available: false, error: statusMessage(failure)};
      }
      // A typed workspace change can refresh status while this IPC is pending.
      if (state !== previous) return;
      await apply(result, manual && !window.unifiedUI.snapshot);
    } catch (failure) {
      error = statusMessage(failure);
    } finally {
      busy = false;
      render(error);
      schedule();
    }
  }

  async function connect() {
    if (automaticCheck) {
      const selected = state;
      await automaticCheck;
      // Sync can advance the revision of the selected share while the click is waiting.
      if (!ready || selected?.mode !== state?.mode || selected?.folder !== state?.folder) return;
    }
    if (busy || !state || state.pending || window.tauriOperations?.updating || window.tauriOperations?.saves) return;
    busy = true;
    render();
    let error = '';
    try {
      const path = await window.desktopAPI.chooseSharedFolder();
      if (!path) return;
      if (state?.mode === 'shared' && !state.available) window.nativeFolderAutoImport?.forgetWorkspaceSession();
      else await window.nativeFolderAutoImport?.stopForWorkspaceChange();
      const result = await raw('shared_workspace_connect', {folder: path});
      await apply(result, true);
    } catch (failure) { error = statusMessage(failure); }
    finally { busy = false; render(error); schedule(); }
  }

  async function disconnect() {
    if (automaticCheck) {
      const selected = state?.workspace_token;
      await automaticCheck;
      if (!ready || state?.workspace_token !== selected) return;
    }
    if (busy || state?.mode !== 'shared' || state.pending || window.tauriOperations?.updating || window.tauriOperations?.saves) return;
    busy = true;
    render();
    const token = state.workspace_token;
    let error = '';
    try {
      if (!await window.confirm('Перейти в личную базу на этом компьютере? Отчёты останутся в своих базах. Автоимпорт из папки в этом сеансе остановится.')) return;
      if (state.available) await window.nativeFolderAutoImport?.stopForWorkspaceChange();
      else window.nativeFolderAutoImport?.forgetWorkspaceSession();
      const result = await raw('shared_workspace_disconnect', {workspaceToken: token});
      await apply(result, true);
    } catch (failure) { error = statusMessage(failure); }
    finally { busy = false; render(error); schedule(); }
  }

  async function discard() {
    if (busy || !state?.pending || window.tauriOperations?.updating) return;
    busy = true;
    render();
    const token = state.workspace_token;
    let error = '';
    try {
      const confirmed = await window.confirm('Отменить неподтверждённые изменения и получить актуальную общую базу?');
      if (!confirmed) return;
      const result = await raw('shared_workspace_discard_pending', {workspaceToken: token});
      await apply(result, true);
    } catch (failure) { error = statusMessage(failure); }
    finally { busy = false; render(error); schedule(); }
  }

  async function resetShared() {
    if (busy || state?.mode !== 'shared' || state.pending || window.tauriOperations?.updating || window.tauriOperations?.saves) return;
    const token = state.workspace_token;
    busy = true;
    render();
    let error = '', receipt = null;
    try {
      const preview = await raw('shared_workspace_reset_preview', {workspaceToken: token});
      if (preview.folder !== state.folder || !Number.isSafeInteger(preview.confirmedGeneration) ||
          !Number.isSafeInteger(preview.foundGeneration) ||
          (preview.foundGeneration !== 0 && preview.foundGeneration !== preview.confirmedGeneration)) {
        throw Error('Не удалось подтвердить состояние общей папки.');
      }
      const missing = preview.foundGeneration !== preview.confirmedGeneration;
      const consequence = missing
        ? '\nСнимки отсутствуют: последнее подтверждённое поколение ' + preview.confirmedGeneration + '. Продолжайте только после намеренного удаления. Чтобы вернуть отчёты, сначала восстановите исходные снимки и повторите подключение.'
        : state.retention_enabled ? '\nПри включённой автоочистке в папке будет храниться до ' + state.retention_limit + ' снимков.'
          : '\nПрежние снимки останутся в папке для восстановления.';
      if (!await window.confirm('Создать пустую общую базу в папке:\n' + preview.folder +
          '\nПосле синхронизации коллеги увидят пустые отчёты и настройки по умолчанию. Личные базы и файлы Excel сохранятся.' + consequence)) return;
      if (token !== state.workspace_token || state.pending || window.tauriOperations?.updating || window.tauriOperations?.saves) return;
      if (state.available) await window.nativeFolderAutoImport?.stopForWorkspaceChange();
      else window.nativeFolderAutoImport?.forgetWorkspaceSession();
      receipt = await raw('shared_workspace_reset_apply', {workspaceToken: token, preview});
      await apply(receipt, true);
    } catch (failure) {
      error = receipt ? 'Общая база сброшена. Не удалось обновить экран: ' + statusMessage(failure) : statusMessage(failure);
      if (!receipt) try { await apply(await raw('shared_workspace_status')); } catch { /* Keep the original failure visible. */ }
    } finally { busy = false; render(error); schedule(); }
  }

  function sharedActivationReview(result, selection) {
    if (result?.folder !== selection.folder || result.generation !== selection.generation ||
        !Number.isSafeInteger(result.revision) || result.revision < 0 || !/^[0-9a-f]{64}$/.test(result.digest)) {
      throw Error('Не удалось подтвердить версию общей базы. Синхронизируйте её и повторите попытку.');
    }
    return {folder: result.folder, generation: result.generation, revision: result.revision, digest: result.digest};
  }

  async function activateParts() {
    if (busy || !canActivateParts(state) || saveInProgress()) return;
    const selection = state, workspaceToken = selection.workspace_token;
    busy = true;
    render();
    let message = '', receipt = null;
    const requireCurrent = () => {
      if (state !== selection || saveInProgress()) {
        throw Error('Состояние общей базы изменилось. Повторите подтверждение.');
      }
    };
    const review = async () => {
      const result = await raw('shared_workspace_parts_activation_preview', {workspaceToken});
      requireCurrent();
      return sharedActivationReview(result, selection);
    };
    try {
      const preview = await review();
      const confirmed = await window.confirm(
        'Включить источники отчётов для общей базы?\n\n' + preview.folder +
        '\nПоколение ' + preview.generation + ', ревизия SQLite ' + preview.revision +
        '\nSHA-256: ' + preview.digest + '\n\n' +
        'Перед публикацией программа создаст и проверит резервную копию на этом компьютере. ' +
        'Сохранённые отчёты останутся в базе. Автоимпорт из папки Excel будет недоступен. Сохранённые правила и данные останутся. ' +
        'Перенос составных дней между базами отложен.\n\n' +
        'Продолжая, вы подтверждаете, что проверили обновление всех компьютеров, которые работают с этой папкой, ' +
        'до одной версии с поддержкой источников отчётов и закрыли старые сеансы. Сброс общей базы создаёт пустые отчёты и не служит возвратом к v4.'
      );
      if (confirmed !== true) return;
      requireCurrent();
      const latest = await review();
      if (latest.revision !== preview.revision || latest.digest !== preview.digest) {
        throw Error('Общая база изменилась. Повторите подтверждение для текущей ревизии.');
      }
      // The native Apply must still revalidate the full preview under the publication lock.
      receipt = await raw('shared_workspace_parts_activation_apply', {workspaceToken, preview, clientsConfirmed: true});
      if (state !== selection) {
        await apply(await raw('shared_workspace_status'));
        if (state.folder !== selection.folder || !state.report_parts) return;
        activationBackup = receipt.backupPath;
      } else {
        activationBackup = receipt.backupPath;
        await apply(receipt.status, true);
      }
      message = 'Источники отчётов включены.';
    } catch (failure) {
      message = receipt ? 'Источники отчётов включены. Не удалось обновить экран: ' + statusMessage(failure) : statusMessage(failure);
      if (!receipt) try { await apply(await raw('shared_workspace_status')); } catch { /* Keep the original failure visible. */ }
    } finally { busy = false; render(message); schedule(); }
  }

  async function returnSharedToV4() {
    const selection = state, revision = window.unifiedUI?.revision;
    if (busy || !supportsSharedReturn(selection) || !selection.available || selection.pending ||
        saveInProgress() || !Number.isSafeInteger(revision)) return;
    busy = true;
    render();
    let message = '';
    try {
      const receipt = await raw('shared_workspace_return_to_v4', {
        workspaceToken: selection.workspace_token, revision
      });
      if (receipt && state?.workspace_token === selection.workspace_token) {
        message = 'База v4 проверена и сохранена в отдельной папке: ' + receipt.folder +
          '. Резерв текущей v6: ' + receipt.v6Backup + '. Для работы с v4 выберите новую общую папку.';
      }
    } catch (failure) {
      if (state?.workspace_token === selection.workspace_token) message = statusMessage(failure);
    } finally { busy = false; render(message); schedule(); }
  }

  async function changeSnapshotRetention() {
    if (state?.mode !== 'shared' || !state.available || state.pending || !Number.isSafeInteger(state.retention_limit)) return;
    const {folder, workspace_token: token, retention_limit: limit, retention_enabled: active, report_parts: parts} = state;
    const current = () => ready && state?.mode === 'shared' && state.available && !state.pending &&
      state.folder === folder && state.workspace_token === token && state.retention_limit === limit &&
      state.retention_enabled === active && state.report_parts === parts;
    // Background sync keeps the focused button enabled. Never turn a queued
    // "enable" click into "disable" if another client changed the setting.
    if (automaticCheck) await automaticCheck;
    if (busy || !current()) return;
    busy = true;
    render();
    let error = '';
    try {
      if (!active && !await window.confirm('Включить автоочистку снимков в папке ' + folder + '?\n' +
          (parts ? 'Сохранятся последние ' + limit + ' снимка, исходный снимок v4 и снимок активации A/B. ' :
            'В папке будет храниться до ' + limit + ' последних снимков. Остальные снимки будут удалены. ') +
          'Перед включением обновите приложение на всех компьютерах, которые работают с этой папкой.')) return;
      if (!current()) return;
      await apply(await raw('shared_workspace_set_snapshot_retention', {workspaceToken: token, enabled: !active}));
    } catch (failure) {
      error = statusMessage(failure);
      try { await apply(await raw('shared_workspace_status')); } catch { /* Preserve the operation error. */ }
    } finally { busy = false; render(error); schedule(); }
  }

  function transferMessage(message) {
    const output=node('personalTransferResult');
    if(output&&output.textContent!==message)output.textContent=message;
  }

  // A status read cannot prove what happened to an individual write. Keep the
  // warning for this folder across filters, view changes and workspace tokens.
  const unresolvedTransfers=new Map();
  const transferFolder=()=>state?.mode==='shared'?state.folder:null;
  const unresolvedTransfer=()=>unresolvedTransfers.get(transferFolder());
  let checkedButton;

  function validTransferReceipt(receipt,selection){
    // TransferReceipt is exactly these three fields. An unexpected envelope
    // (including a pending/error flag) is not a positive acknowledgement.
    return receipt&&typeof receipt==='object'&&!Array.isArray(receipt)&&Object.keys(receipt).length===3&&
      receipt.imported===selection.selectedIds.length&&Number.isSafeInteger(receipt.revision)&&
      // Each inserted report advances storage_revision at least once.
      receipt.revision>=selection.targetRevision+receipt.imported&&
      typeof receipt.backupPath==='string'&&receipt.backupPath.trim()!=='';
  }

  function transferRefusal(error){
    // Only explicit pre-write failures from prepare_transfer_batch and the
    // revision checks. Never infer a rollback from a translated IPC error.
    const reason=typeof error==='string'?error:error?.message;
    if(reason==='Stale storage revision; refresh the selection.')return 'Данные изменились. Проверьте отчёты заново.';
    if(typeof reason!=='string')return '';
    if(reason.startsWith('Ничего не изменено. Отчёты для проверки:\n')||
       (reason.startsWith('Отчёт ')&&reason.endsWith(' слишком велик для выборочного переноса (16 МиБ).'))||
       (reason.startsWith('Некорректная структура отчёта ')&&reason.endsWith('.')))return statusMessage(reason);
    return [
      'Выберите от 1 до 25 отчётов за один перенос.',
      'Недопустимые или повторяющиеся идентификаторы отчётов.',
      'Некорректный тип или даты исходного отчёта.',
      'Размер переносимых отчётов слишком велик.',
      'Выбранные отчёты превышают 64 МиБ. Выберите меньше отчётов и повторите перенос.',
      'Базы источника и назначения должны различаться.',
      'База назначения изменилась во время создания резервной копии.',
      'База назначения изменилась или содержит конфликт. Повторите предпросмотр.',
      'Отчёт отсутствует в исходной базе. Повторите проверку.'
    ].includes(reason)?reason:'';
  }

  async function readTransferStatus(issue){
    let status;
    try{status=accepted(await raw('shared_workspace_status'));}
    catch{issue.readFailed=true;return;}
    issue.readFailed=false;
    try{await apply(status,true);}
    catch{issue.refreshFailed=true;}
  }

  // Never leave Enter on an action that has just changed to acknowledgement.
  function focusTransferWarning(issue){
    const output=node('personalTransferResult');
    if(issue===unresolvedTransfer()&&output?.getClientRects?.().length){
      output.tabIndex=-1;
      output.focus();
    }
  }

  async function markTransferChecked(event){
    const issue=unresolvedTransfer();
    if(!issue||busy||saveInProgress()||state.pending||event?.detail>1)return;
    if(issue.readFailed){
      focusTransferWarning(issue);
      busy=true;renderTransfer();
      try{await readTransferStatus(issue);}
      finally{busy=false;renderTransfer();}
      return;
    }
    if(!state.available)return;
    unresolvedTransfers.delete(transferFolder());
    clearTransferReview();
    renderTransfer();
    transferMessage('Сверка отмечена. Для нового переноса проверьте отчёты заново.');
    node('personalTransferPreview').focus?.();
  }

  function renderTransferCheck(panel,issue){
    if(!issue){
      if(checkedButton&&!checkedButton.hidden){checkedButton.hidden=true;transferMessage('');}
      return;
    }
    if(!checkedButton||checkedButton.isConnected===false){
      checkedButton=document.createElement('button');
      checkedButton.id='personalTransferChecked';
      checkedButton.type='button';
      checkedButton.className='button secondary';
      checkedButton.setAttribute('aria-describedby','personalTransferResult');
      checkedButton.addEventListener('click',markTransferChecked);
      panel.append(checkedButton);
    }
    checkedButton.hidden=false;
    checkedButton.disabled=busy||saveInProgress()||state.pending||(!state.available&&!issue.readFailed);
    checkedButton.textContent=issue.readFailed?'Проверить доступность базы':'Я сверил обе базы';
    const step=state.pending?'Дождитесь подтверждения публикации.':
      issue.readFailed?'Не удалось прочитать состояние базы. Проверьте доступность.':
      !state.available?'Дождитесь подключения к общей базе.':
      issue.refreshFailed?'Экран не обновился. Откройте «Базы данных» заново.':'Отметка о сверке не отправляет данные.';
    transferMessage('Результат переноса неизвестен. '+issue.direction+' · отчётов: '+issue.count+'. '+
      issue.warning+' Сверьте отчёты в обеих базах. '+step);
  }

  const transferFilterIds=['reportTransferDirection','reportTransferFrom','reportTransferTo'];
  const transferDirection=()=>node('reportTransferDirection')?.value==='toPersonal'?'toPersonal':'toShared';

  function clearTransferReview(){
    transfer=null;
    selectedTransferIds.clear();
  }

  function renderTransfer() {
    const panel=node('personalTransferPanel');
    if(!panel)return;
    const shared=state?.mode==='shared';
    panel.hidden=!shared;
    if(!shared){
      node('personalTransferPreview').disabled=true;
      return;
    }
    const issue=unresolvedTransfer();
    renderTransferCheck(panel,issue);
    const available=Boolean(!issue&&state.available&&!state.pending&&!busy&&!window.tauriOperations?.updating);
    const toPersonal=transferDirection()==='toPersonal';
    const previewButton=node('personalTransferPreview');
    previewButton.disabled=!available;
    previewButton.textContent=toPersonal?'Проверить общие отчёты':'Проверить личные отчёты';
    for(const id of transferFilterIds)if(node(id))node(id).disabled=!available;
    window.referenceDetail?.selectButtons?.('reportTransferDirection','transferDirectionButtons');
    const applyButton=node('personalTransferApply'),allButton=node('personalTransferSelectAll');
    const pager=node('personalTransferPager'),summary=node('personalTransferSummary');
    const list=node('personalTransferList');
    const page=transfer?.preview;
    const hasPage=Boolean(page);
    const pageChanged=renderedTransferPage!==page;
    allButton.hidden=!hasPage;
    applyButton.hidden=!hasPage;
    pager.hidden=!hasPage||page.totalReports<=page.pageSize;
    pager.inert=!available;
    if (pageChanged) {
      renderedTransferPage=page;
      if (pager.hidden) window.sqlRowScroll.reset(list);
      else window.sqlRowScroll.attach(list,{
        index:page.pageIndex,size:page.pageSize,count:page.rows.length,total:page.totalReports,
        controlsOnly:true,footer:pager,label:'Страницы отчётов для переноса',go:previewTransfer
      });
    }
    if(!hasPage){
      applyButton.disabled=true;
      summary.textContent='';
      if(pageChanged)list.replaceChildren?.();
      return;
    }
    const availableRows=page.rows.filter(row=>row.status==='ready');
    const remaining=transferBatchLimit-selectedTransferIds.size;
    const newRows=availableRows.filter(row=>!selectedTransferIds.has(row.id)).length;
    allButton.textContent=remaining>0&&newRows>remaining?'Выбрать новых на странице: '+remaining:
      transfer.period&&page.totalReports<=page.pageSize?'Выбрать новые за период':'Выбрать новые на странице';
    const summaryText=(toPersonal?'Общая база: ':'Личная база: ')+page.totalReports+' отчётов · новых на этой странице: '+
      availableRows.length+' · выбрано: '+selectedTransferIds.size+' из '+transferBatchLimit+' за один перенос.'+
      (page.organizationWarning?' '+page.organizationWarning:'');
    if(summary.textContent!==summaryText)summary.textContent=summaryText;
    applyButton.disabled=!available||!selectedTransferIds.size;
    allButton.disabled=!available||!newRows||remaining===0;
    if(!list?.replaceChildren||typeof document.createElement!=='function')return;
    // Selection and background sync update the current controls in place so
    // keyboard focus stays on the report until the preview page changes.
    if(pageChanged){
      list.replaceChildren(...page.rows.map(entry=>{
        const label=document.createElement('label');
        label.className='personal-transfer-row'+(entry.status!=='ready'?' personal-transfer-conflict':'');
        const cb=document.createElement('input');
        cb.type='checkbox';
        cb.addEventListener('change',()=>{
          if(cb.checked){if(selectedTransferIds.size>=transferBatchLimit){cb.checked=false;return;}selectedTransferIds.add(entry.id);}
          else selectedTransferIds.delete(entry.id);
          renderTransfer();
        });
        const text=document.createElement('span');
        text.textContent=[entry.reportType,entry.start===entry.end?entry.start:entry.start+' — '+entry.end,
          entry.sourceName||'Импортированный отчёт',
          entry.status==='composed_source'?'Составной отчёт A/B — перенос недоступен':
          entry.status==='composed_dependency'?'Зависит от составного отчёта A/B — перенос недоступен':
          entry.status==='composed_target'?'Период пересекается с составным днём A/B в базе назначения — перенос недоступен':
          entry.status==='conflict'?'Конфликт идентификатора или периода — перенос недоступен':
          entry.status==='organization_conflict'?'Подразделение отсутствует в '+(toPersonal?'личной':'общей')+' базе — перенос недоступен':
          entry.status==='duplicate'?'Уже есть в '+(toPersonal?'личной':'общей')+' базе — перенос не требуется':'Можно перенести'].join(' · ');
        label.title=entry.id;
        label.append(cb,text);
        return label;
      }));
    }
    for(const [index,entry] of page.rows.entries()){
      const cb=list.children[index].children[0];
      cb.checked=selectedTransferIds.has(entry.id);
      cb.disabled=!available||entry.status!=='ready'||(!cb.checked&&remaining===0);
    }
  }

  async function previewTransfer(pageIndex=0,resetSelection=false){
    if(busy||unresolvedTransfer()||state?.mode!=='shared'||!state.available||state.pending||
       window.tauriOperations?.updating||window.tauriOperations?.saves)return;
    const token=state.workspace_token;
    const direction=transferDirection();
    const from=node('reportTransferFrom')?.value||'',to=node('reportTransferTo')?.value||'';
    if((from||to)&&(!from||!to||from>to)){
      clearTransferReview();render();transferMessage('Укажите обе даты по порядку.');return;
    }
    const period=from?{from,to}:null;
    busy=true;render();transferMessage('');
    const readPage=async page=>{
      const preview=await raw('shared_workspace_transfer_preview',{workspaceToken:token,page,direction,period});
      if(token!==state?.workspace_token)throw Error('Общая база изменилась. Повторите проверку.');
      if(!preview||preview.pageIndex!==page||preview.pageSize!==50||
         !Number.isSafeInteger(preview.totalReports)||preview.totalReports<0||
         !Array.isArray(preview.rows)||preview.rows.length>preview.pageSize||!Number.isSafeInteger(preview.sourceRevision)||
         !Number.isSafeInteger(preview.targetRevision))throw Error('Список отчётов недостоверен.');
      return preview;
    };
    try{
      let preview=await readPage(pageIndex);
      if(pageIndex>0&&pageIndex*preview.pageSize>=preview.totalReports)preview=await readPage(0);
      const prior=transfer?.preview;
      if(resetSelection||!prior||transfer.direction!==direction||transfer.period?.from!==period?.from||transfer.period?.to!==period?.to||
         prior.sourceRevision!==preview.sourceRevision||prior.targetRevision!==preview.targetRevision)selectedTransferIds.clear();
      transfer={token,preview,direction,period};
    }catch(error){clearTransferReview();transferMessage(statusMessage(error));}
    finally{busy=false;render();schedule();}
  }

  async function applyTransfer(){
    if(busy||unresolvedTransfer()||!transfer||!selectedTransferIds.size||
       state?.mode!=='shared'||!state.available||state.pending)return;
    const review=transfer;
    const {token,preview,direction}=review;
    const toPersonal=direction==='toPersonal';
    const target=toPersonal?'личную':'общую',backupTarget=toPersonal?'личной':'общей',source=toPersonal?'Общая':'Личная';
    if(token!==state.workspace_token){transferMessage('Общая база изменилась. Повторите проверку.');return;}
    const ids=[...selectedTransferIds];
    if(ids.length>transferBatchLimit){transferMessage('За один перенос можно выбрать не более '+transferBatchLimit+' отчётов.');return;}
    // Entries selected on earlier pages were marked ready; Rust rechecks
    // every ID and both revisions before writing.
    busy=true;render();transferMessage('');
    const folder=transferFolder();
    let dispatched=false;
    try{
      const checked=await raw('shared_workspace_transfer_preview',{
        workspaceToken:token,page:preview.pageIndex,direction,period:review.period,
        selection:{sourceRevision:preview.sourceRevision,targetRevision:preview.targetRevision,selectedIds:ids}
      });
      if(review!==transfer||token!==state?.workspace_token||state.pending||!state.available||
         window.tauriOperations?.updating||window.tauriOperations?.saves||
         checked?.sourceRevision!==preview.sourceRevision||checked?.targetRevision!==preview.targetRevision){
        throw Error('Одна из баз изменилась. Повторите проверку.');
      }
      if(!await window.confirm('Добавить '+ids.length+' отчётов в '+target+' базу? '+source+' база сохранится. Перед переносом будет сохранена проверенная копия '+backupTarget+' базы.'))return;
      if(review!==transfer||token!==state?.workspace_token||state.pending||!state.available||
         window.tauriOperations?.updating||window.tauriOperations?.saves)return;
      const selection={workspaceToken:token,sourceRevision:preview.sourceRevision,
        targetRevision:preview.targetRevision,selectedIds:ids,direction};
      dispatched=true;
      const receipt=await raw('shared_workspace_transfer_apply',selection);
      if(!validTransferReceipt(receipt,selection))throw Error('Недостоверная квитанция переноса.');
      clearTransferReview();
      // Publication is already confirmed by Rust at this point. A failed UI
      // refresh must never be presented as a failed transfer or invite retries.
      let refreshError='';
      try{if(!toPersonal)await apply(await raw('shared_workspace_status'),true);}
      catch{refreshError=' Не удалось обновить экран. Откройте «Базы данных» повторно.';}
      transferMessage('Перенесено отчётов: '+receipt.imported+
        '. Резервная копия '+backupTarget+' базы: '+receipt.backupPath+
        '. '+source+' база сохранена без изменений.'+refreshError);
    }catch(error){
      if(!dispatched){
        transferMessage(statusMessage(error)+' Измените выбор или заново проверьте отчёты.');
        return;
      }
      clearTransferReview();
      const refusal=transferRefusal(error);
      if(refusal){transferMessage(refusal);return;}
      const issue={direction:toPersonal?'Из общей в личную':'Из личной в общую',count:ids.length,
        warning:toPersonal?'Не повторяйте перенос до проверки личной базы.':
          'Не повторяйте перенос до проверки состояния публикации общей базы.',readFailed:false};
      unresolvedTransfers.set(folder,issue);
      renderTransfer();
      await readTransferStatus(issue);
      if(document.activeElement===document.body)focusTransferWarning(issue);
    }finally{busy=false;render();schedule();}
  }

  function bindDatabaseFolder(id, shared) {
    const button = node(id);
    button.addEventListener('click', async () => {
      if (button.hidden || button.disabled) return;
      button.disabled = true;
      try {
        await raw('open_database_folder', {shared, workspaceToken: state?.workspace_token});
      } catch (error) {
        window.unifiedUI.notice('Не удалось открыть папку базы. ' + statusMessage(error), true);
      } finally {
        button.disabled = false;
      }
    });
  }

  async function init() {
    if (ready) return;
    ready = true;
    node('sharedWorkspaceShortcut').addEventListener('click', event =>
      window.referenceDesktop.openPanel('databases', event.currentTarget));
    node('sharedWorkspaceDisconnect').addEventListener('click', disconnect);
    node('sharedWorkspaceConnect').addEventListener('click', connect);
    bindDatabaseFolder('personalDatabasePath', false);
    bindDatabaseFolder('sharedDatabasePath', true);
    node('sharedWorkspaceDiscard').addEventListener('click', discard);
    node('sharedWorkspaceReset')?.addEventListener('click', resetShared);
    node('sharedWorkspaceActivateParts')?.addEventListener('click', activateParts);
    node('sharedWorkspaceReturnToV4')?.addEventListener('click', returnSharedToV4);
    node('sharedSnapshotRetention')?.addEventListener('click', changeSnapshotRetention);
    node('sharedWorkspaceRetry').addEventListener('click', () => check(true));
    node('personalTransferPreview')?.addEventListener('click',()=>previewTransfer(0,true));
    for(const id of transferFilterIds)node(id)?.addEventListener('change',()=>{
      clearTransferReview();transferMessage('');renderTransfer();
    });
    node('personalTransferSelectAll')?.addEventListener('click',()=>{
      for(const row of transfer?.preview.rows||[])if(row.status==='ready'&&selectedTransferIds.size<transferBatchLimit)selectedTransferIds.add(row.id);
      renderTransfer();
    });
    node('personalTransferApply')?.addEventListener('click',applyTransfer);
    window.addEventListener('pagehide', () => { ready = false; clearTimeout(timer); }, {once:true});
    window.unifiedUI?.onView?.('storage', renderPartsSettings);
    window.unifiedUI?.onSnapshot?.(() => {
      if (state?.diagnostic_personal_excel === true) return renderPartsSettings();
    });
    try {
      await initial();
      window.nativeFolderAutoImport?.setPartsMode?.(Boolean(state.auto_import_blocked || state.report_parts));
      render();
      void renderPartsSettings();
    }
    catch (failure) { render(statusMessage(failure)); }
    schedule();
  }
  window.sharedWorkspace = Object.freeze({invoke, init, afterManualImport, get state() { return state; }, get busy() { return busy; }});
})();
