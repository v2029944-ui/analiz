// Each analytic tab displays its own native SQL controls.
(function () {
  'use strict';
  const $ = id => document.getElementById(id);
  const analyticPanels = ['chartPanel', 'structurePanel', 'comparison', 'usualPanel', 'regularityPanel'];
  let active = null;
  let chartMode = 'line';
  let singlePeriodChart = false;
  let previousChart = null;

  let attached = false;
  function closeNested(event) {
    if (event.key !== 'Escape' || event.defaultPrevented || event.target.closest('#sheet, .group-editor-dialog')) return;
    const target = event.target;
    const detail = target.closest('details[open]');
    const panel = target.closest('#analyticsDetails, #changeDetails');
    let close;
    if (detail && detail.id !== 'advancedAnalytics' && detail.id !== active && (!panel || panel.contains(detail))) {
      close = () => { detail.open = false; detail.querySelector(':scope > summary')?.focus(); };
    } else if (panel) {
      close = () => $(panel.id === 'analyticsDetails' ? 'closeAnalyticsDetails' : 'closeChangeDetails').click();
    } else if (target.closest('#calendarDetails, #reportCalendar')) {
      const day = $('calendarDetails').querySelector('.calendar-day-heading > button');
      const month = $('calendarDetails').querySelector(':scope > button');
      if (day || month) close = () => (day || month).click();
    }
    if (close) {
      event.preventDefault();
      event.stopPropagation();
      close();
    }
  }

  function scopeLine(key) {
    if (!analyticPanels.includes(key) && !['overviewPanel','changes'].includes(key)) return;
    const panel = key === 'changes' ? $('changesHeading').parentElement : $(key);
    let line = panel.querySelector(':scope > .detail-date-scope') || (key==='comparison' && panel.querySelector('.detail-settings .detail-date-scope'));
    if (!line) {
      line = document.createElement('p');
      line.className = 'detail-date-scope';
      line.append(document.createElement('span'), document.createElement('span'));
      if(key==='comparison'){
        const status=document.createElement('span');
        status.id='comparisonUpdateStatus';status.setAttribute('role','status');line.append(status);
      }
      (panel.querySelector(':scope > summary, :scope > .sectionbar, :scope > h2') || panel.firstElementChild).after(line);
    }
    const selected = window.unifiedUI.scope;
    const analytics = window.unifiedAnalytics;
    const displayed = key === 'chartPanel' ? analytics?.displayedChartScope : key === 'overviewPanel' ? analytics?.displayedOverviewScope : null;
    const shared = window.referenceFilters?.scope || selected;
    // Empty departments prevent the overview from publishing a scope. The applied
    // dates still belong in the comparison caption, never in a pending request.
    const applied = key === 'comparison' && !selected ? window.referenceFilters?.readyScope : null;
    const scope = displayed || selected || (applied?.from && applied.to && !applied.organizations.length ? applied : null);
    const separatePeriod = scope && shared && (scope.from !== shared.from || scope.to !== shared.to ||
      scope.source !== shared.source || scope.displayType !== shared.displayType);
    const showDate = value => value.split('-').reverse().join('.');
    const interval = (lo, hi) => lo === hi ? showDate(lo) : showDate(lo) + ' — ' + showDate(hi);
    const end = raw => scope.source === 'daily' ? raw : window.unifiedOriginal.periodEnd(raw, scope.displayType);
    if(key==='comparison'){
      const filters=panel.querySelector('.detail-settings .section-filter-row');
      if(filters&&filters.nextElementSibling!==line)filters.after(line);
    }
    const [period, base] = line.children;
    const unavailable = key === 'comparison' && !applied
      ? (window.referenceFilters?.periodLoadFailed ? 'Не удалось загрузить периоды. В общих фильтрах нажмите «Повторить загрузку периодов».' : '')
      : 'Нет выбранного периода';
    period.textContent = scope ? (separatePeriod ? 'Период раздела ' : 'Общий период ') + interval(scope.from, end(scope.to)) +
      (scope.dataLabel ? ' · Данные: '+scope.dataLabel : '') : unavailable;
    base.hidden = !(scope?.baseFrom && scope.baseTo && ['structurePanel','comparison','regularityPanel','overviewPanel'].includes(key));
    const before = key === 'comparison' && $('comparisonMode').value === 'periods' ? comparisonBase(scope) : null;
    if (key === 'comparison' && !before) base.hidden = true;
    if (key==='regularityPanel') {
      const caption=$('regularityUseBaseline')?.nextSibling;
      if(caption)caption.textContent=scope?.baseFrom && scope.baseTo
        ? ' Сравнивать с периодом '+interval(scope.baseFrom,end(scope.baseTo)) : ' Сравнивать с базовым периодом';
    }
    if (!base.hidden) {
      const from = before?.from || scope.baseFrom, to = before?.to || scope.baseTo;
      const separateBase = shared && (from !== shared.baseFrom || to !== shared.baseTo);
      base.textContent = (separateBase ? 'Локальная база ' : 'База ') + interval(from, end(to));
    }
  }

  function chartButtons() {
    const state = window.unifiedUI.state, bar = document.querySelector('#chartPanel [data-chart="bar"]');
    const group = bar.parentElement;
    if (!group.querySelector('[data-reference-line]')) {
      const line = document.createElement('button');
      line.type = 'button';
      line.dataset.referenceLine = '';
      line.textContent = 'Линии';
      line.setAttribute('aria-describedby','chartSinglePeriodHint');
      line.onclick = () => {
        state.chart = chartMode = 'line';
        $('workViewMode').dispatchEvent(new Event('change'));
        chartButtons();
      };
      group.prepend(line);
      // Store the requested mode before the SQL renderer handles the click.
      for (const button of group.querySelectorAll('[data-chart]')) button.addEventListener('click', () => {
        if (active === 'chartPanel') { chartMode = button.dataset.chart; chartButtons(); }
      }, {capture: true});
    }
    const scope = window.referenceFilters?.scope;
    const oneObservation = scope?.overviewMode === 'single' && (scope.source !== 'daily' || scope.from === scope.to);
    const single = singlePeriodChart || oneObservation;
    const line = group.querySelector('[data-reference-line]');
    line.disabled = single;
    line.title = single ? 'Нужно выбрать несколько периодов' : '';
    $('chartSinglePeriodHint').hidden = !single;
    const displayMode = single && chartMode === 'line' ? 'bar' : chartMode;
    state.chart = displayMode;
    const orientation = $('chartOrientationLabel');
    const ranking = single && ($('chartBreakdown').value !== 'organizations' || $('chartSeriesLayout').value !== 'combined' || state.chartMetrics.size < 2);
    orientation.disabled = $('chartOrientation').disabled = ranking;
    $('chartOrientationHint').hidden = !ranking;
    for (const button of group.querySelectorAll('button')) {
      const selected = (button.dataset.chart || 'line') === displayMode;
      button.setAttribute('aria-pressed', String(selected));
      button.classList.toggle('active', selected);
    }
  }

  let comparisonOrigin = '', localBase = null;
  function comparisonBase(scope) {
    if (!scope?.baseFrom || !scope.baseTo) return null;
    const origin = JSON.stringify([window.sharedWorkspace?.state?.workspace_token, scope.revision,
      scope.source, scope.displayType, scope.from, scope.to]);
    if (comparisonOrigin !== origin) { localBase = null; comparisonOrigin = origin; }
    return localBase || {from:scope.baseFrom, to:scope.baseTo};
  }
  function visibleEnd(scope, date) {
    return scope.source === 'daily' ? date : window.unifiedOriginal.periodEnd(date,scope.displayType);
  }
  let comparisonDateTicket=0;
  function compareDates() {
    const ticket=++comparisonDateTicket;
    const scope = window.unifiedUI.scope, before = comparisonBase(scope);
    if (!$('refComparisonDates')) buildComparisonToolbar();
    const root = $('refComparisonDates');
    root.hidden = !before || $('comparisonMode').value !== 'periods';
    if (root.hidden) return;
    const last = visibleEnd(scope,before.to), lengths = root.querySelector('[data-lengths]');
    lengths.textContent = '';
    window.analysisSummary.periodSpan(window.unifiedUI.api,scope,before).then(({days,baseDays}) => {
      if (ticket !== comparisonDateTicket) return;
      lengths.textContent = 'Дней в базе: ' + baseDays + ' · в анализируемом периоде: ' + days +
        (days === baseDays ? '' : ' · Интервалы разной длительности.');
    },error => {
      if (ticket === comparisonDateTicket) lengths.textContent = window.analizUserError?.(error) || 'Не удалось проверить длину периодов.';
    });
    for (const [i,date] of [before.from,last].entries()) {
      const field = root.querySelector('[data-compare-date="'+i+'"]');
      field.textContent = window.referenceCalendar.stamp(date);
      field.setAttribute('aria-label', (i ? 'Базовый период · По · ' : 'Базовый период · С · ') + field.textContent);
    }
  }
  function selectButtons(id, groupId, showLabel = true) {
    const select = $(id);
    let tabs = $(groupId);
    const sync = () => {
      for (const [index, tab] of Array.from(tabs.children).entries()) {
        const on = tab.dataset.value === select.value;
        tab.disabled = select.disabled || select.options[index].disabled;
        tab.setAttribute('aria-pressed', String(on));
        tab.classList.toggle('active', on);
      }
    };
    if (tabs) {sync();return;}
    const label = select.closest('label'), caption = label.firstChild.textContent;
    tabs = node('div', '', 'segmented analysis-choice-bar');
    tabs.id = groupId;
    tabs.setAttribute('role', 'group');
    tabs.setAttribute('aria-label', caption);
    for (const option of select.options) {
      const tab = node('button', option.textContent);
      tab.type = 'button';
      tab.dataset.value = option.value;
      tab.onclick = () => {
        if (select.value === option.value) return;
        select.value = option.value;
        select.dispatchEvent(new Event('change', {bubbles:true}));
      };
      tabs.append(tab);
    }
    if (showLabel) {
      const field = node('div', '', 'analysis-choice-field');
      field.append(node('span', caption, 'analysis-choice-caption'), tabs);
      label.after(field);
    } else label.after(tabs);
    label.hidden = true;
    select.addEventListener('change', sync);
    sync();
  }
  function buildComparisonToolbar() {
    const root = document.createElement('div'); root.id = 'refComparisonDates';
    const editor = document.createElement('details'), toggle = document.createElement('summary');
    toggle.dataset.editBase = ''; toggle.textContent = 'Изменить базу сравнения'; editor.append(toggle);
    const group = document.createElement('div'); group.className = 'ref-comparison-card';
    for (const [index,label] of ['С','По'].entries()) {
      const field = document.createElement('div'), caption = document.createElement('span');
      caption.textContent = label;
      const button = document.createElement('button');
      button.type = 'button'; button.dataset.compareDate = String(index); button.setAttribute('aria-haspopup','dialog');
      button.onclick = () => {
        const scope = window.unifiedUI.scope, before = comparisonBase(scope);
        if (!before) return;
        const unit = scope.source === 'daily' ? 'day' : scope.displayType;
        const calendar=window.referenceCalendar, weekly=unit==='week';
        const initial=index ? before.to : before.from;
        const weekday=calendar.dateOf(initial).getUTCDay();
        const current=()=>scope===window.unifiedUI.scope;
        const spanFor=(date,kind)=>calendar.period(date,kind,weekday);
        const weeksForDay=weekly?calendar.savedWeeksForDay(window.unifiedUI.api,scope.revision,current):undefined;
        calendar.open({anchor:button, title:'Базовый период · '+label, unit, initial, spanFor, weeksForDay,
          apply(value,kind,weekStart) {
            if (!current()) return;
            const start=weekStart||spanFor(value,kind)[0];
            if(weekly&&calendar.dateOf(start).getUTCDay()!==weekday){
              localBase={from:start,to:start};
              if(index?start>before.from:start<before.to)window.unifiedUI.notice('Открыта неделя с другим днём начала. Для диапазона выберите вторую неделю с тем же днём начала.');
            }else{
              localBase=index ? {from:before.from < start ? before.from : start,to:start}
                : {from:start,to:before.to > start ? before.to : start};
            }
            compareDates();scopeLine('comparison');window.unifiedExtended.openComparison();
          }});
      };
      field.append(caption,button);group.append(field);
    }
    const reset = document.createElement('button');reset.type = 'button';reset.className = 'button secondary';
    reset.textContent = 'Использовать общую базу'; reset.dataset.resetBase = '';
    reset.onclick = () => {
      localBase = null;editor.open = false;compareDates();scopeLine('comparison');toggle.focus();
      window.unifiedExtended.openComparison();
    };
    group.append(reset);editor.append(group);
    const lengths = document.createElement('p');lengths.dataset.lengths = '';lengths.className = 'muted small';
    editor.append(lengths);root.append(editor);$('periodComparisonFilters').before(root);
    $('comparisonMode').addEventListener('change',() => {compareDates();scopeLine('comparison');});
  }
  function currentComparison() {
    const scope = window.unifiedUI.scope;
    if (active !== 'comparison') return null;
    const before = comparisonBase(scope);
    return before ? {before,after:{from:scope.from,to:scope.to}} : null;
  }

  function node(tag, text, className) {
    const element = document.createElement(tag);
    if (text) element.textContent = text;
    if (className) element.className = className;
    return element;
  }

  function action(label, run, className = 'button secondary') {
    const button = node('button', label, className);
    button.type = 'button';
    button.addEventListener('click', () => run(button));
    return button;
  }

  function valueTable(headers, rows) {
    const wrapper = node('div', '', 'detail-example-scroll');
    const table = node('table');
    const head = table.createTHead().insertRow(), body = table.createTBody();
    for (const title of headers) { const th = node('th', title); th.scope = 'col'; head.append(th); }
    for (const row of rows) {
      const tr = body.insertRow();
      for (const value of row) tr.insertCell().textContent = value;
    }
    wrapper.append(table);
    return wrapper;
  }

  const currentDemo = [90,114,null,112,0,136,126], baseDemo = [72,88,65,82,91,106,94];
  function examplePlot(mode) {
    const svg = document.createElementNS('http://www.w3.org/2000/svg','svg');
    svg.setAttribute('viewBox','0 0 1000 235');
    svg.setAttribute('role','img');
    svg.setAttribute('aria-label','Динамика суммы в тысячах по дням. Точные значения доступны в таблице.');
    function shape(tag, attrs, text) {
      const part = document.createElementNS(svg.namespaceURI, tag);
      for (const [k,v] of Object.entries(attrs)) part.setAttribute(k, v);
      if (text !== undefined) part.textContent = text;
      svg.append(part);
    }
    const x = i => 108 + i*136, y = n => 196 - n*1.15;
    for(const val of [0,50,100,150]) {
      shape('line',{x1:55,x2:980,y1:y(val),y2:y(val),class:'demo-grid'});
      shape('text',{x:44,y:y(val)+4,'text-anchor':'end'},val);
    }
    currentDemo.forEach((_,i)=>shape('text',{x:x(i),y:220,'text-anchor':'middle'},(23+i)+' ноя'));
    for(const [values,series] of [[baseDemo,'base'],[currentDemo,'current']]) {
      values.forEach((v,i)=>{
        if(v===null||mode==='bar'&&v===0) {
          if(mode==='bar')shape('text',{x:x(i)-12,y:y(0)-6,'text-anchor':'middle'},v===null?'—':'0');
          return;
        }
        if(mode==='bar') {
          shape('rect',{x:x(i)+(series==='base'?2:-23),y:y(v),width:21,height:Math.max(2,y(0)-y(v)),class:'demo-'+series});
        } else {
          if(i && values[i-1]!==null)shape('line',{x1:x(i-1),x2:x(i),y1:y(values[i-1]),y2:y(v),class:'demo-'+series});
          shape('circle',{cx:x(i),cy:y(v),r:4,class:'demo-'+series});
        }
      });
    }
    return svg;
  }

  let closeExample=null;
  function addExample(panel, label, isHistory = false) {
    if (!panel) return;
    const trigger = action(label+' →', () => {
      const example = node('section','','detail-example');
      panel.dataset.example = 'open';
      const settings=panel.querySelector('.detail-settings');
      let demoModes;
      closeExample = () => {
        demoModes?.remove();
        settings.removeEventListener('change',closeExample);
        example.remove();
        delete panel.dataset.example;
        closeExample=null;
      };
      settings.addEventListener('change',closeExample);
      const back = action('К рабочему экрану →', () => { closeExample(); trigger.focus(); }, 'detail-example-link');
      example.append(back,node('h3',isHistory?'Изменения между соседними неделями':'Динамика суммы по дням'),
        node('p',isHistory?'Демонстрационные данные · сравниваются 16–22 и 23–29 ноября 2026':'Демонстрационные данные · 23–29 ноября 2026'));
      if (isHistory) {
        example.append(valueTable(['Работа','Подразделение','Было','Стало','Изменение','Изменение, %'],[
          ['Плановое обслуживание','ТРАК','113 000,00','203 500,00','+90 500,00','+80,1%'],
          ['Обслуживание электрооборудования','АВТО','69 000,00','113 600,00','+44 600,00','+64,6%'],
          ['Проверка оборудования','ЦЕНТР','42 000,00','28 000,00','−14 000,00','−33,3%']
        ]),node('p','Рост и снижение описывают направление изменения суммы.'));
      } else {
        const modes = demoModes = node('div','','segmented detail-demo-modes'), plot = node('div','','detail-example-plot');
        const render = mode => {
          for (const button of modes.children) button.setAttribute('aria-pressed',String(button.dataset.mode===mode));
          if(mode==='table') {
            plot.replaceChildren(valueTable(['Дата','Текущий период, тыс.','Сравнение, тыс.','Изменение, тыс.','Статус'],
              currentDemo.map((v,i)=>[String(23+i)+' ноя',v??'—',baseDemo[i],v===null?'—':String(v-baseDemo[i]).replace(/^([1-9])/,'+$1'),v===null?'Нет отчёта':v===0?'Подтверждённый ноль':'Есть отчёт'])));
          } else {
            const legend = node('div','','detail-legend');
            legend.append(node('span','Текущий период · 23–29 ноября'),node('span','Сравнение · 16–22 ноября'));
            plot.replaceChildren(legend,node('p','Сумма, тыс.'),examplePlot(mode));
          }
        };
        for (const [key,name] of [['line','График'],['bar','Диаграмма'],['table','Таблица']]) {
          const tab = action(name,()=>render(key)); tab.dataset.mode=key; modes.append(tab);
        }
        panel.querySelector('.chart-mode-controls').after(modes);
        example.append(plot,node('p','25 ноября отчёт отсутствует. 27 ноября в отчёте подтверждено нулевое значение.'));
        render(chartMode);
      }
      panel.querySelector('[data-detail-empty]').after(example);
      back.focus();
    }, 'detail-example-link');
    trigger.dataset.exampleTrigger='';
    trigger.hidden=!isHistory;
    const historyNote=isHistory&&panel.querySelector('.detail-history-note');
    (historyNote||panel).append(trigger);
  }

  function periodTotals(headers, rows, warning) {
    if(active!=='comparison')return;
    const root=$('referenceComparisonTotals');
    root.hidden=false;
    root.replaceChildren(node('h3','Показатели сравнения'),valueTable(headers,rows));
    if(warning)root.append(node('p',warning,'warn small'));
  }
  function contributionPreview(rows, metric, partial) {
    if(active!=='comparison')return;
    const root=$('referenceContributionPreview');
    root.hidden=!rows.length;
    const list=node('dl');
    for(const [label,value,cls] of rows)list.append(node('dt',label),node('dd',value,cls));
    root.replaceChildren(node('h3',metric==='amount'?'Вклад работ в изменение суммы':'Вклад работ в изменение количества'),list);
    if(partial)root.append(node('p','Вклад рассчитан по доступным значениям в обоих интервалах.','warn small'));
  }

  const emptyCopy = {
    chartPanel: ['Нет данных для выбранных работ','Измените выбор работ и групп или проверьте отчёты за выбранный период.','Изменить выбор работ'],
    structurePanel: ['Нет данных по выбранным работам','Измените выбор работ и групп или проверьте отчёты за анализируемый период.','Изменить выбор работ'],
    comparison: ['Нет данных для сравнения','Проверьте выбранные интервалы и наличие отчётов за каждый период.','Изменить период'],
    usualPanel: ['Нет результатов по заданным условиям','Проверьте порог, выбранные работы и наличие отчётов за предыдущие периоды.','Изменить фильтры'],
    regularityPanel: ['Недостаточно периодов с отчётами для расчёта','Проверьте наличие отчётов за выбранные периоды в календаре.','Проверить полноту отчётов'],
    changes: ['Нет сопоставимых соседних периодов для выбранных работ','Расширьте диапазон или проверьте отчёты за соседние периоды.','Изменить диапазон']
  };
  function reports(anchor) {
    window.referenceDesktop.openPanel('upload',anchor);
    queueMicrotask(() => {
      if(active==='upload')void window.unifiedReports.openView('calendar');
    });
  }
  function filters(key) {
    if (key==='usualPanel') { $('usualPercent').focus(); return; }
    if(key==='structurePanel' && $('structureScope').value==='all'){
      $('structureScope').value='selected';
      $('structureScope').dispatchEvent(new Event('change',{bubbles:true}));
    }
    if(key==='chartPanel' && $('chartBreakdown').value==='organizations' && $('chartOrgScope').value==='all'){
      $('chartOrgScope').value='selected';
      $('chartOrgScope').dispatchEvent(new Event('change',{bubbles:true}));
    }
    window.referenceFilters.openFilters();
    if (['chartPanel','structurePanel'].includes(key)) document.querySelector('[data-pick="works"]').click();
  }
  function setEmpty(key, reason, description) {
    if (active!==key) return false;
    const box = document.querySelector('[data-detail-empty="'+key+'"]');
    if (!box) return false;
    const panel=$(key), example=panel.querySelector('[data-example-trigger]');
    if(window.unifiedUI.snapshot?.reports===0)reason='database';
    if(key==='changes'){
      const warnings=$('changesWarnings');
      if(reason)$('changesMoreOptions').append(warnings);
      else $('changesSummary').before(warnings);
    }
    if (!reason) {
      if(example && box.contains(example)) {
        if(key==='chartPanel')example.hidden=true;
        panel.append(example);
      }
      box.hidden=true;
      delete panel.dataset.empty;
      return false;
    }
    const [title,body,label]=emptyCopy[key];
    const shared=window.referenceFilters?.scope;
    if(!description && ['chartPanel','structurePanel'].includes(key) && shared?.from && shared?.to) {
      const date=new Intl.DateTimeFormat('ru-RU',{day:'numeric',month:'long',timeZone:'UTC'});
      const from=new Date(shared.from+'T00:00:00Z'), to=new Date(visibleEnd(shared,shared.to)+'T00:00:00Z');
      if(Number.isFinite(+from)&&Number.isFinite(+to)&&+from<=+to)description='Измените выбор работ и групп или проверьте отчёты за '+date.formatRange(from,to)+'.';
    }
    if(!box.hidden && panel.dataset.empty===reason && box.querySelector('p')?.textContent===(description||body))return true;
    box.hidden=false;
    panel.dataset.empty=reason;
    const actions=node('div','','detail-empty-actions');
    const primary=key==='regularityPanel'?reports:()=>filters(key);
    actions.append(action(label,primary,'button detail-primary'),
      key==='regularityPanel'?action('Изменить период',()=>filters(key)):action('Проверить отчёты',reports));
    if(example&&key!=='changes'){
      example.hidden=false;
      actions.append(example);
    }
    box.replaceChildren(node('h3',reason==='selection'&&key!=='chartPanel'&&key!=='structurePanel'?'Работы не выбраны':reason==='filtered'?'Нет результатов по выбранным условиям':title),node('p',description||body),actions);
    return true;
  }
  function resetEmpty(key, keepComparisonSummary = false) {
    if (!emptyCopy[key]) return false;
    if(key==='comparison'&&!keepComparisonSummary)for(const id of ['referenceComparisonTotals','referenceContributionPreview'])if($(id))$(id).hidden=true;
    return setEmpty(key,window.unifiedUI.snapshot?.reports===0?'database':null);
  }

  let comparisonNoticeTimer=null;
  function comparisonPending(pending) {
    const status=$('comparisonUpdateStatus');
    if(!status)return;
    status.dataset.pending=String(pending);
    if(!pending){
      clearTimeout(comparisonNoticeTimer);
      comparisonNoticeTimer=null;
      status.textContent='';
    }else if(comparisonNoticeTimer===null){
      // Busy state is immediate, but a quick read shouldn't flash a message.
      comparisonNoticeTimer=setTimeout(()=>{status.textContent='Обновление сравнения…';},250);
    }
  }

  function detailLayout(box) {
    const key=box.dataset.detailEmpty, panel=$(key);
    panel.classList.add('detail-workspace');
    const note=node('p','Настройки этой вкладки не меняют общие фильтры.','detail-local-note');
    panel.prepend(note);
    if (key==='changes') {
      const settings=$('changesHeading').parentElement;
      settings.classList.add('detail-settings');
      const intro=settings.querySelector(':scope > p'),guide=settings.querySelector('.quick-help');
      note.textContent=intro.textContent;
      intro.remove();
      const thresholds=settings.querySelector('.change-sensitivity'), options=$('changesMoreOptions');
      const fields=settings.querySelector('.changes-filters');
      $('changesMetrics').parentElement.querySelector('legend').textContent='Показатель';
      const direction=$('changesDirection').closest('label');
      direction.firstChild.textContent='Направление изменения';
      fields.append(direction);
      const thresholdFields=thresholds.querySelector('.changes-filters');
      const amountLabel=$('changesAmountMin').closest('label');
      const countLabel=$('changesCountMin').closest('label');
      amountLabel.firstChild.textContent='Минимальное изменение суммы';
      countLabel.firstChild.textContent='Минимальное изменение количества';
      thresholdFields.append(countLabel);
      settings.append(thresholdFields,node('p','Значимое изменение достигает одновременно процентного и абсолютного порогов.','muted small'));
      const footnote=settings.querySelector(':scope > p');
      if(footnote && footnote!==settings.lastElementChild) {
        const historyNote=node('section','','detail-history-note');
        historyNote.append(
          node('p','Рост — синий; снижение — фиолетовый. Направление числа не означает оценку эффективности.'),
          node('p','Новые и исчезнувшие работы учитываются независимо от порогов. Одна услуга может расти и снижаться в разных парах периодов.'),
          node('p','Работы с малой базой и отрицательными значениями рассматриваются отдельно.')
        );
        guide.append(footnote);
        panel.append(historyNote);
      }
      guide.append(...thresholds.querySelectorAll('p'));
      thresholds.remove();
      options.querySelector('summary').firstChild.textContent='Поиск, режим и сортировка';
      options.append(guide);
      panel.append(options);
      return;
    }
    const settings=node('div','','detail-settings');
    note.after(settings);
    if (key==='chartPanel') {
      // Keep the shared controls first in both the visual and keyboard order.
      $('chartPeriodGroupingLabel').after($('chartBreakdownLabel'),$('chartMetricsWrap'));
      const bar=panel.querySelector('.sectionbar');
      $('chartHeightLabel').after($('chartOrientationLabel'));
      bar.append($('chartOrgScopeLabel'),$('chartSeriesLayoutLabel'));
      settings.append(bar);
    } else if(key==='comparison') {
      const extras=$('comparisonMetrics').closest('fieldset');
      extras.classList.add('detail-comparison-options');
      settings.append(panel.querySelector('.section-filter-row'),$('periodComparisonFilters'),$('orgComparisonFilters'));
      const summary=node('section','','detail-comparison-totals');
      summary.id='referenceComparisonTotals';
      summary.hidden=true;
      const preview=node('section','','detail-comparison-totals');
      preview.id='referenceContributionPreview';preview.hidden=true;
      box.after(summary,preview);
      preview.after($('comparisonCharts'),$('comparisonTable'));
      window.periodDynamics?.mount(panel,settings,()=>window.unifiedExtended.openComparison());
      // The view switch precedes both sets of options, also in keyboard order.
      settings.append(extras);
    } else {
      const lead=panel.querySelector(':scope > p.muted'), fields=panel.querySelector('.extended-filters');
      const guide=panel.querySelector(':scope > .quick-help');
      if(key==='structurePanel'){
        lead.textContent='Доля каждой услуги в выбранном показателе и накопленная доля.';
        for(const id of ['structureMetric','structureLimit','structureScope'])selectButtons(id,id+'Buttons');
      }
      if(key==='usualPanel')lead.textContent='Сравнение выбранных работ с обычным уровнем за предыдущие отчётные периоды.';
      if(key==='regularityPanel')lead.textContent='Частота показывает долю периодов с выполнением услуги среди периодов с отчётами.';
      if(key==='regularityPanel') {
        $('regularityGap').closest('label').firstChild.textContent='Периодов для расчёта частоты';
      }
      if(key==='usualPanel') {
        const field=$('usualWindow');
        const wrap=field.closest('.pattern-window');
        const label=field.closest('label');
        label.firstChild.textContent='Число периодов';
        const custom=node('details','','detail-custom-window');
        custom.append(node('summary','Другое количество'),label);
        const modes=wrap.querySelector('.button-row');
        modes.classList.add('analysis-choice-bar');
        for(const btn of modes.children)btn.textContent=btn.id.endsWith('4')?'4 периода':'8 периодов';
        const refresh=()=>{for(const btn of modes.children)btn.setAttribute('aria-pressed',String(field.value===btn.id.slice(field.id.length)));};
        field.addEventListener('change',refresh);modes.addEventListener('click',refresh);
        wrap.prepend(node('span','Периодов для расчёта среднего')); guide.append(custom); refresh();
      }
      lead.id=key+'Explanation';
      fields.setAttribute('role','group');
      fields.setAttribute('aria-describedby',lead.id);
      settings.append(fields,lead);
      if(key==='regularityPanel')guide.querySelector('summary').textContent='Как определяется выполнение работы';
      if(guide)panel.append(guide);
      else panel.append(node('p','Группы и входящие в них работы не удваивают итог. Отсутствующий отчёт не считается нулём.','detail-footnote'));
    }
  }

  function init() {
    if (attached) return;
    attached = true;
    document.querySelectorAll?.('[data-detail-empty]').forEach(detailLayout);
    window.unifiedUI.onSnapshot?.(() => resetEmpty(active));
    addExample($('chartPanel'), 'Посмотреть пример отображения');
    addExample($('changes'), 'Посмотреть пример истории', true);
    $('refNative').addEventListener('keydown', closeNested);
    window.unifiedUI.onScope(() => {
      if (!active) return;
      scopeLine(active);
      if (active === 'comparison') compareDates();
      else resetEmpty(active);
      if (active === 'chartPanel') {
        singlePeriodChart = false;
        chartButtons();
      }
    });
  }

  function show(key) {
    closeExample?.();
    if(active && active!==key)window.unifiedExtended.leaveDetail();
    if (key === 'chartPanel' && active !== 'chartPanel') {
      previousChart = window.unifiedUI.state.chart;
      singlePeriodChart = false;
      chartButtons();
    } else if (key !== 'chartPanel' && previousChart !== null) {
      window.unifiedUI.state.chart = previousChart;
      previousChart = null;
    }
    active = key;
    const native = $('refNative');
    native.dataset.panel = key;
    init();
    scopeLine(key);
    const analytic = analyticPanels.includes(key);
    if (!analytic || window.unifiedUI.snapshot?.reports === 0) resetEmpty(key);
    if(key==='comparison'){selectButtons('comparisonMode','refComparisonModes',false);compareDates();}
    const advanced = $('advancedAnalytics');
    advanced.open = analytic;
    $('analyticsDetails').hidden = true;
    $('changeDetails').hidden = true;
    if (analytic) {
      const mode = $('workViewMode');
      mode.value = key === 'structurePanel' ? 'composition' : 'trend';
      mode.dispatchEvent(new Event('change'));
      if (key === 'comparison') window.unifiedExtended.openComparison();
      if (key === 'usualPanel') window.unifiedExtended.openPatterns('usual');
      if (key === 'regularityPanel') window.unifiedExtended.openPatterns('regularity');
    }
  }

  function hide() {
    closeExample?.();
    window.unifiedExtended.leaveDetail();
    active = null;
    if (previousChart !== null) {
      window.unifiedUI.state.chart = previousChart;
      previousChart = null;
    }
    delete $('refNative').dataset.panel;
    $('advancedAnalytics').open = false;
    $('analyticsDetails').hidden = true;
    $('changeDetails').hidden = true;
    const mode = $('workViewMode');
    mode.value = 'trend';
    $('chartPanel').hidden = false;
    $('structurePanel').hidden = true;
  }

  window.referenceDetail = Object.freeze({init, show, hide, currentComparison, setEmpty, resetEmpty, comparisonPending, periodTotals, contributionPreview, selectButtons,
    setChartPeriodCount(count) {
      if (active !== 'chartPanel') return;
      singlePeriodChart = count <= 1;
      chartButtons();
    },
    refreshChartCaption() { if (active === 'chartPanel') scopeLine(active); },
    refreshComparisonCaption() { if (active === 'comparison') scopeLine(active); },
    refreshOverviewCaption() { if (active === 'overviewPanel') scopeLine(active); },
    get active() { return active; }});
})();
