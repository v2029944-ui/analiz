/* The native storage layer verifies SQLite files and activates a staged restore on restart. */
(function () {
  'use strict';
  let initialized = false;
  function init() {
    if (initialized) return;
    initialized = true;
    const ui = window.unifiedUI, api = ui.api, byId = ui.$;
    let review = null, saved = null, pending = null, busy = false, sequence = 0, launchMessage = '';
    let switchStatus = null;
    const workspace = () => window.sharedWorkspace?.state;
    const personal = () => workspace()?.mode === 'personal';
    const partsOnly = () => workspace()?.parts_only === true;
    const diagnosticSwitch = () => personal() && !partsOnly() && workspace()?.diagnostic_personal_switch === true;
    const ordinarySwitch = () => personal() && !partsOnly() && workspace()?.personal_switch_available === true;
    const restoreParts = () => partsOnly() && personal() && workspace()?.parts_restore_available === true;
    const previewOnly = () => (partsOnly() && !restoreParts()) || (ordinarySwitch() && workspace()?.personal_excel === true);
    const partsReminder = 'Для восстановления закройте и снова запустите приложение. До перезапуска запись заблокирована. Предыдущая база сохранится отдельно.';
    const canSwitch = () => diagnosticSwitch() || ordinarySwitch();
    const scheduleToggle = byId('scheduledBackupEnabled');
    const hasSchedule = typeof api.nativeScheduledBackup === 'function';
    let scheduleToken, scheduleState = null, scheduleBusy = false, scheduleError = '';
    const current = () => ({
      token: workspace()?.workspace_token, revision: ui.revision, generation: ui.generation
    });
    function same(context) {
      return context && context.token === workspace()?.workspace_token &&
        context.revision === ui.revision && context.generation === ui.generation &&
        Number.isSafeInteger(context.revision) && workspace()?.available && !workspace()?.pending;
    }
    function requireCurrent(context) {
      if (!same(context)) throw Error('Выбранная база или её данные изменились. Повторите проверку.');
    }
    function status(id, message) {
      byId(id).textContent = message;
      if (id === 'databaseBackupStatus') byId(id).hidden = !message;
    }
    function renderSchedule() {
      if (!hasSchedule) return;
      const out = byId('scheduledBackupStatus');
      byId('scheduledBackupControl').hidden = false;
      out.hidden = false;
      if (!scheduleBusy || !scheduleState) scheduleToggle.checked = scheduleState?.enabled === true;
      scheduleToggle.disabled = scheduleBusy || !scheduleState || !same(current());
      const stamp = scheduleState?.lastSuccess;
      const last = Number.isSafeInteger(stamp)
        ? 'Последняя успешная копия — ' + new Date(stamp).toLocaleString('ru-RU') + '. Файл: ' + scheduleState.lastPath
        : '';
      const mode = !scheduleState ? 'Проверка автокопирования.' : !scheduleState.enabled
        ? 'Автокопирование выключено.' : last ? '' : 'Включено · первая копия ещё не создана.';
      const details = 'Приложение хранит семь последних ежедневных копий этой базы. Копирование выполняется, пока приложение открыто и база выбрана.';
      const error = scheduleError || scheduleState?.error;
      const message = [mode, last, details, error ? 'Не удалось выполнить резервное копирование. ' + error : ''].filter(Boolean).join(' ');
      if (out.textContent !== message) out.textContent = message;
    }
    async function updateSchedule(choice = null) {
      if (typeof api.nativeScheduledBackup !== 'function') return;
      const context = current(), token = context.token;
      if (scheduleToken !== token) {
        scheduleToken = token;
        scheduleState = null;
        scheduleError = '';
      }
      if (scheduleBusy || !same(context)) { renderSchedule(); return; }
      scheduleBusy = true;
      renderSchedule();
      try {
        const result = await api.nativeScheduledBackup(choice);
        if (token !== workspace()?.workspace_token) return;
        scheduleState = result;
        scheduleError = '';
      } catch (error) {
        if (token === workspace()?.workspace_token) scheduleError = error?.message || String(error);
      } finally {
        scheduleBusy = false;
        if (token !== workspace()?.workspace_token) void updateSchedule();
        else renderSchedule();
      }
    }
    const restoreDialog = byId('databaseRestoreDialog');
    let restoreStep = null;
    const plural = new Intl.PluralRules('ru');
    const reportCount = count => count + ' ' + ({one:'отчёт',few:'отчёта',many:'отчётов'}[plural.select(count)] || 'отчёта');
    function showRestoreStep(step) {
      restoreStep = step;
      byId('databaseRestoreError').hidden = true;
      byId('databaseRestoreHeading').textContent = {
        preview: 'Копия проверена', confirm: 'Заменить личную базу?', complete: 'Восстановление запланировано'
      }[step];
      byId('databaseRestoreIntro').textContent = {
        preview: partsOnly() ? 'Данные личной базы сохранены без изменений.' : 'Файл для восстановления личной базы',
        confirm: 'Восстановление начнётся при следующем запуске.',
        complete: restoreParts() ? 'Запись приостановлена до перезапуска или отмены восстановления.' : 'Проверенная копия подготовлена к восстановлению.'
      }[step];
      byId('databaseRestorePreview').hidden = step !== 'preview';
      byId('databaseRestoreConfirm').hidden = step !== 'confirm';
      byId('databaseRestoreComplete').hidden = step !== 'complete';
      byId('databaseRestoreDismiss').textContent = step === 'confirm' ? 'Назад' : partsOnly() ? 'Закрыть' : 'Отмена';
      byId('databaseRestoreDismiss').hidden = step === 'complete';
      byId('databaseRestoreDone').hidden = step !== 'complete';
      if (step !== 'complete') {
        byId('databaseRestoreFile').textContent = review.source;
        byId('databaseRestoreCounts').textContent = 'Сейчас в базе: ' + reportCount(review.before) + '. В проверенной копии: ' + review.after + '.';
        byId('databaseRestoreDifference').textContent = 'Сейчас: ' + reportCount(review.before) + '. В копии: ' + reportCount(review.after) + '.';
      }
      render();
      if (!restoreDialog.open) restoreDialog.showModal();
      byId(step === 'complete' ? 'databaseRestoreDone' : 'databaseRestoreDismiss').focus();
    }
    byId('databaseRestoreReviewed').addEventListener('click', () => {
      if (!busy && personal() && same(review) && pending === false) showRestoreStep('preview');
    });
    byId('databaseRestoreNext').addEventListener('click', () => {
      if (!busy && !previewOnly() && same(review) && pending === false) showRestoreStep('confirm');
    });
    byId('databaseRestoreDismiss').addEventListener('click', () => {
      if (busy) return;
      if (restoreStep === 'confirm' && same(review)) showRestoreStep('preview');
      else restoreDialog.close();
    });
    byId('databaseRestoreDone').addEventListener('click', () => restoreDialog.close());
    restoreDialog.addEventListener('cancel', event => { if (busy) event.preventDefault(); });
    restoreDialog.addEventListener('close', () => {
      restoreStep = null;
      render();
      const next = pending ? byId('cancelDatabaseRestore') : byId('importBackup');
      if (!next.disabled && next.getClientRects().length) next.focus({preventScroll:true});
    });
    function render() {
      const ready = same(current()), local = personal();
      byId('exportBackup').textContent = workspace()?.mode === 'shared' ? 'Сохранить копию общей базы' : 'Сохранить копию личной базы';
      byId('exportBackup').disabled = busy || !ready;
      byId('openBackupFolder').hidden = !saved;
      byId('openBackupFolder').disabled = busy || !ready;
      byId('importBackup').disabled = busy || !ready || !local || pending !== false;
      byId('databaseRestoreReviewed').hidden = !local || !same(review) || pending !== false;
      if (partsOnly()) {
        byId('databaseRestoreTitle').textContent = restoreParts() ? 'Восстановление личной базы A/B' : 'Проверка копии A/B';
        byId('databaseRestoreHelp').textContent = restoreParts()
          ? 'Проверьте копию A/B и сравните число отчётов. После подтверждения приложение сохранит страховочную копию и заменит базу при следующем запуске.'
          : 'Проверьте файл .sqlite3 и сравните число отчётов. Для восстановления нужна личная база с поддержкой A/B.';
        byId('databaseRestoreReviewed').textContent = 'Посмотреть результат проверки';
        byId('databaseRestoreContents').hidden = !restoreParts();
      }
      byId('databaseRestoreNext').hidden = previewOnly() || restoreStep !== 'preview';
      byId('scheduleDatabaseRestore').hidden = previewOnly() || restoreStep !== 'confirm' || !local || !same(review) || pending !== false;
      byId('scheduleDatabaseRestore').disabled = busy || !ready;
      const prepare = byId('preparePersonalSwitch');
      prepare.hidden = !canSwitch() || ![4, 6].includes(switchStatus?.schema) || pending !== false;
      prepare.textContent = prepare.hidden ? '' : switchStatus.schema === 4
        ? 'Проверить копию и перейти на v6…' : 'Проверить копию и вернуться к v4…';
      prepare.disabled = busy || !ready;
      const reopen = byId('reopenPersonalV6');
      reopen.hidden = !ordinarySwitch() || switchStatus?.schema !== 4 || pending !== false;
      reopen.disabled = busy || !ready;
      const activationUnavailable = byId('personalPartsActivationUnavailable');
      activationUnavailable.hidden = !local || !ready || partsOnly() || canSwitch() || pending !== false;
      activationUnavailable.textContent = activationUnavailable.hidden ? '' : workspace().personal_excel
        ? 'Штатный возврат к v4 пока недоступен. Сохраните отдельную копию личной базы с отчётами A/B.'
        : 'Включение A/B недоступно в этой сборке. После включения папочный автоимпорт будет недоступен, а его правила сохранятся.';
      const v2 = switchStatus?.pendingVersion === 2;
      const cancel = byId('cancelDatabaseRestore');
      cancel.hidden = !local || pending !== true || (v2 && switchStatus.canCancel !== true);
      cancel.textContent = v2 ? 'Отменить переключение базы' : 'Отменить запланированное восстановление';
      cancel.disabled = busy || !ready;
    }
    function bind(id, action) {
      byId(id).addEventListener('click', async () => {
        if (busy || byId(id).hidden || byId(id).disabled) return;
        const context = current();
        if (!same(context)) return;
        busy = true;
        if (id === 'scheduleDatabaseRestore') byId('databaseRestoreError').hidden = true;
        render();
        try { await action(context); }
        catch (error) {
          const message = window.analizUserError ? window.analizUserError(error) : error?.message || String(error);
          ui.notice(message, true);
          if (id === 'scheduleDatabaseRestore' && restoreDialog.open) {
            byId('databaseRestoreError').textContent = message;
            byId('databaseRestoreError').hidden = false;
          }
          if (same(context) && id === 'importBackup' && !review) status('databaseRestoreStatus', message);
          if (same(context) && (id === 'preparePersonalSwitch' || id === 'reopenPersonalV6' ||
              (id === 'cancelDatabaseRestore' && switchStatus?.pendingVersion === 2)))
            status('databaseRestoreStatus', message);
        } finally { busy = false; render(); }
      });
    }
    bind('exportBackup', async context => {
      const isLocal = personal();
      const destination = await api.chooseSqliteBackupPath(isLocal ? 'analiz-personal.sqlite3' : 'analiz-shared.sqlite3');
      if (!destination) return;
      requireCurrent(context);
      await api.nativeBackupSqlite(destination);
      requireCurrent(context);
      saved = destination;
      status('databaseBackupStatus', (isLocal ? 'Проверенная копия личной базы' : 'Проверенная копия общей базы') + ' сохранена в ' + destination);
    });
    bind('openBackupFolder', async () => { if (saved) await api.nativeOpenBackupFolder(saved); });
    bind('importBackup', async context => {
      if (!personal() || pending !== false) return;
      const source = await api.chooseRestoreBackupPath();
      if (!source) return;
      requireCurrent(context);
      review = null;
      status('databaseRestoreStatus', 'Проверка файла…');
      const result = await api.nativeRestorePreview(source);
      requireCurrent(context);
      if (!/^[a-f0-9]{64}$/i.test(result?.verification) || !Number.isSafeInteger(result.reportCount) ||
          result.reportCount < 0 || !Number.isSafeInteger(ui.snapshot?.reports)) throw Error('Не удалось проверить копию.');
      review = {...context, source, verification: result.verification, before: ui.snapshot.reports, after: result.reportCount};
      status('databaseRestoreStatus', 'Копия проверена. Сейчас отчётов в личной базе: ' + review.before +
        (partsOnly() ? '. В копии: ' : '. После восстановления: ') + review.after + '. Файл: ' + source +
        (previewOnly() && !partsOnly() ? '. Для замены личной базы из резервной копии сначала вернитесь к v4.' : ''));
      if (byId('importBackup').getClientRects().length) showRestoreStep('preview');
    });
    bind('scheduleDatabaseRestore', async context => {
      const selected = review;
      if (!personal() || previewOnly() || pending !== false || !same(selected)) return;
      if (!await window.confirm('Заменить личную базу при следующем запуске? Сейчас отчётов: ' +
        selected.before + '. В проверенной копии: ' + selected.after + '. Группы, справочник и настройки также будут взяты из копии.')) return;
      requireCurrent(context);
      const result = await api.nativeRestoreSchedule(selected.source, selected.verification, context.revision);
      requireCurrent(context);
      if (result?.restartRequired !== true) throw Error('Приложению не удалось подтвердить подготовку восстановления.');
      review = null;
      pending = true;
      if (restoreParts()) await window.nativeFolderAutoImport?.pauseParts?.();
      showRestoreStep('complete');
      status('databaseRestoreStatus', restoreParts() ? partsReminder : 'Восстановление запланировано. Закройте приложение и запустите снова. Изменения, внесённые до перезапуска, останутся в страховочной копии.');
    });
    async function readPending(context, action = 'status', archive = null) {
      if (!canSwitch()) return api.nativeRestorePending();
      const switchSettings = diagnosticSwitch() ? api.smokePersonalSwitchSettings : api.nativePersonalSwitchSettings;
      const result = await switchSettings({
        workspaceToken: context.token, revision: context.revision, action, ...(archive ? {archive} : {})
      });
      if (!Number.isSafeInteger(result?.schema) || ![null, 1, 2].includes(result.pendingVersion) ||
          (result.pendingVersion === 2 && ![4, 5, 6].includes(result.targetSchema))) {
        throw Error('Не удалось проверить состояние переключения.');
      }
      return result;
    }
    function acceptPending(result) {
      switchStatus = typeof result === 'object' ? result : null;
      pending = switchStatus ? switchStatus.pendingVersion !== null : result === true;
    }
    const switchReminder = () => 'Личная база v' + switchStatus.targetSchema +
      ' будет открыта после перезапуска. Проверенные копии сохранены.';
    bind('preparePersonalSwitch', async context => {
      if (!canSwitch() || pending !== false) return;
      review = null;
      status('databaseRestoreStatus', 'Проверка копий личной базы…');
      try {
        let result = await readPending(context, 'prepare');
        requireCurrent(context);
        if (result.archiveChoiceRequired === true) {
          status('databaseRestoreStatus', 'Найдено несколько копий v4. Выберите нужную копию этого профиля.');
          const archive = await api.chooseRestoreBackupPath();
          requireCurrent(context);
          if (!archive) {
            status('databaseRestoreStatus', 'Копия не выбрана. Личная база сохранена.');
            return;
          }
          result = await readPending(context, 'prepare', archive);
          requireCurrent(context);
        }
        acceptPending(result);
        status('databaseRestoreStatus', pending ? switchReminder() : 'Переключение не подтверждено. Личная база сохранена.');
      } catch (error) {
        if (same(context)) await refresh();
        throw error;
      }
    });
    bind('reopenPersonalV6', async context => {
      if (!ordinarySwitch() || switchStatus?.schema !== 4 || pending !== false) return;
      const database = workspace().personal_database_path;
      const folder = typeof database === 'string' ? database.replace(/[\\/][^\\/]+$/, '') : undefined;
      const archive = await api.chooseRestoreBackupPath({
        title: 'Выбрать сохранённую v6 этой личной базы',
        defaultPath: folder === database ? undefined : folder
      });
      if (!archive) return;
      requireCurrent(context);
      review = null;
      status('databaseRestoreStatus', 'Проверка сохранённой личной v6…');
      try {
        const result = await readPending(context, 'restore_v6', archive);
        requireCurrent(context);
        acceptPending(result);
        status('databaseRestoreStatus', pending ? switchReminder() : 'Открытие архива не подтверждено. Личная база сохранена.');
      } catch (error) {
        if (same(context)) await refresh();
        throw error;
      }
    });
    bind('cancelDatabaseRestore', async context => {
      if (!personal() || pending !== true) return;
      if (switchStatus?.pendingVersion === 2) {
        if (!canSwitch() || switchStatus.canCancel !== true) return;
        const result = await readPending(context, 'cancel');
        requireCurrent(context);
        acceptPending(result);
        if (pending) throw Error('Переключение всё ещё ожидает перезапуска.');
        status('databaseRestoreStatus', 'Переключение отменено. Личная база и проверенные копии сохранены.');
        return;
      }
      const cancelled = await api.nativeRestoreCancel();
      requireCurrent(context);
      pending = false;
      status('databaseRestoreStatus', cancelled ? 'Восстановление отменено. Личная база сохранена.' : 'Запланированного восстановления нет.');
    });
    let lastToken;
    async function refresh() {
      const id = ++sequence, context = current();
      if (restoreDialog.open) restoreDialog.close();
      if (scheduleToken !== context.token || !scheduleState) void updateSchedule();
      else renderSchedule();
      if (context.token !== lastToken) {
        lastToken = context.token;
        saved = null;
        status('databaseBackupStatus', '');
      }
      review = null;
      switchStatus = null;
      pending = null;
      status('databaseRestoreStatus', personal() ? launchMessage :
        partsOnly() ? 'Для проверки копии перейдите в личную базу.' : 'Для восстановления перейдите в личную базу.');
      render();
      if (!same(context) || !personal()) return;
      try {
        const [scheduled, launch] = await Promise.all([readPending(context), api.nativeRestoreLaunchInfo()]);
        if (id !== sequence || !same(context)) return;
        acceptPending(scheduled);
        launchMessage = launch?.message || '';
        const reminder = restoreParts() ? partsReminder : switchStatus?.pendingVersion === 2 ? switchReminder() :
          'Восстановление ожидает перезапуска приложения. Изменения, внесённые до перезапуска, останутся в страховочной копии.';
        status('databaseRestoreStatus', pending ? (launch?.restored === false ? launchMessage + ' ' : '') + reminder : launchMessage);
      } catch (error) {
        if (id === sequence && same(context)) status('databaseRestoreStatus', 'Не удалось проверить состояние восстановления. ' + (error?.message || String(error)));
      }
      render();
    }
    ui.onSnapshot(refresh);
    if (scheduleToggle) scheduleToggle.addEventListener('change', () => updateSchedule(scheduleToggle.checked));
    if (hasSchedule) window.setInterval?.(() => {
      if (scheduleState?.enabled || !scheduleState) void updateSchedule();
    }, 60_000);
    render();
    renderSchedule();
  }
  window.databaseBackups = Object.freeze({init});
})();
