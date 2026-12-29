// Installed app identity and real IPC activity, shared by both Tauri screens.
// This indicator never invents progress percentages or changes report data.
(function appStatus(){
  'use strict';
  const $=id=>document.getElementById(id);
  const host=document.querySelector?.('header .header-actions')||document.querySelector?.('header');
  function mount(id,tag,className){
    let element=$(id);
    if(!element&&host&&typeof document.createElement==='function'){
      element=document.createElement(tag);element.id=id;element.className=className;
      host.append(element);
    }
    return element;
  }
  function dismissButton(label,action){
    const button=document.createElement('button');
    button.type='button';button.className='status-dismiss';button.title=label;
    button.setAttribute('aria-label',label);button.onclick=action;
    return button;
  }
  function returnFocus(opener){
    const target=opener?.isConnected && opener!==document.body && !opener.disabled && opener.getClientRects().length
      ?opener:document.querySelector('#toolsPage button[aria-pressed="true"],#sharedHeader [aria-current="page"]');
    target?.focus({preventScroll:true});
  }
  const flash=$('flash');
  if(flash){
    const message=document.createElement('span');
    let opener=null;
    function clearNotice(restore=false){
      const restoreFocus=document.activeElement===dismiss;
      flash.hidden=true;
      message.textContent='';
      if(restore&&restoreFocus)returnFocus(opener);
      opener=null;
    }
    const dismiss=dismissButton('Закрыть уведомление',()=>clearNotice(true));
    window.clearDesktopNotice=clearNotice;
    flash.append(message,dismiss);
    window.showDesktopNotice=(text,kind)=>{
      if(document.activeElement!==dismiss)opener=document.activeElement;
      message.textContent=text;
      const warning=kind==='warning',info=kind==='info';
      flash.classList.toggle('error',kind===true||kind==='error');
      flash.classList.toggle('warning',warning);
      flash.classList.toggle('info',info);
      flash.hidden=false;
    };
  }
  const version=mount('appVersion','span','app-version');
  const activity=mount('appActivity','div','app-activity');
  let activityText=$('appActivityText');
  let activityDismissed=false,activityOpener=null,wasBusy=false;
  if(activity){
    activity.setAttribute('role','status');activity.setAttribute('aria-live','polite');
    activity.setAttribute('aria-atomic','true');
    if(!activityText&&typeof document.createElement==='function'){
      const spinner=document.createElement('span');spinner.className='app-activity-spinner';
      spinner.setAttribute('aria-hidden','true');
      activityText=document.createElement('span');activityText.id='appActivityText';
      activity.append(spinner,activityText);
    }
    const dismiss=dismissButton('Закрыть уведомление о ходе операции',()=>{
      activityDismissed=true;
      const restoreFocus=document.activeElement===dismiss;
      displayActivity(true);
      if(restoreFocus)returnFocus(activityOpener);
    });
    activity.append(dismiss);
    // The desktop shell is hidden until the initial workspace is available.
    $('startupStatus')?.after(activity);
  }
  const main=$('sqlMain')||document.querySelector?.('main');
  const reportLoads={
    chartPanel:['chartsContainer','Обновляем график…'],
    comparison:['comparisonTable','Сравниваем периоды и подразделения…'],
    structurePanel:['structureResults','Рассчитываем состав работ…'],
    usualPanel:['usualResults','Рассчитываем отклонения…'],
    regularityPanel:['regularityResults','Рассчитываем частоту…'],
    changes:['changesResults','Загружаем историю соседних периодов…']
  };
  // Both period views announce these reads in the date row. A separate
  // activity row would move the buttons while a graph or table is loading.
  const comparisonReads=new Set([
    'unified_comparison_window','native_analysis_compare','native_composition_page',
    'native_daily_analysis_compare','native_daily_analysis_compare_window',
    'native_analysis_work_timelines','native_analysis_organization_trends','native_daily_analysis_trends'
  ]);
  const readStages=[
    ['native_analysis_index_type','Подготавливаем отчёты для анализа…'],
    ['native_analysis_index_page','Подготавливаем отчёты для анализа…'],
    ['native_analysis_index_settings','Подготавливаем справочник работ…'],
    ['native_settings_bootstrap','Открываем SQLite…'],
    ['unified_name_options','Загружаем работы и группы…']
  ];
  function operationLabel(commands,saves,stage,report){
    const has=pattern=>commands.some(name=>pattern.test(name));
    if(has(/_csv$|_groups_export$/))return 'Экспортируем CSV…';
    if(has(/_import_apply$|_metric_xlsx_apply$/))return 'Импортируем отчёты Excel…';
    if(commands.includes('unified_groups_import'))return 'Импортируем группы…';
    if(has(/^shared_workspace_.*_apply$/))return 'Сохраняем изменения в общей базе…';
    if(saves)return 'Сохранение данных…';
    if(has(/_import_preview$|_metric_xlsx_preview$/))return 'Проверяем Excel…';
    if(has(/_import_(sheets|folder_context)$/))return 'Открываем книгу Excel…';
    if(commands.includes('native_parts_import_sources'))return 'Загружаем источники отчёта…';
    if(has(/^shared_workspace_(connect|disconnect|status)$/))return 'Открываем базу данных…';
    if(commands.includes('shared_workspace_sync'))return 'Обновляем данные общей базы…';
    if(stage||report)return stage?.[1]||report;
    if(has(/_analysis_summary$|_source_rollup$/))return 'Обновляем сводку…';
    if(has(/_analysis_compare/))return 'Сравниваем периоды…';
    if(has(/_structure$/))return 'Рассчитываем состав работ…';
    if(has(/_trends$|_timelines?$/))return 'Строим график…';
    if(has(/^shared_workspace_/))return 'Обновляем общую базу…';
    return 'Загрузка данных…';
  }
  const noticeDelay=240;
  const isBusy=id=>$(id)?.getAttribute?.('aria-busy')==='true';
  const activePanel=()=>$('refNative')?.dataset?.panel;
  function reportActivities(){
    const active=new Map(),panel=activePanel(),entry=reportLoads[panel];
    if(entry&&isBusy(entry[0])){
      const table=panel==='chartPanel'&&window.unifiedUI?.state?.chart==='table';
      active.set(entry[0],table?'Обновляем таблицу значений…':entry[1]);
    }
    // Detailed analytics and the summary can be visible and pending together.
    if(!panel||$('refRoot')?.hasAttribute?.('data-summary-analytics')){
      if($('s2')?.hidden===false&&isBusy('s2'))active.set('s2','Рассчитываем изменения…');
      if($('s1')?.hidden===false&&isBusy('s1'))active.set('s1','Обновляем сводку…');
    }
    return active;
  }
  let showTimer=null,visible=false,operations=window.tauriOperations,workspaceCommands=[];
  // Context hints mirror the one live region above. Each anchor owns its delay
  // and cleanup, so a finished export cannot hide a concurrent calculation.
  function hint(anchor,label,before=false){
    if(!anchor?.after)return ()=>{};
    const node=document.createElement('span');
    node.className='operation-hint';
    node.setAttribute('aria-hidden','true');
    node.textContent=label;
    let finished=false;
    const timer=setTimeout(()=>{
      if(finished||!anchor.isConnected)return;
      if(before)anchor.before(node);else anchor.after(node);
    },noticeDelay);
    return ()=>{finished=true;clearTimeout(timer);node.remove?.();};
  }
  window.exportHint=anchor=>hint(anchor,'Экспортируем CSV…');
  const mirrors=new Map();
  function updateHint(id,message,before=false){
    const active=mirrors.get(id),anchor=$(id);
    if(active&&active.message===message&&active.anchor===anchor)return;
    active?.finish();mirrors.delete(id);
    if(message&&anchor)mirrors.set(id,{message,anchor,finish:hint(anchor,message,before)});
  }
  function mirrorActivity(commands,reports){
    const has=pattern=>commands.some(name=>pattern.test(name));
    updateHint('inspectFile',has(/_import_preview$/)&&'Проверяем Excel…');
    updateHint('saveImport',has(/_import_apply$/)&&'Проверяем и сохраняем отчёты…');
    updateHint('metricKindChooseXlsx',has(/_metric_xlsx_preview$/)&&'Проверяем Excel…');
    updateHint('metricKindApply',has(/_metric_(xlsx_)?apply$/)&&'Сохраняем отчёты…');
    updateHint('metricKindCalculate',has(/_metric_(analysis|summary)$/)&&'Выполняем расчёт…');
    updateHint('exportGroups',has(/_groups_export$/)&&'Экспортируем группы…');
    for(const id of ['s1','s2',...Object.values(reportLoads).map(([id])=>id)]){
      // The comparison has a dedicated live status in its fixed date line.
      updateHint(id,id==='comparisonTable'&&$('comparisonUpdateStatus')?null:reports.get(id),true);
    }
  }
  function displayActivity(hidden,message=activityText?.textContent){
    const changed=activityText&&activityText.textContent!==message;
    if(activity.hidden===hidden&&!changed)return;
    // The sticky header gains a row for a long read. Keep scrolled history in
    // place, measuring the actual displacement after any native scroll clamp.
    const history=(!hidden||!activity.hidden)&&activePanel()==='changes'&&window.scrollY>0
      ?$('changes'):null;
    const before=history?.getBoundingClientRect().top;
    if(changed)activityText.textContent=message;
    activity.hidden=hidden;
    if(history){
      const delta=history.getBoundingClientRect().top-before;
      // Round both signs identically so repeated 38.5 px changes cannot drift.
      const scale=window.devicePixelRatio||1;
      const top=Math.sign(delta)*Math.round(Math.abs(delta)*scale)/scale;
      if(top)window.scrollBy({top,behavior:'instant'});
    }
  }
  function renderActivity(){
    const reads=Number(operations?.reads)||0,saves=Number(operations?.saves)||0;
    const reports=reportActivities(),report=reports.values().next().value;
    const commands=[...(operations?.activeCommands||[]),...workspaceCommands];
    mirrorActivity(commands,reports);
    const stage=readStages.find(([command])=>commands.includes(command));
    const preparing=stage&&stage[0]!=='unified_name_options';
    // The calendar announces its own foreground load in the year toolbar.
    // Its neighbouring reads must not insert a second row above the calendar.
    const calendarOnly=reads>0&&reads===commands.length&&$('reportCalendar')&&
      commands.every(name=>name==='native_report_year'||(name==='native_read_revision'&&isBusy('reportCalendar')));
    const busy=(reads>0&&!calendarOnly)||saves>0||Boolean(report)||workspaceCommands.length>0;
    if(busy && !wasBusy)activityOpener=document.activeElement;
    if(!busy){
      if(showTimer!==null)clearTimeout(showTimer);
      showTimer=null;
      visible=false;
      activityDismissed=false;
      activityOpener=null;
    }
    wasBusy=busy;
    // A single delay spans a continuous burst. Finishing one request cannot
    // hide another, nor can a late timer reopen a dismissed status.
    if(activity&&busy&&!visible&&!activityDismissed&&showTimer===null){
      showTimer=setTimeout(()=>{
        showTimer=null;
        if(!wasBusy||activityDismissed)return;
        visible=true;
        renderActivity();
      },noticeDelay);
    }
    if(activity){
      activity.classList.toggle('app-activity-read',busy&&!saves&&!preparing);
      const status=activePanel()==='comparison'&&$('comparisonUpdateStatus');
      const localComparison=status&&(status.dataset.pending==='true'||reports.has('comparisonTable'))&&
        !saves&&!workspaceCommands.length&&reads===commands.length&&
        [...reports.keys()].every(id=>id==='comparisonTable')&&commands.every(name=>comparisonReads.has(name));
      displayActivity(!busy||activityDismissed||!visible||Boolean(localComparison),
        busy?operationLabel(commands,saves,stage,report):'');
    }
    if(main)main.setAttribute('aria-busy',String(busy));
  }
  if(typeof MutationObserver==='function'){
    const observer=new MutationObserver(renderActivity);
    for(const id of ['s1','s2','refNative','refRoot',...Object.values(reportLoads).map(([id])=>id)]){
      const node=$(id);
      if(node)observer.observe(node,{attributes:true,attributeFilter:['hidden','aria-busy','data-panel','data-summary-analytics']});
    }
  }
  renderActivity();
  window.addEventListener?.('workspace-activity-change',event=>{workspaceCommands=event.detail;renderActivity();});
  window.addEventListener?.('tauri-operation-change',event=>{operations=event.detail;renderActivity();});
  if(version){
    version.textContent='Определяем версию…';
    const unavailable=()=>{version.textContent='Версия недоступна';};
    try{
      const app=window.__TAURI__?.app;
      if(typeof app?.getVersion!=='function'){unavailable();return;}
      Promise.resolve(app.getVersion()).then(value=>{
        if(typeof value==='string'&&value.trim())version.textContent='Версия '+value.trim();
        else unavailable();
      },unavailable);
    }catch{unavailable();}
  }
})();
