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
      activity.hidden=true;
      if(restoreFocus)returnFocus(activityOpener);
    });
    activity.append(dismiss);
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
  const readStages=[
    ['native_analysis_index_page','Подготавливаем отчёты для анализа…'],
    ['native_analysis_index_settings','Подготавливаем справочник работ…'],
    ['native_settings_bootstrap','Открываем SQLite…'],
    ['unified_name_options','Загружаем работы и группы…']
  ];
  const readNoticeDelay=1000;
  const isBusy=id=>$(id)?.getAttribute?.('aria-busy')==='true';
  const activePanel=()=>$('refNative')?.dataset?.panel;
  function reportActivity(){
    const panel=activePanel();
    if(panel){
      const entry=reportLoads[panel];
      if(!entry||!isBusy(entry[0]))return '';
      if(panel==='chartPanel'&&window.unifiedUI?.state?.chart==='table')return 'Обновляем таблицу значений…';
      return entry[1];
    }
    if($('s2')?.hidden===false&&isBusy('s2'))return 'Рассчитываем изменения…';
    return $('s1')?.hidden===false&&isBusy('s1')?'Обновляем сводку…':'';
  }
  let showTimer=null,readVisible=false,operations=window.tauriOperations;
  function renderActivity(){
    const reads=Number(operations?.reads)||0,saves=Number(operations?.saves)||0;
    const report=reportActivity();
    const commands=operations?.activeCommands||[];
    const stage=readStages.find(([command])=>commands.includes(command));
    const preparing=stage&&stage[0]!=='unified_name_options';
    const busy=reads>0||saves>0||Boolean(report);
    if(busy && !wasBusy)activityOpener=document.activeElement;
    if(!busy){activityDismissed=false;activityOpener=null;}
    wasBusy=busy;
    if(!busy){if(showTimer!==null)clearTimeout(showTimer);showTimer=null;readVisible=false;}
    if(activity&&busy&&!saves&&!readVisible&&!activityDismissed&&showTimer===null){
      showTimer=setTimeout(()=>{showTimer=null;readVisible=true;if(wasBusy&&!activityDismissed)activity.hidden=false;},readNoticeDelay);
    }
    if(activity){
      activity.classList.toggle('app-activity-read',busy&&!saves&&!preparing);
      activity.hidden=!busy||activityDismissed||(!saves&&!readVisible);
    }
    if(main)main.setAttribute('aria-busy',String(busy));
    const message=saves>0
      ?commands.includes('unified_groups_import')?'Импортируем группы…':'Сохранение данных…'
      :stage?.[1]||report||(reads>0?'Загрузка данных…':'');
    if(activityText&&activityText.textContent!==message)activityText.textContent=message;
  }
  if(typeof MutationObserver==='function'){
    const observer=new MutationObserver(renderActivity);
    for(const id of ['s1','s2','refNative',...Object.values(reportLoads).map(([id])=>id)]){
      const node=$(id);
      if(node)observer.observe(node,{attributes:true,attributeFilter:['hidden','aria-busy','data-panel']});
    }
  }
  renderActivity();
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
