/* One filter scope for the two reference screens and the native SQL detail tabs. */
(function(){
'use strict';
const C=window.referenceCalendar,UI=window.unifiedUI;
const kinds=['day','week','month','year'];
const baselines=[['prev','Предыдущий равный период'],['prevWeek','Прошлая неделя'],['prevMonth','Прошлый месяц'],['year','Тот же период год назад'],['custom','Свой период…']];
const plural=new Intl.PluralRules('ru');
const panel=document.getElementById('reportShell');
const one=selector=>panel.querySelector(selector),many=selector=>[...panel.querySelectorAll(selector)];
const make=(tag,text)=>{const el=document.createElement(tag);if(text!==undefined)el.textContent=text;return el;};
const button=(text,fn)=>{const el=make('button',text);el.type='button';el.onclick=fn;return el;};
const validRange=(lo,hi)=>C.valid(lo)&&C.valid(hi)&&lo<=hi;
const interval=(lo,hi)=>!validRange(lo,hi)?'—':lo===hi?C.stamp(lo):(lo.slice(0,4)===hi.slice(0,4)?C.stamp(lo).slice(0,5):C.stamp(lo))+' — '+C.stamp(hi);
const longDate=new Intl.DateTimeFormat('ru',{day:'numeric',month:'long',year:'numeric',timeZone:'UTC'});
const shortDate=new Intl.DateTimeFormat('ru',{day:'numeric',month:'long',timeZone:'UTC'});
function rangeCaption(lo,hi,includeYear=true){
 const format=includeYear?longDate:shortDate;
 return format.formatRange(C.dateOf(lo),C.dateOf(hi)).replace(/\s*г\.$/,'');
}
const duration=n=>{return n+' '+({one:'день',few:'дня',many:'дней',other:'дня'}[plural.select(n)])+' · дата «По» включительно';};
const today=()=>{const d=new Date();return C.dateAt(d.getFullYear(),d.getMonth(),d.getDate());};
let initialized=false,scope=null,revision=null,snapshot=null,latestDay=null,lastTicket=0,userDates=false,syncFields=null;
let refreshOpenWorkPicker=null;
let workspaceKey=null,presetTicket=0,openingFilters=null;
let orgs=new Set(),orgNames=[],allOrgs=true,allNames=true,nameRows=new Map(),excludedGroups=new Map(),nameCount=0,metric='amount',workCounts=null;
let chartGroupDetails=false;
let workCountTicket=0,workCountNotice='';
let kind='week',sourceId=null,sources=[],mode='range',rule='prev',custom=null,customEnd=null,from,to;
let boundsPending=false,boundsFailed=false,nameMetadata=null,boundsOptions=null,appliedBoundsKey=null;
const scopedData=id=>Object.freeze({source_id:id});
const scopedWorkspace=()=>window.sharedWorkspace?.state?.daily_source_filters===true;
const dataName=id=>sources.find(source=>source.id===id)?.name||'Общий итог';
let dateTicket=0,dateOpener=null,dateDelay=null,boundsDelay=null;
function dateFeedback(text,anchor){
 const feedback=one('[data-date-feedback]');
 feedback.hidden=!text;feedback.textContent=text;
 if(anchor){
  anchor.setAttribute('aria-describedby','referencePeriodStatus dateFeedback');
  anchor.closest?.('.report-date-card')?.append?.(feedback);
 }
}
function finishDateRead(message=''){
 if(dateDelay!==null){clearTimeout(dateDelay);dateDelay=null;}
 if(dateOpener){
  dateOpener.removeAttribute('aria-busy');
  dateFeedback(message,dateOpener);
  dateOpener=null;
 }
}
const detailPanels=['chartPanel','structurePanel','comparison','usualPanel','regularityPanel','overviewPanel','changes'];
function filterPeriod(value,unit=kind){return C.period(value,unit);}
function reportBounds(options){
 if(!C.valid(options?.min)||!C.valid(options.max))return null;
 const lo=filterPeriod(options.min)[0];
 const hi=filterPeriod(options.max)[1]||filterPeriod(C.day(options.max,-7))[1];
 return validRange(lo,hi)?{lo,hi}:null;
}
// Only this snapshot owns these small reads. Never retain a rejected request
// or let a response from a replaced workspace repopulate the new cache.
function boundedReads(limit){
 const entries=new Map();
 function drop(key){
  const entry=entries.get(key);
  entries.delete(key);
  entry?.controller?.abort();
 }
 function read(key,load){
  const hit=entries.get(key);
  if(hit){
   entries.delete(key);entries.set(key,hit);
   return hit;
  }
  if(entries.size===limit)drop(entries.keys().next().value);
  const entry={controller:new AbortController()};
  entries.set(key,entry);
  entry.pending=(async()=>{
   try{
    entry.value=await load(entry.controller.signal);
    return entry.value;
   }catch(error){
    if(entries.get(key)===entry)entries.delete(key);
    throw error;
   }finally{entry.controller=null;}
  })();
  return entry;
 }
 return {read,peek:key=>entries.get(key)?.value,clear:()=>{for(const key of entries.keys())drop(key);}};
}
const boundaries=boundedReads(4),workPages=boundedReads(4),workSelections=boundedReads(4);
let workView=null,snapshotEpoch=0,snapshotToken=null;
const workspaceToken=()=>window.sharedWorkspace?.state?.workspace_token;
function boundsKey(){
 return JSON.stringify([workspaceToken(),revision,sourceId,[...orgs].sort()]);
}
function dailyBounds(){
 const request={revision,data:scopedData(sourceId),organizations:[...orgs]};
 return boundaries.read(boundsKey(),async signal=>{
  const result=await UI.api.nativeDailyBounds(request,signal);
  if(result?.revision!==request.revision||result.data?.source_id!==request.data.source_id)
   throw Error('Периоды получены для другого выбора данных.');
  const {first_day:min,last_day:max,sources}=result;
  if(!Array.isArray(sources)||!(min===null&&max===null)&&!validRange(min,max))throw Error('Некорректные границы периодов.');
  return {min,max,sources};
 });
}
function activeBounds(){
 if(!scopedWorkspace())return boundsOptions;
 if(!orgs.size)return null;
 const key=boundsKey();
 return appliedBoundsKey===key?boundsOptions:boundaries.peek(key);
}
let periodTicket=0,appliedPlan=null,plan=null,periodPending=null;
function periodInput(){
 const options=activeBounds();
 const bounds=validRange(options?.min,options?.max)?{from:options.min,to:options.max}:null;
 return {kind,current:{from,to},rule,custom,customEnd,bounds};
}
function baseRange(){return [plan?.base.from,plan?.base.to];}
function withPeriods(accept){
 const request=periodInput(),key=JSON.stringify(request),mine=++periodTicket;
 if(!boundsFailed)one('[data-retry-periods]').hidden=true;
 if(plan?.key===key)return accept(plan);
 const token=workspaceToken();
 const current=()=>mine===periodTicket&&token===workspaceToken();
 const fail=error=>{
  if(!current())return;
  plan=null;
  one('[data-retry-periods]').hidden=false;
  if(draftStart)one('[data-apply-filters]').disabled=true;
  else {scope=null;window.referenceResults.refresh(null);}
  if(validRange(from,to))paint();
  UI.notice(window.analizUserError?.(error)||error.message||String(error),true);
 };
 if(periodPending?.key!==key||periodPending.token!==token){
  const pending={key,token,read:UI.api.nativeFilterPeriods(request)};
  periodPending=pending;
  const done=()=>{if(periodPending===pending)periodPending=null;};
  pending.read.then(done,done);
 }
 return periodPending.read.then(result=>{
  if(!current())return;
  // Opening a calendar can finish a simultaneous bounds read for this draft.
  if(key!==JSON.stringify(periodInput()))return withPeriods(accept);
  if(!validRange(result?.base?.from,result?.base?.to))return fail(Error('Некорректный ответ календаря.'));
  plan={...result,key};
  return accept(plan);
 },fail);
}
function dates(start,end=start){
 const lo=filterPeriod(start)[0],hi=filterPeriod(mode==='single'?start:end)[1];
 if(!C.valid(lo)||!C.valid(hi)||lo>hi)return false;
 from=lo;to=hi;return true;
}
function shift(direction){
 if(!snapshot||boundsPending||boundsFailed)return;
 return withPeriods(resolved=>{
  const target=direction===1?resolved.next:resolved.previous;
  if(!target){UI.notice('Достигнута граница загруженных отчётов.',true);return;}
  from=target.from;to=target.to;userDates=true;
  return stage();
 });
}
async function chooseDate(target,anchor){
 if(!snapshot||boundsPending||boundsFailed){
  dateFeedback(boundsFailed?'Не удалось загрузить периоды. Повторите загрузку.':'Загрузка периодов. После завершения откройте календарь повторно.',anchor);
  return;
 }
 if(dateOpener===anchor)return;
 if(snapshotToken!==workspaceToken()||revision!==UI.revision){
  dateFeedback('Данные изменились. После загрузки откройте календарь повторно.',anchor);
  return;
 }
 finishDateRead();dateFeedback('',anchor);
 const periodKey=()=>JSON.stringify([kind,mode,rule,custom,customEnd,from,to,sourceId]);
 const mine=++dateTicket,opened=snapshot,openedDraft=draftStart,openedPeriod=periodKey();
 const openedOrgs=orgs,token=workspaceToken();
 const currentFilters=()=>mine===dateTicket&&snapshot===opened&&draftStart===openedDraft&&periodKey()===openedPeriod&&
  orgs===openedOrgs&&token===workspaceToken()&&revision===UI.revision&&!boundsPending&&!boundsFailed;
 const [baseStart,baseEnd]=baseRange();
 const selected=(target==='base'?baseStart:target==='baseEnd'?baseEnd:target==='end'?to:from)||from;
 let options=activeBounds();
 try{
  if(scopedWorkspace()&&orgs.size&&!options){
   dateOpener=anchor;anchor.setAttribute('aria-busy','true');
   dateDelay=setTimeout(()=>{
    if(currentFilters())dateFeedback('Проверяем доступные даты…',anchor);
   },200);
   options=await dailyBounds().pending;
  }
 }catch(error){
  if(mine===dateTicket)finishDateRead(currentFilters()?'Не удалось прочитать периоды. '+(window.analizUserError?.(error)||error.message)+' Откройте календарь повторно.':'Периоды изменились. Откройте календарь повторно.');
  return;
 }
 if(mine===dateTicket)finishDateRead(currentFilters()?'':'Периоды изменились. Откройте календарь повторно.');
 if(!currentFilters())return;
 const bounds=reportBounds(options);
 const current=bounds?(selected<bounds.lo?bounds.lo:selected>bounds.hi?bounds.hi:selected):selected;
 const inBounds=value=>!bounds||value>=bounds.lo&&value<=bounds.hi;
 const base=target==='base'||target==='baseEnd';
 const range=mode==='range'?{
  // Preview the existing equal-day base rule. The native plan is authoritative.
  baseDays:base&&validRange(from,to)?(C.dateOf(to)-C.dateOf(from))/86400000+1:null,
  from:base?baseStart:from,to:base?baseEnd:to,boundary:target==='end'||target==='baseEnd'?'end':'start',
  apply(lo,hi,allowOutside,onlyStart=false,onlyEnd=false){
   if(!currentFilters()){UI.notice('Периоды изменились. Откройте календарь повторно.',true);return;}
   if(!validRange(lo,hi)||!allowOutside&&(!onlyEnd&&!inBounds(lo)||!onlyStart&&!inBounds(hi)))return;
   // An automatic equal-day comparison can start mid-month. Editing just
   // its last date must not silently round the untouched start down.
   const first=base&&onlyEnd?baseStart:filterPeriod(lo)[0],last=filterPeriod(hi)[1];
   if(!validRange(first,last))return;
   if(base){rule='custom';custom=first;customEnd=onlyStart?null:last;}
   else {from=first;to=last;userDates=true;}
   return stage();
  }
 }:null;
 C.open({anchor,range,title:target==='base'?'Начало базового периода':target==='baseEnd'?'Конец базового периода':mode==='single'?'Период':target==='start'?'Начало диапазона':'Конец диапазона',unit:kind,initial:current,allowed:{has:inBounds},outsideLabel:bounds?'Показать даты без отчётов':null,spanFor:filterPeriod,apply(value,_unit,_weekStart,allowOutside){
  if(!currentFilters()){UI.notice('Периоды изменились. Откройте календарь повторно.',true);return;}
  if(!C.valid(value)||!allowOutside&&!inBounds(value))return;
  if(target==='base'){rule='custom';custom=filterPeriod(value)[0];customEnd=null;}
  else if(target==='baseEnd'){
   const start=baseRange()[0],end=filterPeriod(value)[1];
   if(!validRange(start,end)){UI.notice('Укажите начало базы и выберите конец не раньше него.',true);return;}
   rule='custom';custom=start;customEnd=end;
  }else {
   userDates=true;
   if(target==='end')dates(value<from?value:from,value);
   else dates(value,value>to?value:to);
  }
  return stage();
 }});
}
function paint(lo,hi){
 const range=mode==='range',caption=interval(from,to),hasBase=validRange(lo,hi);
 one('[data-period-selection]').value=kind+':'+mode;
 one('.report-dates').classList.toggle('single-date',!range);
 for(const key of ['[data-start-label]','[data-base-start-label]'])one(key).textContent=range?'С':'Период';
 for(const key of ['[data-end-field]','[data-base-end-field]','[data-base-duration]','.period-duration'])one(key).hidden=!range;
 const current=one('[data-date=start]'),end=one('[data-date=end]');
 current.textContent=range?C.stamp(from):caption;
 end.textContent=C.stamp(to);current.setAttribute('aria-label',(range?'Начало диапазона':'Выбрать период')+', '+current.textContent);end.setAttribute('aria-label','Конец диапазона, '+end.textContent);
 one('.period-duration').textContent=range&&plan?duration(plan.days):'';
 const baseStart=one('[data-base-start]'),baseEnd=one('[data-base-end]');
 baseStart.textContent=range?C.stamp(lo):interval(lo,hi);baseEnd.textContent=C.stamp(hi);
 baseStart.setAttribute('aria-label','Начало базового периода: '+C.stamp(lo)+'. Выбрать другую дату');
 baseEnd.setAttribute('aria-label','Конец базового периода: '+C.stamp(hi)+'. Выбрать другую дату');
 one('[data-base-duration]').textContent=range&&hasBase?duration(plan.baseDays):'';
 const {days=0,months=0}=plan||{};
 const units={day:[days,'дн.'],week:[days/7,'нед.'],month:[months,'мес.'],year:[months/12,'г.']};
 const offset=kind==='month'||kind==='year'?units[kind].join(' '):days+' '+({one:'день',few:'дня',many:'дней',other:'дня'}[plural.select(days)]);
 one('[data-shift-caption]').textContent='Сдвиг на '+offset;
 one('.filter-shift-note').textContent=rule==='custom'?'Начало периода сравнения задано вручную.':'Сравнение сдвигается автоматически вместе с выбранным периодом.';
 for(const arrow of many('[data-shift]')){
  arrow.title='Сдвинуть '+(arrow.dataset.shift==='1'?'вперёд':'назад')+' на '+units[kind].join(' ');
  arrow.setAttribute('aria-label',arrow.title);
 }
 one('[data-compare]').value=rule;
 one('[data-measure]').value=metric;
 one('[data-clear-one=compare]').hidden=rule==='prev';
 one('[data-clear-one=source]').hidden=sourceId===null;
 one('[data-clear-one=works]').hidden=allNames&&!excludedGroups.size;
 one('[data-clear-one=orgs]').hidden=allOrgs;
 one('#referenceData').textContent=dataName(sourceId);
 one('#referenceData').setAttribute('aria-label','Данные: '+dataName(sourceId));
 one('[data-pick=orgs]').textContent=orgs.size===1?[...orgs][0]:allOrgs&&orgs.size?'Все ('+orgs.size+')':'Выбрано '+orgs.size+' из '+orgNames.length;
 const workFilter=one('[data-pick=works]');
 const stagedWorks=draftStart&&!sameWorkSelection(draftStart);
 const allLabel=excludedGroups.size?excludedLabel(excludedGroups):'Все работы и группы';
 workFilter.textContent=stagedWorks?(allNames?allLabel:'Выбрано позиций: '+nameRows.size):workCountNotice||(workCounts
  ? window.analysisSummary.workSelectionText({selected:allNames&&!excludedGroups.size?workCounts.total:workCounts.selected,total:workCounts.total})
  : allNames?allLabel:'Выбрано '+nameRows.size+' из '+nameCount);
 const currentCaption=rangeCaption(from,to);
 one('.filter-current-period').textContent='Период: '+currentCaption;
 const sameYear=hasBase&&lo.slice(0,4)===hi.slice(0,4)&&lo.slice(0,4)===from.slice(0,4)&&lo.slice(0,4)===to.slice(0,4);
 const summary=[allOrgs?'Все подразделения':'Подразделений '+orgs.size+' из '+orgNames.length];
 if(allNames)summary.push(excludedGroups.size?'В аналитике исключено групп: '+excludedGroups.size:'Все работы');
 if(sourceId)summary.push(dataName(sourceId));
 if(metric==='count')summary.push('количество');
 if(!allNames)summary.push('в аналитике: '+(nameRows.size===1?[...nameRows.values()][0].name:'выбрано позиций '+nameRows.size));
 one('.filter-summary').textContent='Сравнение: '+(hasBase?rangeCaption(lo,hi,!sameYear):'период не выбран')+'\u00a0·\u00a0'+summary.join(', ');
 const note=one('.period-length-note');note.hidden=!hasBase||plan.baseDays===plan.days;note.textContent=note.hidden?'':'Интервалы разной длительности. Сравниваются итоги за каждый интервал.';
}
let appliedDetailScope,detailRequest=null;
function syncDetails(){
 if(boundsPending)return;
 const current=scope?.revision===UI.revision?scope:null;
 // Revisiting a tool keeps its local choices until a shared filter actually changes.
 if(current===appliedDetailScope)return;
 appliedDetailScope=current;
 const pending=window.unifiedAnalytics.applyReferenceScope(current);
 detailRequest=pending;
 if(pending?.then){
  const done=()=>{if(detailRequest===pending)detailRequest=null;};
  pending.then(done,done);
 }
 return pending;
}
function keepDetailMetrics(previous,current){
 if(!current||!previous||previous!==appliedDetailScope||previous.metric===current.metric)return false;
 // A summary-only change must not reset the user's independent chart choices,
 // restart an identical calculation, or replay it on returning to Details.
 if(!detailRequest&&!window.unifiedAnalytics?.displayedOverviewScope)return false;
 return JSON.stringify({...previous,metric:null})===JSON.stringify({...current,metric:null});
}
let draftStart=null,draftReset=false;
function filterState(){
 return {kind,sourceId,mode,rule,custom,customEnd,from,to,userDates,metric,orgs,allOrgs,allNames,nameRows,excludedGroups,chartGroupDetails};
}
function sameKeys(first,second){
 return first===second||first.size===second.size&&[...first.keys()].every(key=>second.has(key));
}
function sameWorkSelection(previous){
 return allNames===previous.allNames&&sameKeys(nameRows,previous.nameRows)&&sameKeys(excludedGroups,previous.excludedGroups);
}
function stage(){
 if(!draftStart)return publish();
 one('[data-apply-filters]').disabled=true;
 return withPeriods(paintDraft);
}
let heldDraft=null;
function dirtyDraft(){
 return Boolean(draftStart)&&(draftReset||Object.entries(filterState()).some(([key,value])=>{
  if(key==='userDates'||rule!=='custom'&&(key==='custom'||key==='customEnd'))return false;
  const previous=draftStart[key];
  return value instanceof Map||value instanceof Set?!sameKeys(value,previous):value!==previous;
 }));
}
function pauseDraft(){
 if(!draftStart)return;
 if(dirtyDraft())heldDraft={values:filterState(),reset:draftReset,scope};
 discardDraft();paint(...baseRange());
 if(heldDraft){
  const status=one('[data-filter-draft-status]');
  status.hidden=false;status.textContent='Есть неприменённые изменения. Откройте фильтры, чтобы применить или отменить их.';
 }
}
function resumeDraft(){
 draftStart??=filterState();
 if(!heldDraft)return;
 const saved=heldDraft;heldDraft=null;
 if(saved.scope!==scope){
  UI.notice('Выборка изменилась. Проверьте фильтры заново.',true);
  one('[data-filter-draft-status]').hidden=true;return;
 }
 ({kind,sourceId,mode,rule,custom,customEnd,from,to,userDates,metric,orgs,allOrgs,allNames,nameRows,excludedGroups,chartGroupDetails}=saved.values);
 draftReset=saved.reset;
 paintDraft();void stage();
}
function paintDraft(){
 if(!draftStart)return;
 const apply=one('[data-apply-filters]');
 paint(...baseRange());
 const unchanged=!dirtyDraft();
 one('[data-cancel-filters]').hidden=unchanged;
 apply.disabled=boundsPending||!snapshot||boundsFailed&&sourceId===draftStart.sourceId||unchanged;
 const status=one('[data-filter-draft-status]');
 status.hidden=apply.disabled;
 status.textContent=apply.disabled?'':'Нажмите «Применить», чтобы обновить результаты'+(!sameKeys(orgs,draftStart.orgs)&&orgs.size&&orgs.size<=3?' · '+[...orgs].join(', '):'');
}
function discardDraft(){
 if(!draftStart)return;
 ++periodTicket;plan=appliedPlan;
 if(plan&&!boundsFailed)one('[data-retry-periods]').hidden=true;
 ({kind,sourceId,mode,rule,custom,customEnd,from,to,userDates,metric,orgs,allOrgs,allNames,nameRows,excludedGroups,chartGroupDetails}=draftStart);
 draftStart=null;draftReset=false;one('[data-cancel-filters]').hidden=true;
 one('[data-apply-filters]').disabled=true;
 one('[data-filter-draft-status]').hidden=true;
}
function applyDraft(){
 if(!draftStart||one('[data-apply-filters]').disabled||!dirtyDraft())return;
 const reload=sourceId!==draftStart.sourceId||!sameKeys(orgs,draftStart.orgs)&&scopedWorkspace();
 if(draftReset)window.referenceResults.resetSelection?.();
 const worksChanged=!sameWorkSelection(draftStart);
 draftStart=null;draftReset=false;one('[data-cancel-filters]').hidden=true;
 one('[data-filter-draft-status]').hidden=true;
 if(!reload&&worksChanged)refreshWorkCount();
 one('[data-apply-filters]').disabled=true;
 if(!atSide())closeFilters(true);
 return reload&&snapshot?readBounds(snapshot,true):publish();
}
function publish(appliedInOverview=false){
 if(window.reportPicker&&!window.reportPicker.active)return;
 if(boundsPending)return;
 if(boundsFailed&&snapshot)return readBounds(snapshot);
 return withPeriods(()=>publishResolved(appliedInOverview));
}
function publishResolved(appliedInOverview){
 const [baseFrom,baseTo]=baseRange();
 const previous=scope;
 appliedPlan=plan;
 paint(baseFrom,baseTo);
 scope=revision===null?null:Object.freeze({revision,...(presetTicket?{presetTicket}:{}),type:'day',displayType:kind,source:'daily',overviewMode:mode,
  workspaceToken:window.sharedWorkspace?.state?.workspace_token,
  hasDailyReports:Boolean(latestDay),
  ...(scopedWorkspace()?{data:scopedData(sourceId),dataLabel:dataName(sourceId)}:{}),
  from,to,baseFrom,baseTo,
  displayFrom:from,displayTo:to,displayBaseFrom:baseFrom,displayBaseTo:baseTo,organizations:[...orgs],metric,
  allNames,chartGroupDetails,nameRows:[...nameRows.values()],selectedNames:[...nameRows.values()].map(row=>row.name),selectedKeys:[...nameRows.keys()],
  ...(excludedGroups.size?{excludedGroupKeys:[...excludedGroups.keys()],
   excludedGroupNames:Array.from(excludedGroups.values(),row=>row.name||null)}:{})});
 if(one('.filter-fold').open)draftStart=filterState();
 window.unifiedReports?.refreshCalendarScope?.(scope);
 const result=window.referenceResults.refresh(scope);
 // The overview can publish its own work selection without replaying every shared control.
 if((appliedInOverview===true&&window.referenceDetail?.active==='overviewPanel')||keepDetailMetrics(previous,scope))appliedDetailScope=scope;
 else if(detailPanels.includes(window.referenceDetail?.active))void syncDetails();
 return result;
}
function setMetric(value){
 if(value!=='amount'&&value!=='count'||scope&&metric===value&&!boundsFailed)return;
 metric=value;return publish();
}
function openImportedPeriod(range){
 if(window.reportPicker&&!window.reportPicker.active)return false;
 if(!range||range.kind!=='day'||!validRange(range.from,range.to))return false;
 discardDraft();
 kind='day';mode='range';rule='prev';custom=null;customEnd=null;userDates=true;
 from=range.from;to=range.to;
 return boundsPending&&snapshot?readBounds(snapshot,true):publish();
}
function excludedLabel(exclusions){return 'Исключено групп: '+exclusions.size;}
function countSelection(page,exclusions){
 const counts=page.work_counts;
 if(!exclusions.size||!counts)return counts;
 // A group still filters by key if a renamed label becomes unsuitable for
 // the positive name picker. Only show a count when every key was resolved.
 if(page.rows?.length!==exclusions.size)return null;
 return {total:counts.total,selected:counts.total-counts.selected};
}
function selectedWorkRows(){return allNames?excludedGroups:nameRows;}
function selectedWorks(keys){
 // This read is independent of dates and sources. The backend takes only
 // the workspace, revision and exact ordered selection of catalog keys.
 const key=JSON.stringify([workspaceToken(),revision,keys]);
 return workSelections.read(key,()=>UI.api.unifiedSelectedNameOptions(revision,keys)).pending;
}
function refreshWorkCount(){
 const mine=++workCountTicket,opened=snapshot,selection=selectedWorkRows(),exclusions=excludedGroups;
 workCountNotice='';
 if(!workCounts||!selection.size){
  if(workCounts)workCounts={...workCounts,selected:allNames?workCounts.total:0};
  return;
 }
 const label=one('[data-pick=works]'),keys=[...selection.keys()];
 label.textContent=workCountNotice='Подсчёт работ…';
 selectedWorks(keys).then(page=>{
  if(mine!==workCountTicket||opened!==snapshot)return;
  const counts=countSelection(page,exclusions);
  if(counts)workCounts=counts;
  workCountNotice=counts?'':exclusions.size?excludedLabel(exclusions):'Не удалось подсчитать работы';
  if(selectedWorkRows()===selection)label.textContent=workCountNotice||window.analysisSummary.workSelectionText(workCounts);
 }).catch(()=>{
  if(mine!==workCountTicket||opened!==snapshot)return;
  workCountNotice=exclusions.size?excludedLabel(exclusions):'Не удалось подсчитать работы';
  if(selectedWorkRows()===selection)label.textContent=workCountNotice;
 });
}
function updateWorks(everything,selection,exclusions,appliedInOverview,fromDialog){
 if(!fromDialog)discardDraft();
 allNames=everything;
 nameRows=everything?new Map():new Map(selection);
 excludedGroups=everything?exclusions:new Map();
 if(fromDialog&&draftStart)return stage();
 refreshWorkCount();
 return publish(appliedInOverview);
}
function setWorks(everything,selection,appliedInOverview=false,fromDialog=false,excludedGroupKeys=[]){
 const exclusions=new Map(excludedGroupKeys.map(key=>[key,excludedGroups.get(key)||{key}]));
 return updateWorks(everything,selection,exclusions,appliedInOverview,fromDialog);
}
function setOrganizations(values,fromDialog=false,includeFuture=null){
 if(!fromDialog)discardDraft();
 orgs=new Set(values.filter(x=>orgNames.includes(x)));
 allOrgs=includeFuture??orgs.size===orgNames.length;
 return fromDialog?stage():snapshot&&scopedWorkspace()?readBounds(snapshot,true):publish();
}
function close(box){box.closest('dialog')?.close();}
function listShell(title,anchor,described,initialSearch){
 const content=window.referenceDesktop.dialog(title,anchor);
 const box=make('div');box.className='filter-list-dialog';content.append(box);
 if(described)box.append(make('p',described));
 const actions=make('div'),list=make('div'),count=make('output'),pages=make('div');
 actions.className='filter-list-actions';list.className='filter-checkboxes';pages.className='filter-list-actions';
 box.append(count);
 let query;
 if(initialSearch!==undefined){
  query=make('input');query.type='search';query.value=initialSearch;query.id='referenceFilterQuery';
  const label=make('label','Поиск по названиям');label.className='filter-search-label';label.htmlFor=query.id;
  box.append(label,query);
  if(C.clearButton)actions.append(C.clearButton(query,'Очистить поиск работ'));
 }
 box.append(actions,list,pages);return {box,query,actions,list,count,pages};
}
function checkbox(list,text,checked,change,textClass){
 const label=make('label'),input=make('input');input.type='checkbox';input.checked=checked;
 const caption=make('span',text);if(textClass)caption.className=textClass;
 input.onchange=()=>change(input);label.append(input,caption);list.append(label);return input;
}
function chooseOrgs(anchor){
 const {box,actions,list,count}=listShell('Подразделения',anchor);
 const opened=snapshot,epoch=snapshotEpoch,names=orgNames,selected=new Set(orgs);
 // Restoring an unchecked box in an otherwise unchanged picker is a no-op.
 // Starting from “Снять выбор” builds an explicit list, even at full size.
 let includeFuture=allOrgs;
 const update=()=>count.textContent='Выбрано '+selected.size+' из '+names.length;
 const rows=names.map(name=>checkbox(list,name,selected.has(name),input=>{
  if(input.checked)selected.add(name);else selected.delete(name);
  update();
 }));
 function toggleAll(checked){
  includeFuture=checked;
  selected.clear();
  rows.forEach((input,i)=>{
   input.checked=checked;
   if(checked)selected.add(names[i]);
  });
  update();
 }
 const all=button('Выбрать все',()=>toggleAll(true));
 const none=button('Снять выбор',()=>toggleAll(false));
 actions.append(all,none);
 if(!rows.length)list.append(make('p','Список пуст.'));
 all.disabled=none.disabled=!rows.length;
 const apply=button('Применить',()=>{
  if(!opened||opened!==snapshot||epoch!==snapshotEpoch||snapshotToken!==workspaceToken()||revision!==UI.revision){
   UI.notice('Данные изменились. Откройте выбор повторно.',true);close(box);return;
  }
  close(box);setOrganizations([...selected],true,includeFuture&&selected.size===names.length);
 });
 window.referenceDesktop.setDialogApply(apply);
 update();(rows[0]||apply).focus();
}
function chooseWorks(anchor){
 if(!snapshot||snapshotToken!==workspaceToken()||revision!==UI.revision){UI.notice('Данные изменились. Откройте выбор повторно.',true);return;}
 const opened=snapshot,epoch=snapshotEpoch,token=workspaceToken(),selected=new Map(nameRows),exclusions=new Map(excludedGroups);
 const context=JSON.stringify([boundsKey(),kind,mode,rule,from,to,custom,customEnd]);
 const saved=workView?.context===context?workView:null;
 const {box,query,actions,list,count,pages}=listShell('Работы и группы',anchor,'Выбор применяется к подробной аналитике и итогам по выборке в сводке. Общие итоги и «Анализ изменений» охватывают все работы выбранных подразделений. Для поиска работы в изменениях используйте поле над таблицей.',saved?.query??'');
 query.placeholder='Найти работу';query.setAttribute('aria-label',query.placeholder);list.dataset.sqlScrollHost='reference-work-options';
 let tableRows=null;
 if(window.referenceDetail?.active==='chartPanel'){
  const label=make('label','Строки таблицы по работам');
  label.className='filter-table-rows';
  tableRows=make('select');
  for(const [value,title] of [['groups','Итоги по группам'],['details','Работы внутри групп']]){
   const option=make('option',title);option.value=value;tableRows.append(option);
  }
  tableRows.value=chartGroupDetails?'details':'groups';
  label.append(tableRows);box.prepend(label);
 }
 let everything=allNames,rows=[],index=0,ticket=0,matchingTotal=0,hasUnselectable=false,fullList=saved?.fullList??false;
 const limit=50,entries=new WeakMap(),omission=make('p'),selectionProblem=statusLine('');
 const individualHint=statusLine('Чтобы выбрать отдельные работы, нажмите «Снять выбор», затем отметьте нужные строки.');
 individualHint.hidden=selectionProblem.hidden=true;
 box.append(individualHint,selectionProblem);
 let branchId=0,searchTimer=null,loadingTimer=null,view=null;
 const dialog=box.closest('dialog');
 const open=()=>box.isConnected&&dialog?.open!==false;
 const current=()=>open()&&epoch===snapshotEpoch&&opened===snapshot&&token===workspaceToken()&&opened?.revision===UI.revision;
 list.onscroll=()=>{if(current()&&view)view.scrollTop=list.scrollTop;};
 function stopLoading(){
  if(loadingTimer!==null){clearTimeout(loadingTimer);loadingTimer=null;}
  list.removeAttribute('aria-busy');
  list.inert=false;
 }
 function cancelSearch(){
  ++ticket;
  stopLoading();
  if(searchTimer!==null){clearTimeout(searchTimer);searchTimer=null;}
 }
 dialog?.addEventListener?.('close',()=>{
  cancelSearch();
  if(refreshOpenWorkPicker===onSnapshotChange)refreshOpenWorkPicker=null;
 },{once:true});
 let countTicket=0;
 const update=()=>{
  const mine=++countTicket;
  const allText=exclusions.size?excludedLabel(exclusions):'Выбраны все работы и группы';
  if(!workCounts){count.textContent=everything?allText:'Во всём списке выбрано '+selected.size+' из '+nameCount;return;}
  const format=window.analysisSummary.workSelectionText;
  const keys=[...(everything?exclusions:selected).keys()];
  if(!keys.length){count.textContent=format({selected:everything?workCounts.total:0,total:workCounts.total});return;}
  count.textContent='Подсчёт работ…';
  const fallback=exclusions.size?allText:'Не удалось подсчитать работы';
  selectedWorks(keys).then(page=>{
   if(mine!==countTicket||!current())return;
   const counts=countSelection(page,exclusions);
   count.textContent=counts?format(counts):fallback;
  }).catch(()=>{if(mine===countTicket&&current())count.textContent=fallback;});
 };
 const all=button('Выбрать все',()=>{
  if(!current())return;
  selectionProblem.hidden=true;
  if(!query.value.trim()){everything=true;selected.clear();exclusions.clear();}
  else if(everything){for(const row of rows)exclusions.delete(row.key);}
  else{const added=new Map(selected);for(const row of rows)added.set(row.key,row);if(added.size>limit){UI.notice('Можно выбрать до 50 отдельных работ или все работы.',true);return;}for(const row of rows)selected.set(row.key,row);}
  updateSelection();
 });
 const clear=button('Снять выбор',()=>{
  if(!current())return;
  selectionProblem.hidden=true;
  if(query.value.trim()&&!everything){for(const row of rows)selected.delete(row.key);}else{everything=false;selected.clear();exclusions.clear();}
  updateSelection();
 });
 const listing=button(fullList?'Сначала группы':'Показать весь список',()=>{
  if(!current())return;
  cancelSearch();
  fullList=!fullList;
  listing.textContent=fullList?'Сначала группы':'Показать весь список';
  selectionProblem.hidden=true;
  return load(0);
 });
 actions.append(all,clear,listing);
 const apply=button(draftStart?'Готово':'Применить',()=>{
  if(!current()){UI.notice('Данные изменились. Откройте выбор повторно.',true);close(box);return;}
  if(tableRows)chartGroupDetails=tableRows.value==='details';
  close(box);updateWorks(everything,selected,exclusions,false,true);
 });window.referenceDesktop.setDialogApply(apply);
 function statusLine(text){
  const message=make('p',text);
  message.setAttribute('role','status');
  return message;
 }
 function showStatus(text,action){
  individualHint.hidden=true;
  window.sqlRowScroll.reset(list);
  list.replaceChildren(statusLine(text));
  if(action)list.append(action);
 }
 function showLoading(keepPage=false){
  if(loadingTimer!==null)return;
  view=null;
  all.disabled=clear.disabled=apply.disabled=true;
  list.setAttribute('aria-busy','true');
  list.inert=keepPage;
  if(!keepPage){window.sqlRowScroll.reset(list);list.replaceChildren();}
  loadingTimer=setTimeout(()=>{
   if(current())list.append(statusLine('Загрузка списка…'));
  },220);
 }
 function onSnapshotChange(){
  if(!open()||current())return;
  cancelSearch();
  selectionProblem.hidden=true;
  all.disabled=clear.disabled=apply.disabled=query.disabled=listing.disabled=true;
  const reopen=button('Открыть список заново',()=>chooseWorks(anchor));
  reopen.disabled=!snapshot||boundsPending||boundsFailed;
  showStatus('Данные изменились. Откройте список заново.',reopen);
 }
 refreshOpenWorkPicker=onSnapshotChange;
 function updateSelection(){
  const search=Boolean(query.value.trim());
  const explicitOnly=search||nameCount>limit||matchingTotal<nameCount||hasUnselectable||Boolean(workCounts)||exclusions.size>0;
  all.disabled=search&&(everything?!rows.some(row=>exclusions.has(row.key)):!rows.length);
  clear.disabled=apply.disabled=false;
  const partialGroups=new Set([...exclusions.values()].flatMap(row=>row.ancestor_keys||[]));
  let hasLockedWorks=false;
  for(const input of list.querySelectorAll('input[type=checkbox]')){
   const row=entries.get(input);
   const inheritedSelection=row.ancestor_keys?.some(key=>selected.has(key));
   const inheritedExclusion=row.ancestor_keys?.some(key=>exclusions.has(key));
   input.checked=everything?!inheritedExclusion&&!exclusions.has(row.key):Boolean(inheritedSelection||selected.has(row.key));
   input.indeterminate=input.checked&&partialGroups.has(row.key);
   input.disabled=Boolean(inheritedExclusion||inheritedSelection||everything&&explicitOnly&&row.kind!=='group');
   if(input.disabled&&everything&&row.kind==='work'&&!inheritedExclusion)hasLockedWorks=true;
   if(inheritedExclusion)input.setAttribute('aria-description','Входит в исключённую группу');
   else if(inheritedSelection)input.setAttribute('aria-description','Входит в выбранную группу');
   else input.removeAttribute('aria-description');
  }
  individualHint.hidden=!hasLockedWorks;
  clear.textContent=search&&!everything?'Снять выбор с показанных':'Снять выбор';
  if(hasUnselectable)omission.textContent=everything
   ?'В общий итог входят также работы и группы с совпадающими или слишком длинными названиями.'
   :'Для индивидуального выбора доступны только работы и группы с уникальными названиями допустимой длины.';
  update();
 }
 function changeGroupExclusion(row,checked){
  if(checked){exclusions.delete(row.key);return;}
  const descendants=[...exclusions.values()].filter(entry=>entry.ancestor_keys?.includes(row.key));
  if(exclusions.size-descendants.length>=limit){
   selectionProblem.textContent='Можно исключить до 50 групп. Верните одну из исключённых групп, чтобы выбрать другую.';
   selectionProblem.hidden=false;
   return;
  }
  for(const entry of descendants)exclusions.delete(entry.key);
  exclusions.set(row.key,row);
 }
 function drawRows(host,batch,insideGroup=false){
  for(const row of batch){
   const group=row.kind==='group';
   // Older flat catalogs only support filtering by the whole group.
   if(insideGroup&&!opened.work_group_hierarchy){
    const member=make('p',row.name);member.className='work-picker-member';
    host.append(member);
    continue;
   }
   const line=row.has_children?make('div'):host;
   if(row.has_children){line.className='work-picker-row';host.append(line);}
   const input=checkbox(line,window.analysisSummary.itemLabel(row,true),false,field=>{
    if(!current())return;
    selectionProblem.hidden=true;
    if(everything&&group){
     changeGroupExclusion(row,field.checked);
     updateSelection();
     return;
    }
    if(everything){
     everything=false;
     for(const item of rows)selected.set(item.key,item);
    }
    if(field.checked&&selected.size===limit&&!selected.has(row.key)){
     field.checked=false;UI.notice('Можно выбрать до 50 отдельных работ или все работы.',true);return;
    }
    if(field.checked)selected.set(row.key,row);else selected.delete(row.key);
    updateSelection();
   },group?'work-group-option':null);
   entries.set(input,row);
   if(row.has_children)groupBranch(host,line,row);
  }
 }
 function groupBranch(host,line,row){
  const branch=make('div'),items=make('div'),footer=make('div');
  branch.id='work-picker-branch-'+(++branchId);branch.className='work-picker-branch';
  branch.hidden=true;branch.append(items,footer);host.append(branch);
  let requested=false;
  const toggle=button('›',()=>{
   branch.hidden=!branch.hidden;
   toggle.setAttribute('aria-expanded',String(!branch.hidden));
   if(!branch.hidden&&!requested)void read(0);
  });
  toggle.className='text-button work-picker-toggle';
  toggle.setAttribute('aria-controls',branch.id);
  toggle.setAttribute('aria-label','Состав группы «'+row.name+'»');
  toggle.setAttribute('aria-expanded','false');line.append(toggle);
  async function read(pageIndex,restoreFocus=false){
   if(!current()||!branch.isConnected)return false;
   requested=true;
   // Keep the current page in place while the pager is fetching its replacement.
   // Shrinking the branch here clamps the outer list's scroll position.
   if(!restoreFocus)items.replaceChildren(statusLine('Загрузка состава…'));
   try{
    const page=await UI.api.unifiedWorkPickerAtPage(opened.revision,'',pageIndex,row.key);
    if(!current()||!branch.isConnected)return false;
    items.replaceChildren();
    drawRows(items,page.rows,true);
    if(!page.rows.length)items.append(make('p','Нет доступных работ и подгрупп.'));
    if(page.total_rows>limit)window.sqlRowScroll.attach(items,{
     index:pageIndex,size:limit,count:page.rows.length,total:page.total_rows,
     controlsOnly:true,footer,label:'Страницы группы '+row.name,go:i=>read(i,true)
    });
    if(restoreFocus&&!branch.hidden){
     const zoom=list.currentCSSZoom||1;
     list.scrollTop+=(line.getBoundingClientRect().top-list.getBoundingClientRect().top)/zoom-list.clientTop;
     if(document.activeElement===document.body||branch.contains(document.activeElement))toggle.focus({preventScroll:true});
    }
    updateSelection();
    return true;
   }catch(error){
    if(current()&&branch.isConnected){
     if(restoreFocus)throw error;
     requested=false;window.sqlRowScroll.reset(items);
     items.replaceChildren(make('p','Не удалось открыть группу. '+(window.analizUserError?.(error)||error.message)),
      button('Повторить',()=>read(pageIndex)));
    }
    return false;
   }
  }
 }
 function draw(){
  list.replaceChildren();
  list.scrollTop=0;
  const search=Boolean(query.value.trim());
  all.textContent=search?(matchingTotal>limit?'Выбрать показанные':'Выбрать найденные'):'Выбрать все';
  if(hasUnselectable)list.append(omission);
  drawRows(list,rows);
  updateSelection();
  if(!rows.length){
   const empty=search?'Совпадений нет.':nameCount&&!fullList?'Нет доступных групп. Нажмите «Показать весь список» или введите название работы.':'Нет позиций для индивидуального выбора.';
   list.append(make('p',empty));
  }
  window.sqlRowScroll.attach(list,{index,size:limit,count:rows.length,total:matchingTotal,footer:pages,label:'Страницы списка работ',go:i=>{
   if(!current())return false;
   return load(i,true);
  }});
 }
 async function load(requested,keepPage=false,scrollTop=0){
  if(!current())return;
  const mine=++ticket;
  try{
   const term=query.value.trim();
   const key=JSON.stringify([context,fullList,term,requested,limit]);
   const read=workPages.read(key,async()=>{
    const page=fullList
     ?await UI.api.unifiedNameOptionsAtPage(opened.revision,term,requested,limit)
     :await UI.api.unifiedWorkPickerAtPage(opened.revision,term,requested);
    if(!Array.isArray(page?.rows)||page.rows.length>limit||!Number.isSafeInteger(page.total_rows)||
      page.total_rows<page.rows.length)throw Error('Некорректная страница списка работ.');
    return page;
   });
   if(!read.value)showLoading(keepPage);
   const page=read.value??await read.pending;
   if(mine!==ticket||!current())return;
   stopLoading();
   rows=page.rows;matchingTotal=page.total_rows;hasUnselectable=page.has_omitted_names===true;index=requested;draw();
   view=workView={context,query:query.value,index,fullList,scrollTop};
   list.scrollTop=scrollTop;
  }catch(error){
   if(mine===ticket&&current()){
    stopLoading();
    showStatus('Не удалось открыть список. '+(window.analizUserError?.(error)||error.message),
     button('Повторить загрузку',()=>load(requested)));
   }
  }
 }
 function search(immediate,composing=false){
  if(!current())return;
  cancelSearch();
  selectionProblem.hidden=true;
  if(immediate)return load(0);
  showLoading();
  if(composing)return;
  searchTimer=setTimeout(()=>{
   searchTimer=null;
   if(current())void load(0);
  },180);
 }
 query.oncompositionstart=()=>search(false,true);
 query.oninput=event=>search(!query.value.trim()&&!event?.isComposing,event?.isComposing);
 query.oncompositionend=()=>search(!query.value.trim());
 query.onkeydown=event=>{
  if(event.key==='Enter'&&!event.isComposing){
   event.preventDefault();
   if(searchTimer!==null)void search(true);
  }
 };
 void load(saved?.index??0,false,saved?.scrollTop);query.focus();
}
async function readBounds(snap,forceClear=false){
 ++periodTicket;
 const mine=++lastTicket,token=workspaceToken();
 setBoundsPending(true);
 if(forceClear){
  window.unifiedReports?.refreshCalendarScope?.(null);
  appliedDetailScope=null;
  window.unifiedAnalytics?.applyReferenceScope(null);
 }
 window.referenceResults.beginScopeChange(snap.revision,forceClear);
 const current=()=>mine===lastTicket&&UI.revision===snap.revision&&token===workspaceToken();
 try{
  if(sourceId!==null&&!scopedWorkspace())throw Error('Сохранённый источник недоступен.');
  if([...orgs].some(name=>!orgNames.includes(name)))throw Error('Не найдено выбранное подразделение. Проверьте предустановку.');
  if(openingFilters?.period==='lastDay'&&!allOrgs&&!scopedWorkspace())
   throw Error('Последний день по подразделениям недоступен. Закрепите даты.');
  const context=scopedWorkspace()&&orgs.size?dailyBounds().pending:null;
  const registry=scopedWorkspace()&&!orgs.size?UI.api.nativePartsImportSources():null;
  const daily=scopedWorkspace()?null:UI.api.unifiedPeriodOptions(snap.revision,'day',null,null,1);
  const selectedKeys=[...selectedWorkRows().keys()];
  const selection=JSON.stringify(selectedKeys);
  if(nameMetadata?.selection!==selection){
   const request=selectedKeys.length?selectedWorks(selectedKeys):UI.api.unifiedNameOptions(snap.revision,'',null,1);
   const cached={selection,request};nameMetadata=cached;
   Promise.resolve(request).catch(()=>{if(nameMetadata===cached)nameMetadata=null;});
  }
  const [selected,metadata,availableSources,names]=await Promise.all([daily,context,registry,nameMetadata.request]);
  if(!current())return;
  sources=metadata?.sources??availableSources??[];
  if(sourceId!==null&&!sources.some(source=>source.id===sourceId))
   throw Error('Не найден выбранный источник. Проверьте предустановку.');
  boundsOptions=metadata??selected;
  appliedBoundsKey=metadata?boundsKey():null;
  latestDay=boundsOptions?.max??null;nameCount=names.total_rows;
  workCounts=names.work_counts||null;workCountNotice='';
  if(selectedKeys.length){
   const available=new Map(names.rows.map(row=>[row.key,row]));
   if(presetTicket&&selectedKeys.some(key=>!available.has(key)))
    throw Error('Не найдены выбранные работы или группы. Проверьте предустановку.');
   const selectedWorks=selectedWorkRows();
   for(const key of selectedKeys)if(selectedWorks.has(key)){
    if(available.has(key))selectedWorks.set(key,available.get(key));
    else if(!allNames)selectedWorks.delete(key);
    else selectedWorks.set(key,{key}); // Keep the exclusion, not a name from a previous revision.
   }
  }
  if(selection!==JSON.stringify([...selectedWorkRows().keys()]))refreshWorkCount();
  else if(excludedGroups.size&&workCounts){
   const counts=countSelection(names,excludedGroups);
   if(counts)workCounts=counts;
   else workCountNotice=excludedLabel(excludedGroups);
  }
  if(openingFilters){
   const range=window.reportPresets.dates(openingFilters,today(),latestDay);
   if(!validRange(...range))throw Error('Недоступны сохранённые даты.');
   [from,to]=range;
   openingFilters=null;
  }else if(!userDates){
   if(!dates(latestDay||today()))dates(reportBounds(boundsOptions)?.hi||today());
  }
  boundsFailed=false;setBoundsPending(false);return publish();
 }catch(error){
  if(!current())return;
  boundsFailed=true;setBoundsPending(false);scope=null;
  if(detailPanels.includes(window.referenceDetail?.active))void syncDetails();
  const message='Не удалось прочитать периоды. '+(window.analizUserError?.(error)||error.message);
  window.referenceResults.failScopeChange(message);UI.notice(message,true);
 }
}
function setBoundsPending(busy){
 boundsPending=busy;
 const blocked=busy||boundsFailed||!snapshot;
 for(const control of many('[data-clear-one]'))control.disabled=blocked;
 for(const b of [...many('[data-date]'),...many('[data-shift]'),one('[data-period-selection]'),one('[data-base-start]'),one('[data-base-end]'),one('[data-compare]'),one('[data-measure]'),one('[data-pick=orgs]'),one('[data-pick=works]')])b.disabled=blocked;
 const dataButton=one('#referenceData');
 dataButton.disabled=busy||!snapshot||!sources.length;
 dataButton.textContent=dataName(sourceId);
 dataButton.setAttribute('aria-label','Данные: '+dataName(sourceId));
 one('.filter-reset').disabled=busy||!snapshot;
 for(const anchor of [...many('[data-date]'),one('[data-base-start]'),one('[data-base-end]')])anchor.setAttribute('aria-describedby','referencePeriodStatus dateFeedback');
 const reason=one('[data-period-status]');
 if(boundsDelay!==null){clearTimeout(boundsDelay);boundsDelay=null;}
 reason.textContent=busy||!snapshot?'':boundsFailed?'Не удалось загрузить периоды.':!latestDay?(sourceId?'Нет дневных отчётов от выбранного источника.':'Нет дневных отчётов.'):'';
 reason.hidden=!reason.textContent;
 if(busy)boundsDelay=setTimeout(()=>{
  boundsDelay=null;
  reason.textContent='Загрузка периодов…';reason.hidden=false;
 },200);
 one('[data-apply-filters]').disabled=true;
 const retry=one('[data-retry-periods]');retry.hidden=!boundsFailed;retry.disabled=busy;
 if(boundsFailed)window.referenceDetail?.refreshComparisonCaption?.();
 for(const id of [...detailPanels,'analyticsDetails','changeDetails']){
  const node=document.getElementById(id);if(node)node.inert=busy;
 }
 refreshOpenWorkPicker?.();
}
function configure(snap){
 finishDateRead('Данные изменились. После загрузки откройте календарь повторно.');
 if(heldDraft||dirtyDraft())UI.notice('Данные изменились. Проверьте фильтры перед применением.',true);
 heldDraft=null;discardDraft();
 ++dateTicket;
 ++periodTicket;
 boundaries.clear();appliedBoundsKey=boundsOptions=null;periodPending=null;plan=appliedPlan=null;
 appliedDetailScope=undefined;detailRequest=null;
 const priorToken=snapshotToken;
 snapshotToken=workspaceToken();
 ++snapshotEpoch;workPages.clear();workSelections.clear();workView=null;
 if(!scopedWorkspace())sources=[];
 // A new shared generation can keep the same catalog. A different database can
 // reuse a group key for unrelated work even when the numeric revisions match.
 const workspace=window.sharedWorkspace?.state;
 const key=workspace?.mode==='shared'?workspace.folder:null;
 // A new lease at an equal or older revision may be a restored copy
 // at the same path. Never transfer its predecessor's source and keys.
 const uncertain=priorToken!==snapshotToken&&(!key||!snap||snap.revision<=revision);
 if(workspaceKey!==key||uncertain){
  sourceId=null;sources=[];allNames=true;nameRows.clear();excludedGroups.clear();allOrgs=true;chartGroupDetails=false;
 }
 workspaceKey=key;
 ++lastTicket;++workCountTicket;nameMetadata=null;workCounts=null;workCountNotice='';boundsFailed=false;
 const selected=window.reportPicker?.configure(snap);
 if(!snap){
  snapshot=null;revision=null;scope=null;setBoundsPending(false);
  window.unifiedReports?.refreshCalendarScope?.(null);
  window.referenceResults.refresh(null);
  return;
 }
 snapshot=snap;revision=snap.revision;
 orgNames=snap.org_names.slice();
 // An explicit set must survive a refresh unchanged. A missing member
 // invalidates the whole selection, including export, until it is resolved.
 if(allOrgs)orgs=new Set(orgNames);
 if(!window.reportPicker)return readBounds(snap);
 return Promise.resolve(selected).then(ready=>{
  if(snapshot!==snap||UI.snapshot!==snap||snapshotToken!==workspaceToken())return;
  if(!ready){scope=null;setBoundsPending(false);return;}
  return readBounds(snap);
 });
}
function releasePreset(){
 finishDateRead();++lastTicket;++periodTicket;++dateTicket;++workCountTicket;++snapshotEpoch;
 heldDraft=null;discardDraft();
 scope=openingFilters=periodPending=appliedDetailScope=detailRequest=null;
 setBoundsPending(false);
 window.unifiedReports?.refreshCalendarScope?.(null);
 window.unifiedAnalytics?.applyReferenceScope(null);
 window.referenceResults.refresh(null);
}
function capturePreset(){
 if(!scope||boundsPending||boundsFailed||snapshot!==UI.snapshot||snapshotToken!==workspaceToken())return null;
 const f=draftStart||filterState();
 return {period:'fixed',kind:f.kind,mode:f.mode,from:f.from,to:f.to,metric:f.metric,
  rule:f.rule,custom:f.rule==='custom'?f.custom:null,customEnd:f.rule==='custom'?f.customEnd:null,
  sourceId:f.sourceId,organizations:f.allOrgs?null:[...f.orgs],
  works:f.allNames?(f.excludedGroups.size?'exclude':'all'):'selected',
  keys:[...(f.allNames?f.excludedGroups:f.nameRows).keys()],chartGroupDetails:f.chartGroupDetails};
}
function openPreset(item){
 if(!snapshot||snapshot!==UI.snapshot||snapshotToken!==workspaceToken())return;
 finishDateRead();
 ++dateTicket;++workCountTicket;++snapshotEpoch;
 heldDraft=null;discardDraft();
 one('[data-filter-draft-status]').hidden=true;
 if(!atSide())closeFilters();
 scope=null;detailRequest=null;periodPending=null;plan=appliedPlan=null;
 boundsFailed=false;workView=null;workCounts=null;workCountNotice='';
 ++presetTicket;
 const f=openingFilters=item.filters;
 ({kind,mode,rule,metric,custom,customEnd,sourceId,chartGroupDetails}=f);
 allOrgs=f.organizations===null;
 orgs=new Set(f.organizations??orgNames);
 allNames=f.works!=='selected';
 const rows=new Map(f.keys.map(key=>[key,{key}]));
 nameRows=allNames?new Map():rows;
 excludedGroups=allNames?rows:new Map();
 userDates=f.period!=='latest';
 window.referenceResults.resetSelection();
 window.referenceResults.setDivisionSort(item.sort,item.ascending);
 return readBounds(snapshot,true);
}
function reset(){
 openingFilters=null;
 if(draftStart)draftReset=Boolean(window.referenceResults.hasSelectionChanges);
 else window.referenceResults.resetSelection?.();
 const changedSource=sourceId!==null;
 sourceId=null;kind='week';mode='range';rule='prev';metric='amount';custom=null;customEnd=null;userDates=false;
 allNames=true;nameRows=new Map();excludedGroups=new Map();chartGroupDetails=false;if(!draftStart)refreshWorkCount();orgs=new Set(orgNames);allOrgs=true;
 dates(latestDay||today());return snapshot&&!draftStart&&(boundsPending||changedSource)?readBounds(snapshot,changedSource):stage();
}
function setPeriodSelection(value){
 const [unit,selectionMode]=value.split(':');
 if(!kinds.includes(unit)||!['single','range'].includes(selectionMode)||boundsPending||boundsFailed)return;
 const unitChanged=kind!==unit;
 if(!unitChanged&&mode===selectionMode)return;
 kind=unit;mode=selectionMode;
 if(unitChanged){
  if(custom)custom=filterPeriod(custom)[0];
  customEnd=null;
 }
 dates(from,to);
 return stage();
}
function chooseData(anchor){
 if(!snapshot||boundsPending||!sources.length)return;
 const opened=snapshot,box=window.referenceDesktop.dialog('Данные',anchor);
 const options=make('div');options.className='report-data-options';
 for(const choice of [{id:null,name:'Общий итог'},...sources]){
  const option=button(choice.name,()=>{
   close(box);
   if(snapshot!==opened||sourceId===choice.id)return;
   sourceId=choice.id;userDates=true;
   if(draftStart)return stage();
   return readBounds(snapshot,true);
  });
  option.className='button secondary';
  option.setAttribute('aria-pressed',String(sourceId===choice.id));
  options.append(option);
 }
 box.append(options);options.querySelector('[aria-pressed=true]')?.focus();
}
// A single disclosure owns the controls in both layouts. When it is pinned
// above a scrolled report, keep its existing space in the document while it
// expands or collapses; the same report row remains under the pointer.
function atSide(){
 return getComputedStyle(panel).getPropertyValue('--filter-at-side').trim()==='1';
}
function headerBottom(){
 return document.getElementById('sharedHeader').getBoundingClientRect().bottom;
}
function keepFilterSpace(){
 if(atSide() || panel.hasAttribute('data-floating') || window.scrollY===0 || panel.getBoundingClientRect().top>headerBottom()+0.5)return;
 panel.style.setProperty('--filter-slot', panel.offsetHeight+'px');
 panel.setAttribute('data-floating','');
}
function openFilters(){
 const fold=one('.filter-fold');
 keepFilterSpace();
 fold.open=true;
 resumeDraft();
 fold.querySelector('summary').focus({preventScroll:true});
}
function closeFilters(restoreFocus=false){
 const fold=one('.filter-fold');
 // Capture height before repainting the applied dates and draft status.
 if(fold.open)keepFilterSpace();
 pauseDraft();
 fold.open=false;
 if(restoreFocus){
  const summary=fold.querySelector('summary');
  const target=summary.getClientRects().length?summary:document.getElementById('summaryFilters');
  target?.focus({preventScroll:true});
 }
}
function initPlacement(){
 const root=document.getElementById('refRoot'),fold=one('.filter-fold'),summary=one('.filter-fold > summary');
 const header=document.getElementById('sharedHeader'),brand=header.querySelector('.brand');
 const filterCard=one('.report-filter');
 const placement=document.getElementById('appearanceFilterPlacement');
 const layoutKey='analiz.desktop.filterPlacement';
 function fitSidebar(){
  const gap=Math.ceil(Math.max(0,panel.getBoundingClientRect().top));
  panel.style.setProperty('--filter-top-gap',gap+'px');
 }
 function releaseSpace(){
  panel.removeAttribute('data-floating');
  panel.style.removeProperty('--filter-slot');
 }
 function syncSidebar(){
  const style=getComputedStyle(panel),zoom=panel.currentCSSZoom||Number(style.zoom)||1;
  const maxWidth=parseFloat(style.getPropertyValue('--filter-sidebar-max-width'));
  const minWidth=parseFloat(style.getPropertyValue('--filter-sidebar-min-width'));
  const gap=parseFloat(style.getPropertyValue('--filter-sidebar-gap'));
  const available=brand.getBoundingClientRect().left-root.getBoundingClientRect().left;
  const width=Math.min(maxWidth,Math.floor(available/zoom-2*gap));
  const fits=root.dataset.filterPlacement==='side'&&width>=minWidth;
  if(fits)panel.style.setProperty('--filter-sidebar-width',width+'px');
  else panel.style.removeProperty('--filter-sidebar-width');
  if(fits===Boolean(root.dataset.filterSidebar))return;
  if(fits)root.dataset.filterSidebar='true';else delete root.dataset.filterSidebar;
  releaseSpace();
  fold.open=fits;
 }
 function display(value){
  const layout=value==='side'?'side':'top';
  placement.checked=layout==='side';
  root.dataset.filterPlacement=layout;
  releaseSpace();
  syncSidebar();
 }
 let initial='top';
 try{initial=window.localStorage.getItem(layoutKey);}catch{/* Storage may be unavailable. */}
 fold.open=false;
 display(initial);
 placement.onchange=()=>{
  const layout=placement.checked?'side':'top';
  display(layout);
  try{window.localStorage.setItem(layoutKey,layout);}
  catch{UI.notice('Расположение фильтра изменено на этот сеанс. Сохранить настройку на устройстве не удалось.');}
 };
 summary.addEventListener('click',event=>{
  if(fold.open){event.preventDefault();closeFilters(true);return;}
  keepFilterSpace();
  resumeDraft();
 });
 fold.addEventListener('toggle',()=>{
  if(fold.open){resumeDraft();return;}
  pauseDraft();
 });
 root.addEventListener('focusin',event=>{
  const control=event.target;
  if(!fold.open||atSide()||!control.matches(':focus-visible')||
     !control.closest('#s1,#s2,#toolsPage')||control.closest('dialog[open]'))return;
  // The browser may leave a focused control in place when a sticky card covers it.
  requestAnimationFrame(()=>{
   if(document.activeElement!==control||!fold.open||atSide())return;
   const card=filterCard.getBoundingClientRect(),target=control.getBoundingClientRect();
   if(card.height&&target.top<card.bottom&&target.bottom>card.top&&
      target.left<card.right&&target.right>card.left){
    window.scrollBy({top:target.top-card.bottom-4,behavior:'instant'});
   }
  });
 });
 window.addEventListener('scroll',()=>{
  if(window.scrollY===0)releaseSpace();
  if(atSide())fitSidebar();
 },{passive:true});
 const sizeObserver=new ResizeObserver(()=>{
  root.style.setProperty('--app-header-height',header.offsetHeight+'px');
  root.style.setProperty('--app-header-viewport-height',header.getBoundingClientRect().height+'px');
  syncSidebar();
  // viewport units and DOMRect use window coordinates; panel height is in its own CSS pixels.
  panel.style.setProperty('--filter-zoom',panel.currentCSSZoom || Number(getComputedStyle(panel).zoom) || 1);
  const summaryHeight=Math.ceil(summary.getBoundingClientRect().height)+'px';
  panel.style.setProperty('--filter-heading-height',summaryHeight);
  root.style.setProperty('--sticky-filter-height',atSide()?'0px':Math.ceil(fold.getBoundingClientRect().height)+'px');
  if(atSide())fitSidebar();
 });
 sizeObserver.observe(summary);sizeObserver.observe(panel);sizeObserver.observe(root);sizeObserver.observe(header);
}
function init(){
 if(initialized)return;
 initialized=true;dates(today());
 one('#referenceData').onclick=event=>chooseData(event.currentTarget);
 one('[data-apply-filters]').onclick=applyDraft;
 one('[data-cancel-filters]').onclick=()=>{
  heldDraft=null;discardDraft();paint(...baseRange());
  if(atSide()){resumeDraft();one('[data-period-selection]').focus();}
  else closeFilters(true);
 };
 const compare=one('[data-compare]');compare.replaceChildren();
 for(const [value,text] of baselines){const option=make('option',text);option.value=value;compare.append(option);}
 compare.onchange=()=>{if(compare.value==='custom'){compare.value=rule;chooseDate('base',compare);}else{rule=compare.value;customEnd=null;return stage();}};
 initPlacement();
 const period=one('[data-period-selection]');period.onchange=()=>setPeriodSelection(period.value);
 many('[data-date]').forEach(b=>b.onclick=()=>chooseDate(b.dataset.date,b));
 many('[data-shift]').forEach(b=>b.onclick=()=>shift(Number(b.dataset.shift)));
 const start=one('[data-base-start]'),end=one('[data-base-end]');
 start.onclick=()=>chooseDate('base',start);end.onclick=()=>chooseDate('baseEnd',end);
 const measure=one('[data-measure]');measure.onchange=()=>{metric=measure.value;stage();};
 const org=one('[data-pick=orgs]'),work=one('[data-pick=works]');
 org.onclick=()=>chooseOrgs(org);work.onclick=()=>chooseWorks(work);
 const clear=(name,anchor,resetOne)=>{
  const control=one('[data-clear-one='+name+']');
  control.onclick=()=>{
   if(control.disabled||control.hidden||boundsPending||boundsFailed||!snapshot)return;
   anchor.focus({preventScroll:true});
   return resetOne();
  };
 };
 clear('orgs',org,()=>setOrganizations(orgNames,true));
 clear('works',work,()=>setWorks(true,[],false,true));
 clear('compare',compare,()=>{rule='prev';custom=customEnd=null;return stage();});
 clear('source',one('#referenceData'),()=>{
  sourceId=null;userDates=true;
  return draftStart?stage():readBounds(snapshot,true);
 });
 const native=document.getElementById('refNative');if(native)syncFields=C.enhance(native);
 one('.filter-reset').onclick=reset;
 one('[data-retry-periods]').onclick=()=>snapshot&&(boundsFailed?readBounds(snapshot):stage());
 UI.onSnapshot(configure);paint(...baseRange());setBoundsPending(false);
 if(UI.snapshot)void configure(UI.snapshot);
}
function refresh(){syncFields?.();return draftStart?stage():publish();}
window.referenceFilters=Object.freeze({init,refresh,capturePreset,releasePreset,openPreset,
 sourceName:id=>sources.find(source=>source.id===id)?.name,openFilters,closeFilters,atSide,setMetric,setOrganizations,setWorks,openImportedPeriod,syncDetails,
 get scope(){return scope;},
 get periodLoadFailed(){return boundsFailed&&!boundsPending;},
 // A new source or department can invalidate the old selection before its
 // calendar arrives. Only offer edits for the current, usable snapshot.
 get readyScope(){
  return !boundsPending&&!boundsFailed&&snapshot===UI.snapshot&&scope?.revision===UI.revision&&
   scope?.workspaceToken===workspaceToken()?scope:null;
 },
 get activeData(){return boundsPending&&scopedWorkspace()?scopedData(sourceId):scope?.data;}
});
})();
