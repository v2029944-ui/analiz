/* Navigation between the report screens and desktop SQL tools. */
(function () {
  'use strict';
  const byId = id => document.getElementById(id);
  const sections = {
    chartPanel: 'Динамика', structurePanel: 'Состав работ', comparison: 'Сравнение',
    usualPanel: 'Отклонения', regularityPanel: 'Частота',
    overviewPanel: 'Итоги и рейтинги', changes: 'Соседние периоды',
    upload: 'Отчёты', groups: 'Группы работ', databases: 'Базы данных', storage: 'Настройки'
  };
  const management = ['upload', 'groups', 'databases', 'storage'];
  // Keep the legacy route keys for transitions, but do not duplicate the
  // main summary and adjacent-history tools among the five detail tabs.
  const analyticsTabs = ['chartPanel','structurePanel','comparison','usualPanel','regularityPanel'];
  let active = 's1', panel = '', analyticsTab = 'chartPanel', panelOpener = null, dialogOpener = null;
  let panelChange = 0, deferDetails = false;
  let returnPanel = null, settingsReturn = null;
  let navigation;
  const screens = {s1: 'Сводка', s2: 'Анализ изменений'};

  function initNavigation(model) {
    const root = byId('refRoot'), rail = byId('desktopNavigation');
    const analytics = byId('analyticsTabs'), manage = byId('managementTabs');
    const tools = byId('toolsPage'), header = byId('toolsHeader');
    const links = Array.from(root.querySelectorAll('button.workspace-link[data-page]'), button => {
      const key = button.dataset.page, label = screens[key] || sections[key];
      button.title = label;
      if (!button.hasAttribute('aria-label')) button.setAttribute('aria-label', label);
      button.addEventListener('click', () => model.select(key, button));
      return {key, button, label};
    });
    let compact = false, reading = false, view;
    function fallback() {
      const labels = [];
      root.setAttribute('data-basic-navigation', '');
      for (const {button, label} of links) {
        if (button.querySelector('.navigation-label')) continue;
        const span = document.createElement('span');
        span.className = 'navigation-label';
        span.textContent = label;
        button.prepend(span);
        labels.push(span);
      }
      return () => {
        for (const label of labels) label.remove();
        root.removeAttribute('data-basic-navigation');
      };
    }
    function present() {
      const current = management.includes(panel) || reading ? panel :
        window.reportPicker.active || window.managedReports?.active ? active : null;
      for (const {button, key} of links) {
        if (key === current) button.setAttribute('aria-current', 'page');
        else button.removeAttribute('aria-current');
        if (button.hasAttribute('data-section')) button.setAttribute('aria-pressed', String(key === panel));
      }
      view?.update(active, panel, compact, reading);
    }
    const inline = () => active === 's1' && analyticsTabs.includes(panel);
    function readPosition() {
      const detail = inline() && window.scrollY > 0 && rail.getClientRects().length > 0 &&
        tools.getBoundingClientRect().top < window.innerHeight / 2;
      if (reading !== detail) {
        reading = detail;
        present();
      }
    }
    function move(group, target) {
      if (group.parentElement === target) return;
      if (target === header) header.prepend(group);
      else target.append(group);
    }
    function arrange() {
      const wide = rail.getClientRects().length > 0;
      const managementOpen = management.includes(panel);
      const focus = document.activeElement;
      analytics.hidden = !wide && !inline();
      analytics.classList.toggle('tool-tabs', !analytics.hidden);
      manage.classList.toggle('tool-tabs', wide || managementOpen);
      move(analytics, wide ? byId('railAnalytics') : header);
      move(manage, wide ? byId('railManagement') : managementOpen ? header : byId('headerTools'));
      if (focus instanceof HTMLElement && (manage.contains(focus) || analytics.contains(focus))) {
        const target = rail.querySelector('[aria-current="page"]') || byId('refSettings');
        (focus.getClientRects().length ? focus : target).focus({preventScroll:true});
      }
      readPosition();
    }
    function toggle() {
      compact = !compact;
      present();
    }
    if (window.analizWorkspace) {
      try {
        view = window.analizWorkspace.mount({...model, links, toggle, fallback}, active, panel);
      } catch (error) {
        console.error('Ошибка при подключении навигации', error);
        fallback();
      }
    } else fallback();
    new ResizeObserver(arrange).observe(rail);
    new ResizeObserver(readPosition).observe(byId('s1'));
    window.addEventListener('scroll', readPosition, {passive:true});
    window.addEventListener('resize', readPosition);
    arrange();
    return {
      update() {
        if (!inline()) reading = false;
        present();
        arrange();
      }
    };
  }
  function appearanceChoices(id, title, captions) {
    const select = byId(id), field = document.createElement('fieldset');
    const legend = document.createElement('legend');
    const choices = document.createElement('div');
    legend.textContent = title;
    field.className = 'appearance-choices';
    choices.className = 'appearance-choice-buttons';
    field.append(legend, choices);
    const inputs = [];
    for (const option of select.options) {
      const label = document.createElement('label'), input = document.createElement('input');
      input.type = 'radio';
      input.name = id + 'Choice';
      input.value = option.value;
      const caption = document.createElement('span');
      caption.textContent = captions[option.value] || option.textContent;
      input.addEventListener('change', () => {
        select.value = input.value;
        select.dispatchEvent(new Event('change', {bubbles:true}));
      });
      label.append(input, caption);
      choices.append(label);
      inputs.push(input);
    }
    const original = select.closest('label');
    original.hidden = true;
    original.after(field);
    return () => { for (const input of inputs) input.checked = input.value === select.value; };
  }

  function dialog(title, anchor) {
    const sheet = byId('sheet'), body = byId('dialogBody');
    const heading = document.createElement('h2');
    heading.id = 'refDialogTitle';
    heading.textContent = title;
    body.replaceChildren(heading);
    sheet.querySelector('form .filter-apply')?.remove();
    sheet.setAttribute('aria-labelledby', heading.id);
    if (!sheet.open) {
      dialogOpener = anchor || document.activeElement;
      sheet.showModal();
    }
    return body;
  }

  function setDialogApply(action) {
    action.classList.add('filter-apply');
    byId('sheet').querySelector('form').append(action);
  }

  function disclosures() {
    const inline = active === 's1' && analyticsTabs.includes(panel);
    byId('reportDetails').hidden = !deferDetails || Boolean(panel);
    byId('refRoot').toggleAttribute('data-summary-analytics', inline);
    byId('refRoot').toggleAttribute('data-tools-open', Boolean(panel) && !inline);
    byId('refRoot').toggleAttribute('data-management-open', management.includes(panel));
    byId('refSettings').setAttribute('aria-expanded', String(panel === 'storage'));
    navigation?.update();
  }

  function restoreScroll(y) {
    const change = panelChange;
    requestAnimationFrame(() => requestAnimationFrame(() => {
      if (change === panelChange) window.scrollTo(0, y);
    }));
  }

  function closePanel(restoreFocus = true) {
    window.unifiedReports?.closeReportRows?.(false);
    if (settingsReturn) {
      const previous = settingsReturn;
      settingsReturn = null;
      delete byId('refRoot').dataset.settingsPage;
      if (restoreFocus) {
        if (previous.panel) openPanel(previous.panel, null, false);
        else closePanel(false);
        returnPanel = previous.returnPanel;
        panelOpener = previous.panelOpener;
        if (previous.opener?.isConnected) previous.opener.focus({preventScroll:true});
        restoreScroll(previous.scrollY);
        return;
      }
    }
    if (!panel) return;
    if (restoreFocus && returnPanel) {
      const previous = returnPanel;
      returnPanel = null;
      openPanel(previous.key);
      if (previous.opener.isConnected) previous.opener.focus({preventScroll:true});
      restoreScroll(previous.scrollY);
      return;
    }
    returnPanel = null;
    window.referenceDetail.hide();
    ++panelChange;
    panel = '';
    byId('toolsPage').hidden = true;
    byId('toolsPage').style.removeProperty('min-block-size');
    delete byId('refNative').dataset.panel;
    disclosures();
    if (restoreFocus && window.reportPicker.active && !deferDetails && active === 's1') openPanel(analyticsTab, null, false);
    if (restoreFocus && panelOpener?.isConnected) panelOpener.focus({preventScroll: true});
  }

  function openPanel(key, opener, moveFocus = true) {
    if (!Object.hasOwn(sections, key)) return;
    if (!management.includes(key) && !window.reportPicker.active) return window.reportPicker.show();
    if (window.managedReports?.active) window.managedReports.leave();
    if(panel==='upload')window.unifiedReports?.closeReportRows?.(false);
    const tools = byId('toolsPage'), nav = byId('analyticsTabs');
    ++panelChange;
    if (byId('sheet').open) byId('sheet').close();
    const openingSettings = key === 'storage' && !settingsReturn;
    if (openingSettings) {
      settingsReturn = {panel, returnPanel, panelOpener, opener:opener || byId('refSettings'), scrollY:window.scrollY};
      byId('refRoot').dataset.settingsPage = 'true';
      returnPanel = null;
    } else if (opener && !settingsReturn) {
      returnPanel = panel && tools.contains(opener) ? {key: panel, opener, scrollY: window.scrollY} : null;
      if (!returnPanel) panelOpener = opener;
      if (!window.referenceFilters.atSide()) window.referenceFilters.closeFilters();
    }
    panel = key;
    if (analyticsTabs.includes(key)) {
      analyticsTab = key;
      deferDetails = false;
    }
    const back = byId('backBtn');
    back.hidden = analyticsTabs.includes(key);
    const choosing = !window.reportPicker.active && !window.managedReports?.active && !returnPanel && !settingsReturn?.panel;
    const returnTitle = settingsReturn && (sections[settingsReturn.panel] || (active === 's1' ? 'Сводка' : 'Анализ изменений'));
    back.textContent = key === 'changes' ? '← К анализу изменений' :
      settingsReturn?.panel && analyticsTabs.includes(settingsReturn.panel) ? '← К анализу' :
      returnPanel || settingsReturn?.panel ? 'Назад' : choosing ? 'К выбору отчёта' :
        active === 's1' ? 'К сводке' : 'К анализу изменений';
    if (choosing) back.setAttribute('aria-label','Вернуться к выбору отчёта');
    else if (returnTitle) back.setAttribute('aria-label', 'Вернуться в раздел «' + returnTitle + '»');
    else back.removeAttribute('aria-label');
    tools.hidden = false;
    byId('refNative').dataset.panel = key;
    const manage = management.includes(key);
    tools.dataset.kind = manage ? 'management' : 'analytics';
    const title = byId('toolsTitle');
    const inline = active === 's1' && analyticsTabs.includes(key);
    if (manage || analyticsTabs.includes(key)) {
      title.setAttribute('role', 'heading');
      title.setAttribute('aria-level', inline ? '2' : '1');
    } else {
      title.removeAttribute('role');
      title.removeAttribute('aria-level');
    }
    title.textContent = inline ? 'Подробная аналитика' :
      manage ? sections[key] :
      key === 'changes' ? 'История соседних периодов' :
      key === 'overviewPanel' ? 'Сводка' :
      byId(key)?.querySelector('h2')?.textContent || sections[key];
    window.unifiedUI.activate(manage || key === 'changes' ? key : 'dashboard');
    window.referenceDetail.show(key);
    if (!manage) window.referenceFilters.syncDetails();
    disclosures();
    const focus = (opener || openingSettings || manage) ? title : (nav.querySelector('[data-section="' + key + '"]') || title);
    if (moveFocus) focus.focus({preventScroll:true});
    if (openingSettings || opener) window.scrollTo(0, 0);
  }

  function navigate(id) {
    if (id !== 's1' && id !== 's2') return;
    if (window.managedReports?.active) {
      if (id !== 's1') return managedUnavailable();
      if (panel) closePanel(false);
      active = 's1';
      disclosures();
      window.scrollTo(0,0);
      byId('mdHeading')?.focus({preventScroll:true});
      return;
    }
    if (!window.reportPicker.active) return window.reportPicker.show();
    const repeat = active === id && !panel;
    if (panel && (settingsReturn || id !== 's1' || active !== 's1' || !analyticsTabs.includes(panel))) closePanel(false);
    active = id;
    byId('s1').hidden = id !== 's1';
    byId('s2').hidden = id !== 's2';
    disclosures();
    if (active === 's1' && !panel && !deferDetails) openPanel(analyticsTab, null, false);
    window.referenceResults.setScreen(active);
    if (!repeat) window.scrollTo(0, 0);
  }

  function managedUnavailable() {
    window.unifiedUI.notice('Этот раздел доступен для «Выполненных работ». В конструкторе выберите динамику, сравнение или состав работ.',true);
  }

  function canPrintReport() {
    return Boolean(window.reportPicker.active) && byId('reportEditor').hidden && !byId(active).hidden && !byId('sheet').open && !document.querySelector('dialog[open]') &&
      (!panel || byId('refRoot').hasAttribute('data-summary-analytics'));
  }

  function initSummaryLayout() {
    const screen = byId('s1'), results = byId('summaryResults');
    const table = results.querySelector('.data-card');
    const layout = byId('summaryLayout'), order = byId('summaryOrder');

    const hosts = {table,chart:byId('divisionChart'),changes:results.querySelector('.insight-card')};
    let positions;
    function orderLabel() {
      order.textContent = positions.indexOf('table') < positions.indexOf('chart') ? 'Сначала график' : 'Сначала таблица';
    }
    function arrange(item) {
      positions = item.blocks.map(b => b.id);
      screen.querySelector('.metrics-grid').toggleAttribute('data-omitted', !item.metrics);
      for (const block of item.blocks) {
        const host = hosts[block.id];
        host.toggleAttribute('data-omitted', !block.visible);
        host.dataset.reportWidth = block.width;
        if (results.lastElementChild !== host) results.append(host);
      }
      const ids = item.blocks.filter(b => b.visible).map(b => b.id);
      order.hidden = !ids.includes('table') || !ids.includes('chart');
      orderLabel();
      screen.toggleAttribute('data-custom-blocks', !item.metrics || ids.length < 3);
    }
    order.addEventListener('click', () => {
      if (!positions || order.hidden) return;
      const next = window.reportPresets.switchOrder(positions);
      void window.reportPicker.reorder(next, () => {
        positions = next;
        for (const id of positions) results.append(hosts[id]);
        orderLabel();
      });
    });
    layout.addEventListener('click', () => {
      const full = layout.getAttribute('aria-pressed') !== 'true';
      layout.setAttribute('aria-pressed', String(full));
      layout.textContent = full ? 'Компактная сводка' : 'К полной сводке';
      screen.toggleAttribute('data-full-summary', full);
      layout.scrollIntoView({block:'center', behavior:'instant'});
    });
    // When responsive CSS hides the focused control, keep a visible way back.
    screen.addEventListener('focusout', event => {
      if (event.relatedTarget || screen.hidden || !event.target.closest('#divisionChart, .insight-card, #summaryOrder, #summaryLayout')) return;
      if (event.target.getClientRects().length && !event.target.closest('[inert]')) return;
      const target = layout.getClientRects().length ? layout : order;
      if (target !== event.target && target.getClientRects().length) {
        target.focus({preventScroll:true});
        target.scrollIntoView({block:'center', behavior:'instant'});
      }
    });
    return arrange;
  }

  function init() {
    const root = byId('refRoot'), tools = byId('toolsPage');
    window.sqlRowScroll.observeTables(root);
    // Keep the control under the pointer even when a long result becomes
    // a short table, a single-period ranking or an empty-state message.
    function keepToolPosition() {
      const page = document.scrollingElement;
      const height = tools.getBoundingClientRect().height;
      if (!page || !height) return;
      // Reserve only the part needed to keep scrollTop. The page already
      // includes the space below this panel, even under UI scaling.
      const remaining = Math.max(0, page.scrollHeight - page.clientHeight - page.scrollTop);
      const cssHeight = parseFloat(getComputedStyle(tools).height);
      tools.style.minBlockSize = Math.max(0, cssHeight * (1 - remaining / height)) + 'px';
    }
    tools.addEventListener('click', event => {
      if (event.target.closest('.tool-tabs button, .detail-settings button, .period-dynamics-switch button, ' +
        '.audit-filters button, #qualityCategories button, #unifiedUploadNav button, #calendarPrev, #calendarNext, ' +
        '#referenceReportYear, #reportCalendar button, #calendarDetails button')) keepToolPosition();
    }, true);
    tools.addEventListener('change', event => {
      // History options follow the table. Let the browser anchor those
      // controls when rows above them appear or disappear.
      if (event.target.closest('.detail-settings, .audit-filters, #qualityHeading ~ .extended-filters')) keepToolPosition();
    }, true);
    const printKey = event => event.code === 'KeyP' || /^[pз]$/i.test(event.key);
    let pendingPrint = null;
    document.addEventListener('keydown', event => {
      if (!(event.ctrlKey || event.metaKey) || event.shiftKey || event.altKey ||
          !printKey(event)) return;
      // Suppress WebView's page print even while a report cannot be printed.
      // Its default CSS target is the empty detail-print container.
      event.preventDefault();
      if (event.repeat) return;
      pendingPrint = canPrintReport() ? byId(active).querySelector('[data-print-report]') : null;
    }, true);
    // A modal WebView2 print started on keydown can swallow the release of P.
    // Wait for that release so the next shortcut is not treated as auto-repeat.
    document.addEventListener('keyup', event => {
      if (!pendingPrint || !printKey(event)) return;
      const button = pendingPrint;
      pendingPrint = null;
      if (canPrintReport() && byId(active).contains(button)) window.referenceResults.printShortcut(button);
    }, true);
    window.addEventListener('blur', () => { pendingPrint = null; });
    const native = byId('refNative');
    let plotWidth = 0;
    new ResizeObserver(([entry]) => {
      const width = entry.contentRect.width;
      if (width > 0 && width !== plotWidth) window.unifiedOriginal.redrawCharts(native,true);
      plotWidth = width;
    }).observe(native);
    const sheet = byId('sheet'), header = byId('sharedHeader');
    const historyOrganizations = byId('changesOrganizations');
    const reportFilter = byId('reportShell').querySelector(':scope > .report-filter');
    let historyPopupFrame = 0;
    function checkHistoryPopupVisibility() {
      if (panel !== 'changes' || historyPopupFrame || !historyOrganizations.querySelector('details[open]')) return;
      historyPopupFrame = requestAnimationFrame(() => {
        historyPopupFrame = 0;
        if (panel !== 'changes') return;
        // A scope change can replace the disclosure while a frame is pending.
        const dropdown = historyOrganizations.querySelector(':scope > details.multi-dropdown[open]');
        const menu = dropdown?.querySelector(':scope > .multi-menu');
        if (!menu || getComputedStyle(menu).position !== 'absolute') return;
        const owner = dropdown.querySelector(':scope > summary').getBoundingClientRect();
        const left = Math.max(owner.left, 0), right = Math.min(owner.right, document.documentElement.clientWidth);
        const top = Math.max(owner.top, header.getBoundingClientRect().bottom), bottom = Math.min(owner.bottom, innerHeight);
        if (left < right && top < bottom) {
          const filter = reportFilter.getBoundingClientRect();
          // The sidebar only covers the portion of the owner inside its own bounds.
          if (filter.left > left || filter.right < right || filter.top > top || filter.bottom < bottom) return;
        }
        const hadFocus = dropdown.contains(document.activeElement);
        dropdown.open = false;
        if (hadFocus) header.querySelector('.main-nav [aria-current="page"]')?.focus({preventScroll:true});
      });
    }
    window.addEventListener('scroll', checkHistoryPopupVisibility, {passive:true});
    window.addEventListener('resize', checkHistoryPopupVisibility);
    // Visibility, native modality and focus are owned by HTMLDialogElement.
    sheet.addEventListener('close', () => {
      if (!sheet.open && dialogOpener?.isConnected && dialogOpener.getClientRects().length) dialogOpener.focus({preventScroll:true});
    });
    navigation = initNavigation({
      sections, analyticsTabs, management,
      select(key, opener) {
        if (window.managedReports?.active && !management.includes(key)) {
          if (key === 's1') return navigate(key);
          const block = {chartPanel:'trend',comparison:'comparison',structurePanel:'detail'}[key];
          if (!block) return managedUnavailable();
          navigate('s1');
          return window.managedReports.showBlock(block);
        }
        if (!management.includes(key) && !window.reportPicker.active) return window.reportPicker.show();
        if (key === 's1' || key === 's2') return navigate(key);
        if (management.includes(key)) {
          if (key === 'storage' && panel === key && settingsReturn) closePanel();
          else if (key !== panel) openPanel(key, opener);
          return;
        }
        if (!analyticsTabs.includes(key)) return;
        if (tools.contains(opener)) {
          if (key !== panel) openPanel(key);
          return;
        }
        // In wide windows a rail selection must also reveal the inline section.
        analyticsTab = key;
        deferDetails = false;
        if (active !== 's1' || !analyticsTabs.includes(panel)) navigate('s1');
        else if (panel !== key) openPanel(key, null, false);
        opener.focus({preventScroll:true});
        tools.scrollIntoView({block:'start'});
      }
    });
    byId('refImport').addEventListener('click', event => {
      if (window.managedReports?.active && !management.includes(panel)) return window.managedReports.open('import');
      window.unifiedReports.openImport(event.currentTarget);
    });
    const orderSummary = initSummaryLayout();
    byId('reportDetails').addEventListener('click', () => {
      openPanel(analyticsTab, null, false);
      byId('toolsTitle').focus({preventScroll:true});
      tools.scrollIntoView({block:'start'});
    });
    byId('summaryFilters').addEventListener('click', () => window.referenceFilters.openFilters());
    byId('referenceAdjacentHistory')?.addEventListener('click', event => openPanel('changes', event.currentTarget));
    byId('backBtn').addEventListener('click', () => {
      if(!window.unifiedReports?.closeReportRows?.())closePanel();
    });
    root.addEventListener('keydown', event => {
      // Let the browser dismiss only the active select picker.
      if (event.key === 'Escape' && CSS.supports('selector(select:open)') && event.target.closest('select:open')) event.stopPropagation();
    }, true);
    document.addEventListener('keydown', event => {
      if (event.key !== 'Escape' || event.defaultPrevented || document.querySelector('dialog:modal')) return;
      if(panel==='upload'&&window.unifiedReports?.closeReportRows?.()){
        event.preventDefault();return;
      }
      const disclosure = event.target.closest?.('details[open]');
      if (disclosure && root.contains(disclosure) && disclosure.id !== 'advancedAnalytics') {
        if (disclosure.matches('.filter-fold')) {
          window.referenceFilters.closeFilters(true);
        } else {
          disclosure.open = false;
          disclosure.querySelector(':scope > summary')?.focus({preventScroll:true});
        }
        event.preventDefault();
      } else if (panel && tools.contains(event.target) &&
          (!analyticsTabs.includes(panel) || (!root.hasAttribute('data-summary-analytics') && event.target === byId('toolsTitle')))) {
        closePanel();
        event.preventDefault();
      }
    });

    const notices=document.createElement('div');
    notices.className='desktop-notices';
    // The activity floats outside the measured header layout.
    header.append(byId('appActivity'));
    notices.append(byId('flash'));
    header.after(notices);
    const currentStatus = byId('unifiedIndexStatus'), status = header.querySelector('.source-state');
    const designerActive = () => root.hasAttribute('data-managed-report') &&
      !root.hasAttribute('data-management-open') && !root.hasAttribute('data-report-editor');
    status.addEventListener('click', () => designerActive() ? window.managedReports.open() : openPanel('databases', status));
    function statusChanged() {
      if (designerActive()) {
        status.firstElementChild.textContent = 'Личная · Конструктор';
        status.title = 'Открыть конструктор отчётов';
        status.setAttribute('aria-label', status.title);
        statusAction.hidden = true;
        return;
      }
      const full = currentStatus.firstElementChild.textContent;
      status.title = full + ' · Открыть базы данных';
      status.setAttribute('aria-label', status.title);
      status.firstElementChild.textContent = full.replace(/^(Общая|Локальная) база SQLite\. Отчётов: (\d+)$/, (_, mode, count) => {
        const form = new Intl.PluralRules('ru').select(Number(count));
        return (mode === 'Общая' ? 'Общая' : 'Личная') + ' · ' + count + ' ' +
          ({one:'отчёт',few:'отчёта',many:'отчётов',other:'отчёта'}[form]);
      });
      const failed = !window.unifiedUI.snapshot && !currentStatus.lastElementChild.hidden;
      statusAction.hidden = currentStatus.children[1].hidden && !failed;
      const action = currentStatus.children[failed ? 2 : 1];
      statusAction.textContent = action.textContent;
      statusAction.disabled = action.disabled;
      statusAction.onclick = () => action.click();
    }
    const statusAction = document.createElement('button');
    statusAction.type = 'button';
    statusAction.className = 'btn';
    status.after(statusAction);
    new MutationObserver(statusChanged).observe(root, {
      attributeFilter:['data-managed-report','data-management-open','data-report-editor']
    });
    new MutationObserver(statusChanged).observe(currentStatus, {childList:true,subtree:true,attributes:true});
    statusChanged();

    const syncTheme = appearanceChoices('appearanceTheme','Тема',{system:'Как в системе'});
    const syncSize = appearanceChoices('appearanceSize','Масштаб интерфейса',{});
    if (CSS.supports('appearance','base-select')) {
      const palette = byId('appearancePalette');
      const face = document.createElement('button');
      face.type = 'button';
      face.append(document.createElement('selectedcontent'));
      palette.prepend(face);
      for (const option of palette.options) {
        const label = document.createElement('span');
        label.textContent = option.textContent;
        const colors = document.createElement('span');
        colors.className = 'palette-colors';
        colors.dataset.sample = option.value;
        colors.setAttribute('aria-hidden','true');
        colors.append(...Array.from({length:3}, () => document.createElement('i')));
        option.replaceChildren(label, colors);
      }
    }
    const forcedColors = window.matchMedia('(forced-colors: active)');
    let captionKey;
    const syncAppearance = () => {
      syncTheme();
      syncSize();
      for (const name of ['theme','palette','design','uiSize']) root.dataset[name] = document.documentElement.dataset[name];
      // Read the final color token while the WebView animates its background.
      const fill = getComputedStyle(header.querySelector('.app-header')).getPropertyValue('--window-caption-background').trim();
      const rgb = /^#[0-9a-f]{6}$/i.test(fill) ? fill.slice(1).match(/../g).map(channel => parseInt(channel, 16)) : undefined;
      const background = forcedColors.matches ? null : rgb;
      if (background === undefined) return;
      const dark = background !== null && root.dataset.theme === 'dark';
      const key = JSON.stringify([background, dark]);
      if (key === captionKey) return;
      captionKey = key;
      window.__TAURI__.core.invoke('set_window_caption', {background, dark}).catch(error => {
        if (captionKey === key) captionKey = undefined;
        console.warn('Не удалось применить цвет заголовка окна', error);
      });
    };
    new MutationObserver(syncAppearance).observe(document.documentElement, {attributes:true,attributeFilter:['data-theme','data-palette','data-design','data-ui-size']});
    forcedColors.addEventListener('change', syncAppearance);
    syncAppearance();
    window.referenceDetail.init();
    window.referenceResults.init();
    window.reportPicker.init(item => {
      if (panel) closePanel(false);
      analyticsTab = 'chartPanel';
      deferDetails = !item.blocks.some(block => block.id === 'chart' && block.visible);
      orderSummary(item);
      navigate('s1');
      window.scrollTo(0, 0);
      byId('s1').querySelector('h1').focus({preventScroll:true});
    }, () => {
      deferDetails = false;
      if (!management.includes(panel)) closePanel(false);
      returnPanel = null;
      if (settingsReturn) settingsReturn.panel = '';
      disclosures();
    });
    window.referenceFilters.init();
    disclosures();
  }

  window.referenceDesktop = Object.freeze({init, dialog, setDialogApply, openPanel, navigate, canPrintReport});
})();
