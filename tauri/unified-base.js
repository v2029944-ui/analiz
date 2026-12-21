/* Canonical presentation with native, paged data capabilities only. */
(function(){
'use strict';
const O=window.unifiedOriginal;
if(!O||!window.desktopAPI)throw Error('Откройте приложение через Tauri.');
const api=window.desktopAPI,$=O.$,state=O.state;
Object.defineProperty(state,'reports',{value:Object.freeze([]),writable:false,configurable:false});
let revision=null,snapshot=null,scope=null,generation=0,refreshing=null,cancelled=false;
let indexing=null;
class IndexingStopped extends Error {
 constructor(){super('Подготовка данных остановлена.');}
}
const isIndexingStopped=error=>error instanceof IndexingStopped;
function checkIndexing(mine){
 if(cancelled||mine!==generation)throw new IndexingStopped();
}
const snapshots=new Set(),views=new Map(),scopes=new Set();
const el=O.el;
const status=el('div',null,'unified-load-status');status.id='unifiedIndexStatus';status.setAttribute('role','status');status.setAttribute('aria-live','polite');
const label=el('span','Открытие SQLite…');
const cancel=el('button','Остановить','button secondary');cancel.type='button';cancel.hidden=true;
const retry=el('button','Обновить данные','button secondary');retry.type='button';retry.hidden=true;
status.append(label,cancel,retry);document.querySelector('.dashboard-filter-panel').append(status);
cancel.addEventListener('click',()=>{cancelled=true;indexing?.abort();cancel.disabled=true;label.textContent='Остановка подготовки данных…';});
retry.addEventListener('click',()=>{
 if(!snapshot)window.clearDesktopNotice?.();
 return refresh().catch(error=>{if(!isIndexingStopped(error))O.notice(error?.message||String(error),true);});
});
function setPeriodInput(id,kind,date){
 const input=$(id);if(!input)return;
 const previous=input.value,oldType=input.dataset.periodType;
 input.type={day:'date',week:'week',month:'month',year:'number'}[kind]||'date';
 input.dataset.periodType=kind;
 input.min=kind==='year'?'1':'';input.max=kind==='year'?'9999':'';
 if(date!==undefined&&date!==null)input.value=window.nativePeriodSelection.fromIsoDate(date,kind);
 else if(oldType&&oldType!==kind){const iso=window.nativePeriodSelection.normalize(oldType,previous);input.value=iso?window.nativePeriodSelection.fromIsoDate(iso,kind):'';}
 // Programmatic value changes neither emit input events nor notify attribute observers.
 window.referenceCalendar?.syncField?.(input);
}
function activate(name){
 if(!['dashboard','changes','upload','groups','databases','storage'].includes(name))name='dashboard';
 const menu=$('managementNav'),returnFocus=menu.open&&menu.contains(document.activeElement);
 document.querySelectorAll('.tabs .tab').forEach(tab=>{const active=tab.dataset.view===name;tab.classList.toggle('active',active);if(active)tab.setAttribute('aria-current','page');else tab.removeAttribute('aria-current');});
 document.querySelectorAll('.view').forEach(view=>view.classList.toggle('active',view.id===name));
 $('managementToggle').classList.toggle('active',name==='upload'||name==='groups'||name==='databases'||name==='storage');
 menu.open=false;if(returnFocus)$('managementToggle').focus();
 for(const fn of views.get(name)||[])Promise.resolve().then(()=>fn()).catch(error=>O.notice(error.message||String(error),true));
 O.redrawCharts(document,true);return name;
}
function request(value,overrides={}){
 if(!value||value.revision!==revision)throw Error('Данные изменились. Повторите расчёт.');
 return {revision,source:value.source,displayType:value.displayType,organizations:value.organizations.slice(),selectedNames:window.analysisSummary.workSelection(value),query:{method:'range',from:value.from,to:value.to,percent:30,min_count:5,min_amount:1000,...overrides}};
}
let helpId=0;
function tableHelp(section,table,headers,help){
 const note=el('div',null,'table-header-help muted small'),message=el('span'),close=el('button','Закрыть','text-button');
 note.id='table-header-help-'+(++helpId);note.hidden=true;
 message.setAttribute('role','status');close.type='button';note.append(message,' ',close);
 table.parentElement.before(note);
 let active=null;
 function hide(){
  if(!active)return;
  const opener=active;active=null;opener.setAttribute('aria-expanded','false');
  note.hidden=true;opener.focus();
 }
 close.addEventListener('click',hide);
 for(const [i,th] of Array.from(table.tHead.rows[0].cells).entries()){
  if(!help[i])continue;
  const heading=el('span',null,'table-heading-content'),label=el('span',null,'table-heading-label');
  label.append(...th.childNodes);
  const button=el('button','?','table-help-button');
  button.type='button';button.setAttribute('aria-label','Пояснение: '+headers[i]);
  button.setAttribute('aria-controls',note.id);button.setAttribute('aria-expanded','false');
  button.addEventListener('click',()=>{
   if(active===button){hide();return;}
   active?.setAttribute('aria-expanded','false');active=button;
   message.textContent=headers[i]+'. '+help[i];note.hidden=false;button.setAttribute('aria-expanded','true');
  });
  heading.append(label,button);th.append(heading);
 }
 section.addEventListener('keydown',event=>{
  if(event.key!=='Escape'||event.defaultPrevented||!active)return;
  const nested=event.target.closest('details[open]');
  if(nested&&section.contains(nested))return;
  event.preventDefault();event.stopPropagation();hide();
 });
}
function table(root,metric,caption,headers,rows,options={}){
 const showHelp=options.headerHelp?.some(Boolean);
 O.makeTable(root,metric,caption,headers,rows,showHelp?{...options,headerHelp:[]}:options);
 const section=root.lastElementChild,table=section.querySelector('table');
 if(table.caption)table.caption.classList.add('sql-caption-source');
 if(showHelp)tableHelp(section,table,headers,options.headerHelp);
}
const originalCsv=O.tableCsvButton;
// Original makeTable calls this binding. Native exports capture the whole SQL query.
tableCsvButton=function(root,title,metric,caption,headers,rows,context,unit){
 if(context?.unavailable)return;
 if(typeof context?.pageCurrent==='function'){
  originalCsv(root,title+' — текущая страница',metric,caption,headers,rows,context.metadata,unit);
  const action=root.lastElementChild;
  action.hidden=false;
  action.textContent='Скачать CSV страницы';
  action.setAttribute('aria-label','Скачать CSV страницы: '+title);
  action.title='Скачать строки текущей страницы в CSV';
  action.addEventListener('click',event=>{
   if(!action.isConnected||!context.pageCurrent())event.stopImmediatePropagation();
  },true);
  if(!context.export)return;
 }
 if(context&&typeof context.export==='function'){
  const button=el('button','Скачать CSV','button secondary');button.hidden=!context.visible;button.type='button';
  button.addEventListener('click',async()=>{if(button.disabled)return;button.disabled=true;const finish=window.exportHint?.(button);try{await context.export();}catch(error){O.notice(error.message||String(error),true);}finally{finish?.();button.disabled=false;}});root.append(button);return;
 }
 const allRows=context?.allRows===true;
 originalCsv(root,allRows?title:title+' — текущая страница',metric,caption,headers,rows,
  allRows?context.metadata:Array.isArray(context)?context:null,unit);
};
// WebView2 can dispatch beforeprint after window.print() returns. In that
// case the explicit table still owns this one print, while its view is current.
let pendingTablePrint=null;
function clearTablePrint(){pendingTablePrint=null;}
function consumeTablePrint(){
 const current=pendingTablePrint;
 clearTablePrint();
 return current?.()??false;
}
function addTablePrint(host,title,caption,headers,rows,isCurrent,{label,full=false,tableClass}={}){
 const button=el('button',label||'Печать текущей страницы','button secondary');button.hidden=!label;button.type='button';
 button.addEventListener('click',()=>{
  if(button.isConnected===false||!isCurrent())return;
  const report=$('printReport'),table=el('table',null,tableClass),head=el('thead'),header=el('tr'),body=el('tbody');
  for(const label of headers){const cell=el('th',label);cell.scope='col';header.append(cell);}
  head.append(header);
  for(const values of rows){
   const row=el('tr');
   for(const value of values)row.append(el('td',String(value?.textContent??value??'—')));
   body.append(row);
  }
  table.append(head,body);
  report.replaceChildren(el('h1',title),el('p',full?caption:caption+' · текущая страница'),table);
  const mine=generation;
  pendingTablePrint=()=>mine===generation&&button.isConnected&&!button.closest('[hidden]')&&report.contains(table)&&isCurrent();
  report.hidden=false;
  try{window.print();}catch(error){clearTablePrint();throw error;}finally{report.hidden=true;}
 });
 (host.lastElementChild??host).append(button);
}
async function notify(value){
 const failures=[];
 for(const listener of snapshots){
  try{await listener(value);}
  catch(error){
   if(value!==null)throw error;
   // Every section must get the invalidation, even if an earlier section fails.
   failures.push(error);
  }
 }
 if(failures.length)throw failures[0];
}
async function refresh(){
 if(refreshing)return refreshing;
 const mine=++generation;cancelled=false;revision=null;snapshot=null;scope=null;
 cancel.hidden=false;cancel.disabled=false;retry.hidden=true;label.textContent='Открытие SQLite…';
 refreshing=(async()=>{
  let initialResetComplete=false;
  try{
   await notify(null);
   initialResetComplete=true;
   const performance=window.performance;
   const firstPreparation=performance&&!performance.getEntriesByName('analiz-startup-indexing','measure').length;
   const bootstrapStarted=firstPreparation?performance.now():null;
   const next=await api.nativeSettingsBootstrap();
   if(!Number.isSafeInteger(next.revision)||next.revision<0||!Array.isArray(next.org_names))throw Error('Некорректная ревизия SQLite.');
   const indexStarted=firstPreparation?performance.now():null;
   const rev=next.revision;let processed=0;
   for(const kind of ['day','week','month']){
    if(api.nativeAnalysisIndexType){
     checkIndexing(mine);
     const controller=new AbortController();indexing=controller;
     try{
      const count=await api.nativeAnalysisIndexType(rev,kind,controller.signal,n=>{
       if(indexing===controller&&!cancelled&&mine===generation&&Number.isSafeInteger(n)&&n>=0)
        label.textContent='Подготовлено отчётов: '+(processed+n);
      });
      if(!Number.isSafeInteger(count)||count<0||!Number.isSafeInteger(processed+count))throw Error('Некорректное число подготовленных отчётов.');
      processed+=count;
     }catch(error){if(controller.signal.aborted)throw new IndexingStopped();throw error;}
     finally{indexing=null;}
     checkIndexing(mine);
     label.textContent='Подготовлено отчётов: '+processed;
     continue;
    }
    // Keep cancellation responsive on small databases and amortize IPC on large ones.
    const pageSize=next.reports>=256?256:20;
    let after=null;
    do{
     checkIndexing(mine);
     const part=await api.nativeAnalysisIndexPage(rev,kind,after,pageSize);
     if(!part||!Number.isSafeInteger(part.processed)||part.processed<0||part.processed>pageSize||!part.done&&(!part.next||part.processed!==pageSize))throw Error('Некорректная порция подготовки данных.');
     processed+=part.processed;label.textContent='Подготовлено отчётов: '+processed;
     after=part.done?null:part.next;
    }while(after);
   }
   checkIndexing(mine);
   await api.nativeAnalysisIndexSettings(rev);
   checkIndexing(mine);
   if(firstPreparation){
    performance.measure('analiz-startup-bootstrap',{start:bootstrapStarted,end:indexStarted});
    performance.measure('analiz-startup-indexing',{start:indexStarted});
   }
   state.settings.orgNames=next.org_names.slice();
   const selected=[...state.selectedOrganizations].filter(name=>next.org_names.includes(name));
   state.selectedOrganizations=new Set(selected.length?selected:next.org_names);
   revision=rev;snapshot=next;
   label.textContent=(window.sharedWorkspace?.state?.mode==='shared'?'Общая база SQLite':'Локальная база SQLite')+'. Отчётов: '+next.reports;
   retry.textContent='Обновить данные';
   cancel.hidden=true;retry.hidden=false;
   await notify(next);
   return next;
  }catch(error){
   revision=null;snapshot=null;scope=null;
   const stopped=isIndexingStopped(error);
   label.textContent=stopped?'Подготовка остановлена':
    (window.sharedWorkspace?.state?.mode==='shared'?'Общая база недоступна. ':'Данные недоступны. ')+(error?.message||String(error));
   retry.textContent=stopped?'Продолжить':'Обновить данные';
   cancel.hidden=true;retry.hidden=false;
   if(initialResetComplete){
    try{await notify(null);}
    catch{console.warn('Не удалось сбросить состояние всех разделов после ошибки обновления данных.');}
   }
   throw error;
  }finally{refreshing=null;}
 })();
 return refreshing;
}
// A new checkout can have the same SQLite revision as the previous workspace.
async function refreshWorkspace(){
 window.clearDesktopNotice?.();
 if(refreshing){
  indexing?.abort();
  ++generation;revision=null;snapshot=null;scope=null;
  await refreshing.catch(()=>{ /* The superseded read can reject its obsolete token. */ });
 }
 return refresh();
}
function init(){
 O.initTheme();O.initChartTooltip();
 document.addEventListener('pointerdown',clearTablePrint,true);
 document.addEventListener('keydown',clearTablePrint,true);
 document.querySelectorAll('.tabs .tab').forEach(tab=>tab.addEventListener('click',()=>activate(tab.dataset.view)));
 $('reportsShortcut').addEventListener('click',()=>activate('upload'));
 $('sampleBtn').addEventListener('click',()=>{activate('upload');$('excelFile').click();});
 document.addEventListener('click',event=>{const menu=$('managementNav');if(menu.open&&!menu.contains(event.target))menu.open=false;});
 document.addEventListener('keydown',event=>{if(event.key==='Escape'&&$('managementNav').open){$('managementNav').open=false;$('managementToggle').focus();}});
 activate('dashboard');
}
const U={api,state,$,el,notice:O.notice,fmt:O.fmt,table,tableHelp,addTablePrint,consumeTablePrint,drawChart:O.drawChart,drawDepartments:O.drawDepartments,setPeriodInput,range:(...args)=>window.nativePeriodSelection.range(...args),request,refresh,refreshWorkspace,isIndexingStopped,activate,init,
 get revision(){return revision;},get snapshot(){return snapshot;},get scope(){return scope;},get generation(){return generation;},
 onSnapshot(fn){snapshots.add(fn);return()=>snapshots.delete(fn);},onView(name,fn){if(!views.has(name))views.set(name,new Set());views.get(name).add(fn);},
 onScope(fn){scopes.add(fn);},publishScope(value){scope=value;for(const fn of scopes)fn(value);},isCurrent(value){return revision!==null&&value===revision;}};
window.unifiedUI=Object.freeze(U);
window.nativeWorkspaceRefresh=async minimumRevision=>{
 const workspace=()=>window.sharedWorkspace?.state?.workspace_token;
 const expected=workspace();
 try{
  let next=await refresh();
  if(Number.isSafeInteger(minimumRevision)&&next.revision<minimumRevision&&workspace()===expected)
   next=await refresh();
  return workspace()===expected&&(!Number.isSafeInteger(minimumRevision)||next.revision>=minimumRevision);
 }catch{return false;}
};
})();
