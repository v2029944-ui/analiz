// Original analytics controls, backed exclusively by bounded SQLite requests.
(function(){
'use strict';
const UI=window.unifiedUI,$=UI.$,api=UI.api;
const A=window.analysisSummary;
const {titles,observed,incomplete,averageNote}=A;
const usualLabels={normal:'Обычный уровень',high:'Необычно выше',low:'Необычно ниже',insufficient:'Недостаточно данных'};
const regularLabels={frequent:'Часто',rare:'Редко',rarer:'Заметно реже',disappeared:'Перестала встречаться',new:'Впервые в загруженной истории',dormant:'Долго без выполнений',occasional:'Встречается',absent:'Нет выполнений',uncertain:'Есть пропуски',unknown:'Нет сопоставимых отчётов'};
const RESULTS_PAGE_SIZE=50;
const channels=new Map();
let initialized=false,scope=null,activeView='dashboard',dateKind=null,changesKind=null;
let changeOrganizations=new Set(),changeMetrics=new Set(['count','amount']),usualMetrics=new Set(['count','amount','average']),comparisonMetrics=new Set(['amount']);
let customComparisonMetrics=false;
function slot(name){if(!channels.has(name))channels.set(name,{ticket:0,index:0,page:null,captured:null,timer:null});return channels.get(name);}
function clear(id,text='',reset=true){const node=$(id);if(node){if(reset)window.sqlRowScroll?.reset(node);node.replaceChildren();if(text)node.append(UI.el('p',text,'muted small'));}}
function value(id){return $(id)?.value||'';}
 function orientation(){return value('chartOrientation')==='horizontal'?'horizontal':'vertical';}
function selected(){return Boolean(scope&&(scope.allNames===true||scope.selectedNames?.length));}
function metrics(){return [...(UI.state?.selectedMetrics||['count','amount'])].filter(m=>titles[m]);}
function fmt(n,m='count'){return UI.fmt(n,m);}
function percent(n){
 if(!Number.isFinite(n))return '—';
 if(n!==0&&Math.abs(n)<0.05)return '≈ 0,0%';
 return (n===0?0:n).toLocaleString('ru-RU',{minimumFractionDigits:1,maximumFractionDigits:1})+'%';
}
function delta(n,m){return window.analysisSummary.displayedChange(n,m,fmt).value;}
function difference(summary,metric){const value=summary[metric];return [value?.delta??null,value?.percent??null];}
function number(id){const raw=value(id).trim(),n=Number(raw);if(!raw||!Number.isFinite(n)||n<0)throw Error('Укажите неотрицательные числовые пороги.');return n;}
function textError(e){return window.analizUserError?window.analizUserError(e):(e?.message||String(e));}
function current(s,t,revision){return s.ticket===t&&UI.revision===revision;}
function busy(id,pending,paging=false){
 const node=$(id);if(!node)return;
 node.inert=pending;node.setAttribute('aria-busy',String(pending));
 if(id==='comparisonTable'||id==='contributionResults'){
  const pager=node.nextElementSibling;
  if(pager?.matches('.sql-pager,.change-pagination'))pager.inert=pending&&!paging;
 }
}
function invalidate(name,keepPager=false){
 const s=slot(name);s.control?.abort();s.exportControl?.abort();
 for(const id of s.ids||[]){busy(id,false);if(!keepPager)window.sqlRowScroll?.reset($(id));}
 s.ticket++;s.page=null;s.captured=null;s.index=0;delete s.metricTotals;
 if(s.timer){clearTimeout(s.timer);s.timer=null;}return s;
}
function pager(name,result,index){
 const state=slot(name);state.page=result;state.index=index;
 const root=$(name+'Results'),previous=$(name+'Prev'),next=$(name+'Next'),label=$(name+'Page'),revision=UI.revision,mine=state.ticket;
 const count=result.rows?.length??result.count??0,total=result.total_rows,size=RESULTS_PAGE_SIZE,pages=Math.max(1,Math.ceil(total/size));
 const run=name==='changes'?i=>changes(i,true):name==='contribution'?i=>contributions(i,true):i=>patterns(name,i,true);
 const go=i=>{if(current(state,mine,revision)&&state.page===result&&Number.isSafeInteger(i)&&i>=0&&i<pages&&i!==index)return run(i);return false;};
 if(root&&window.sqlRowScroll?.attach(root,{index,size,count,total,label:'Результаты анализа',direct:true,go,footer:previous?.parentElement})){window.sqlRowScroll?.retire?.(previous,next,label);if(label)label.textContent='';return;}
 if(previous)previous.disabled=index===0;if(next)next.disabled=index+1>=pages;if(label)label.textContent='Показано '+count+' из '+total+' позиций';
}
function loading(name,ids,paging=false,keep){
 const panel={usual:'usualPanel',regularity:'regularityPanel',structure:'structurePanel'}[name];
 const s=slot(name),ticket=++s.ticket,revision=UI.revision,requestedScope=scope;
 const retain=keep??(s.renderedRevision===revision&&s.renderedScope===requestedScope);
 if(panel&&!retain)window.referenceDetail?.resetEmpty?.(panel);
 s.control?.abort();
 s.exportControl?.abort();
 const control=new AbortController();s.control=control;
 s.page=null;s.captured=null;s.ids=ids;
 const pendingText=window.referenceDetail?.active?'':'Загрузка…';
 if(!retain&&$(name+'Page'))$(name+'Page').textContent=pendingText;
 for(const id of ids){if(!retain)clear(id,pendingText,!paging);busy(id,true,paging);}
 for(const suffix of ['Prev','Next'])if($(name+suffix))$(name+suffix).disabled=true;
 let failed=false;
 return {s,ticket,revision,signal:control.signal,valid:()=>current(s,ticket,revision),done(){
  if(s.control===control)s.control=null;
  if(!current(s,ticket,revision))return;
  s.renderedRevision=failed?null:revision;
  s.renderedScope=failed?null:requestedScope;
  for(const id of ids)busy(id,false);
 },error(error){if(current(s,ticket,revision)){failed=true;if(panel)window.referenceDetail?.resetEmpty?.(panel);for(const id of ids)clear(id,'Не удалось загрузить данные. '+textError(error));if($(name+'Page'))$(name+'Page').textContent='Не удалось загрузить строки.';}}};
}
function schedule(name,fn){const s=invalidate(name);s.timer=setTimeout(()=>{s.timer=null;fn();},160);}
function checkboxList(id,items,chosen,onChange){
 if(id!=='usualMetrics'&&id!=='comparisonMetrics'&&window.unifiedOriginal?.renderMultiFilter)return window.unifiedOriginal.renderMultiFilter(id,items,chosen,onChange);
 const root=$(id);if(!root)return;root.replaceChildren();
 for(const [key,label] of items){const row=UI.el('label',null,'multi-choice'),input=UI.el('input');input.type='checkbox';input.value=key;input.checked=chosen.has(key);input.addEventListener('change',()=>{if(input.checked)chosen.add(key);else chosen.delete(key);onChange();});row.append(input,UI.el('span',label));root.append(row);}
}
function nativeRange(kind,start,end,source){
 const range=UI.range(kind,start,end,source);
 if(!range)throw Error('Выберите корректный период: начало не позже конца.');
 if(window.nativePeriodSelection.exceedsAnalysisDuration(range.from,range.to))throw Error('Диапазон анализа не должен превышать десяти лет.');
 return range;
}
function fieldsRange(start,end,kind=scope?.displayType,source=scope?.source){return nativeRange(kind,value(start),value(end||start),source);}
const periodEnd=window.nativePeriodSelection.periodEnd;
function setDate(id,kind,date,force=false){const node=$(id);if(node&&(!node.dataset.unifiedTouched||force))UI.setPeriodInput(id,kind,date);}
function copyScope(next){
 const result={...next,organizations:[...next.organizations],selectedNames:[...(next.selectedNames||[])],selectedKeys:[...(next.selectedKeys||[])]};
 if(next.excludedGroupKeys?.length)result.excludedGroupKeys=[...next.excludedGroupKeys];
 return result;
}
function scopeFor(range,overrides={}){return {...copyScope(scope),...range,...overrides};}
function request(s,overrides={}){return UI.request(s,overrides);}
// Composition compares the sums of two exact ranges and never needs calendar buckets.
function compositionRequest(s,overrides){
 return request(s.source==='daily'?{...s,displayType:'day'}:s,overrides);
}
function fullExport(task,req,section,metric,fields={}){
 const spec={request:req,section,metric,...fields,...(scope?.data?{dailyData:scope.data}:{})},panel=window.referenceDetail?.active;
 if(!panel)return null;
 const workspace=scope?.workspaceToken??window.sharedWorkspace?.state?.workspace_token;
 const current=()=>task.valid()&&window.referenceDetail.active===panel&&workspace===window.sharedWorkspace?.state?.workspace_token;
 return {visible:true,export:async()=>{
  if(!current())throw Error('Параметры анализа изменились. Рассчитайте заново.');
  const path=await api.chooseCsvPath(section+'-'+metric+'-'+req.query.from+'-'+req.query.to+'.csv');
  if(!path)return;
  if(!current())throw Error('Данные изменились. Рассчитайте заново.');
  await api.referenceDetailCsv(spec,path);
 }};
}
function outputCurrent(task,s){
 const panel=window.referenceDetail?.active,token=s.workspaceToken??window.sharedWorkspace?.state?.workspace_token;
 return ()=>task.valid()&&window.referenceDetail?.active===panel&&window.sharedWorkspace?.state?.workspace_token===token;
}
async function exportAdjacent(task,captured,isCurrent){
 if(!isCurrent())throw Error('Параметры анализа изменились. Рассчитайте заново.');
 const {scope:s,request,options}=captured;
 const control=new AbortController();task.s.exportControl?.abort();task.s.exportControl=control;
 try{
  const destination=await api.chooseCsvPath('izmeneniya-'+s.from+'-'+s.to+'.csv');
  if(!destination||!isCurrent()||control.signal.aborted)return;
  if(s.data)await api.unifiedDailyChangesCsv({request,options,dailyData:s.data,destination},control.signal);
  else await api.unifiedChangesCsv(request,options,destination);
 }catch(error){if(!control.signal.aborted&&isCurrent())throw error;}
 finally{if(task.s.exportControl===control)task.s.exportControl=null;}
}
function dateLabel(iso){return /^\d{4}-\d{2}-\d{2}$/.test(iso)?iso.slice(8,10)+'.'+iso.slice(5,7)+'.'+iso.slice(0,4):iso||'—';}
function visibleEnd(range){return range.source==='daily'?range.to:periodEnd(range.to,range.displayType);}
const excludedWorksLabel='Все работы, кроме выбранных групп';
function workScopeText(s){
 if(s.excludedGroupKeys?.length)return excludedWorksLabel+'. Сводка и главный «Анализ изменений» учитывают все работы.';
 return s.allNames===true?'Область расчёта: все работы.':'Область расчёта: выбранные работы и группы ('+(s.selectedNames?.length||0)+'). Сводка и главный «Анализ изменений» учитывают все работы.';
}
function caption(range){const end=visibleEnd(range);return dateLabel(range.from)+(end!==range.from?' — '+dateLabel(end):'');}
function sampleCaption(first,last,kind){const end=periodEnd(last,kind);return dateLabel(first)+(end===first?'':' — '+dateLabel(end));}
function periodLabel(start,kind){return dateLabel(start)+(kind==='week'?' — '+dateLabel(periodEnd(start,'week')):'');}
const {workLabel,workSelection}=window.analysisSummary;
function entryLabel(entry,name=entry.name){return name+(entry.kind==='group'?' (группа)':'');}
function itemButton(entry,s,organization=null,target='analytics',label=entryLabel(entry,workLabel(entry.name))){const button=UI.el('button',label,'service-link text-button');button.type='button';button.dataset.historyEntry=JSON.stringify([entry.key,organization,s.from,s.to]);button.addEventListener('click',()=>history({...entry,name:label},s,organization,target,button));return button;}
function plotTimeline(result,entry,s,root,chosenMetrics,seriesType){
 const points=result.points||[],periods=window.analysisSummary.timelinePeriods(points,result.granularity,s);
 const data=points.map(p=>Number.isFinite(observed(p)?.count)?new Map([[entry.key,observed(p)]]):null);
 for(const metric of chosenMetrics){const section=UI.el('section',null,'metric-chart'),plot=UI.el('div',null,'metric-plot');section.append(UI.el('h3',titles[metric]),plot);root.append(section);UI.drawChart(periods,new Set(s.organizations),metric,plot,{chart:'bar',orientation:orientation(),categories:[entry.key],data,label:()=>entry.name,seriesType,pointNotice:i=>incomplete(points[i])?'Неполные данные':''});}
}
const historyTriggers=new Map();
function historyLinks(host,entry){return host?[...host.querySelectorAll('[data-history-entry]')].filter(button=>button.dataset.historyEntry===entry):[];}
function closeHistory(prefix,restoreFocus=true){
 invalidate(prefix+'History');$(prefix==='change'?'changeDetails':'analyticsDetails').hidden=true;
 const origin=historyTriggers.get(prefix);historyTriggers.delete(prefix);if(!origin||!restoreFocus)return;
 const {button,host,entry,index}=origin;
 const trigger=button.isConnected?button:historyLinks(host,entry)[index];
 trigger?.focus();
}
async function history(entry,s,organization,target,trigger){
 if(!entry.key||entry.other)return;
 const prefix=target==='change'?'change':'analytics',panel=$(prefix==='change'?'changeDetails':'analyticsDetails'),title=$(prefix==='change'?'changeDetailTitle':'analyticsDetailTitle'),content=$(prefix==='change'?'changeDetailContent':'analyticsDetailContent');
 if(!panel||!content)return;
 const host=trigger.closest?.('#changesResults,#comparisonTable,#contributionResults,#structureResults,#usualResults,#regularityResults'),identity=trigger.dataset.historyEntry;
 historyTriggers.set(prefix,{button:trigger,host,entry:identity,index:historyLinks(host,identity).indexOf(trigger)});
 panel.hidden=false;title.textContent=entry.name+(organization?' · '+organization:'');
 title.focus({preventScroll:true});panel.scrollIntoView?.({block:'nearest'});
 const task=loading(prefix+'History',[content.id]);
 try{
  const {historyGrouping:grouping}=await A.periodSpan(api,s);
  if(!task.valid())return;
  const result=s.data?(await A.dailyTrend(api,s,grouping,{kind:'works',keys:[entry.key],organization},workSelection(s),task.signal))[0]:
   await api.nativeWorkTimeline(s.revision,s.type,s.from,s.to,s.organizations,organization,entry.key,null,grouping,workSelection(s));
  if(!task.valid())return;
  content.replaceChildren();
  content.append(UI.el('p','Динамика за '+caption(s)+'. Пропуски не считаются нулём. Данные представлены по периодам.','muted small'));
  plotTimeline(result,entry,grouping?{...s,displayType:grouping}:s,content,target==='change'?[...changeMetrics]:(s.historyMetrics??metrics()));
 }
 catch(error){task.error(error);}finally{task.done();}
}

function explainSensitivity(){
 const percent=Number(value('changesPercent')),count=Number(value('changesCountMin')),amount=Number(value('changesAmountMin'));
 if(!Number.isFinite(percent)||!Number.isFinite(count)||!Number.isFinite(amount))return;
 const example=$('changesSensitivityExample');
 if(example)example.textContent='Пример: если было 100 единиц количества, изменение на '+percent.toLocaleString('ru-RU',{maximumFractionDigits:1})+
  ' достигает процентного порога. Для «сильного изменения» также нужна абсолютная разница от '+count.toLocaleString('ru-RU')+
  ' по количеству или от '+amount.toLocaleString('ru-RU')+' по сумме. Чем выше процентный порог, тем меньше изменений попадёт в список.';
}
function describeActiveFilters(){
 const node=$('changesActiveFilter');if(!node)return;
 const labels={up:'рост',down:'снижение','significant-up':'значительный рост','significant-down':'значительное снижение',new:'новые',gone:'нет выполнений',small:'малая база',negative:'отрицательные',unchanged:'без изменений'};
 const tags=[],direction=value('changesDirection'),search=value('changesSearch').trim();
 if(labels[direction])tags.push('фильтр: '+labels[direction]);
 if(value('changesMode')==='all')tags.push('все работы');
 if(search)tags.push('поиск: '+search.slice(0,30));
 node.textContent=tags.join(', ');
}
function changeLayout(){explainSensitivity();describeActiveFilters();const single=value('changesMethod')==='previous';$('changesFromLabel').hidden=single;$('changeDatePair').classList.toggle('single',single);$('changesToText').textContent=single?'Текущий период':'По';if(single)delete $('changesTo').dataset.rangeBoundary;else $('changesTo').dataset.rangeBoundary='end';
 const search=Boolean(value('changesSearch').trim());$('changesSort').disabled=search;$('changesSort').title=search?'Сначала начала названий, затем совпадения внутри, по алфавиту.':'';
 for(const option of $('changesSort').options||[])option.disabled=option.value.includes('-')&&!changeMetrics.has(option.value.split('-')[1]);
 if($('changesSort').selectedOptions?.[0]?.disabled&&changeMetrics.size)$('changesSort').value='significance-'+[...changeMetrics][0];
}
function changeContext(){
 if(!scope||!changeOrganizations.size||!changeMetrics.size)throw Error('Выберите подразделения и хотя бы один показатель.');
 const shared=referencePanel('changes'),kind=shared?scope.displayType:value('changesType');
 const method=shared?null:value('changesMethod');
 const range=shared?scope:fieldsRange(method==='previous'?'changesTo':'changesFrom','changesTo',kind,scope.source);
 const s=scopeFor(range,{organizations:[...changeOrganizations],selectedNames:[],selectedKeys:[],excludedGroupKeys:[],allNames:true});
 return {scope:s,request:request(s,{method,percent:number('changesPercent'),min_count:number('changesCountMin'),min_amount:number('changesAmountMin')}),options:{metrics:[...changeMetrics],mode:value('changesMode'),search:value('changesSearch'),direction:value('changesDirection'),sort:value('changesSort')}};
}
function changeMeasure(row,metric){
 const m=row[metric]??(metric==='amount'?{base:row.observedAmountBefore,current:row.observedAmountAfter}:{});
 return {...m,smallBase:m.smallBase??m.small_base??false};
}
function changeLabel(row,m,shown){if(m.negative)return 'Изменение с отрицательными значениями';if(row.status==='new')return 'Новая';if(row.status==='gone')return 'Нет выполнений';return shown.direction==='up'?'Рост':shown.direction==='down'?'Снижение':shown.label;}
function changeColor(direction){return direction==='up'?'numeric-rise':direction==='down'?'numeric-fall':'';}
function renderChangeSummary(summary,chosen){clear('changesSummary');const root=$('changesSummary');
 for(const [label,n,cls,direction] of [['Значительно выросло',summary.grown,'numeric-rise','significant-up'],['Значительно снизилось',summary.fallen,'numeric-fall','significant-down'],['Новых услуг',summary.new,'','new'],['Нет выполнений',summary.gone,'','gone']]){
  const card=UI.el('button',null,'kpi kpi-action');card.type='button';
  const explanation=direction.startsWith('significant-')
   ?'Изменение не меньше '+value('changesPercent')+'% и минимальной разницы: '+value('changesCountMin')+' по количеству или '+value('changesAmountMin')+' по сумме. Без отрицательных значений и малой базы.'
   :direction==='new'?'Работа появилась в загруженном периоде и отсутствовала в базовом.':
    'В базовом периоде работа выполнялась, в текущем выполнений нет. Пропуски не считаются нулём.';
  const hint=explanation+' В истории категории могут пересекаться. Снижение до нуля может также попасть в «Нет выполнений». На экране «Анализ изменений» новые и исчезнувшие позиции считаются отдельно.';
  card.title=hint;card.setAttribute('aria-label',label+': '+n+'. '+hint+' Показать строки этой категории.');
  card.append(UI.el('span',label),UI.el('strong',String(n),n?cls:''));
  card.addEventListener('click',()=>{$('changesDirection').value=direction;$('changesMode').value='all';invalidate('changes');void changes();$('changesResults').scrollIntoView?.({block:'start'});});
  root.append(card);
 }
 for(const metric of chosen){const top=summary['top_'+metric],m=top&&changeMeasure(top,metric),shown=window.analysisSummary.displayedChange(m?.delta,metric,fmt),card=UI.el('div',null,'kpi');card.append(UI.el('span','Наибольшее абсолютное изменение ('+titles[metric]+')'),UI.el('strong',shown.value,changeColor(shown.direction)));if(top)card.append(UI.el('small',entryLabel(top,workLabel(top.name))+' · '+top.org+' · '+periodLabel(top.baseStart,value('changesType'))+' / '+periodLabel(top.currentStart,value('changesType'))));root.append(card);}
}
async function changes(index=0,paging=false){
 if($('changesPercent').validity?.valid===false)return;
 if(emptyDatabase('changes'))return;
 const ids=['changesResults','changesSummary','changesWarnings'],s=slot('changes');
 let task;
 changeLayout();$('changeDetails').hidden=true;
 try{
  const captured=changeContext(),chosen=captured.options.metrics;
  const {revision,source,displayType,organizations,query:{method,from,to}}=captured.request;
  // Keep the current empty message for local filter changes within this comparison.
  const context=JSON.stringify([captured.scope.workspaceToken,captured.scope.data?.source_id,
   revision,source,displayType,method,from,to,[...organizations].sort()]);
  if(s.displayedContext!==context){
   window.referenceDetail?.resetEmpty?.('changes');
   s.renderedRevision=null;s.displayedContext=null;
  }
  task=loading('changes',ids,paging);
  if(method===null){
   const {changeMethod}=await A.periodSpan(api,captured.scope);
   if(!task.valid())return;
   captured.request.query.method=changeMethod;
  }
  // One 50-record SQL page expands to one 50-row display page per selected metric.
  const sqlIndex=Math.floor(index/chosen.length),first=(index%chosen.length)*RESULTS_PAGE_SIZE;
  const result=captured.scope.data?await api.unifiedDailyChangesPage({
   request:captured.request,options:captured.options,pageIndex:sqlIndex,dailyData:captured.scope.data
  },task.signal):await api.unifiedChangesPageAtPage(captured.request,captured.options,sqlIndex,task.signal);
  if(!task.valid())return;
  const end=Math.min(first+RESULTS_PAGE_SIZE,result.rows.length*chosen.length);
  if(first<end)window.referenceDetail?.resetEmpty?.('changes');
  clear('changesResults','',false);clear('changesWarnings','',false);renderChangeSummary(result.summary,captured.options.metrics);
  const diagnostic=result.summary.totals;
  const missingAmount=result.summary.rows_with_missing_amount??0;
  if(missingAmount||diagnostic?.missing_pairs||diagnostic?.partial_pairs||diagnostic?.invalid_reports||diagnostic?.duplicate_issues||diagnostic?.overlap_issues||diagnostic?.import_warning_pairs){
   const problems=[];
   if(missingAmount>0)problems.push('Строк сравнения с незаполненной суммой: '+missingAmount+'. Сумма и среднее учитывают заполненные ячейки.');
   if(diagnostic.missing_pairs>0)problems.push('Пар без отчётов за один или оба периода: '+diagnostic.missing_pairs+' (не включены в сопоставление).');
   if(diagnostic.partial_pairs>0)problems.push('Пар с неполным покрытием отчётами: '+diagnostic.partial_pairs+'.');
   if(diagnostic.import_warning_pairs>0)problems.push('Пар с замечаниями импорта: '+diagnostic.import_warning_pairs+' (проверьте источник; замечание не означает автоматического исключения).');
   if(diagnostic.invalid_reports>0)problems.push('Некорректных отчётов: '+diagnostic.invalid_reports+'.');
   if(diagnostic.duplicate_issues>0)problems.push('Повторных отчётов: '+diagnostic.duplicate_issues+'.');
   if(diagnostic.overlap_issues>0)problems.push('Пересекающихся отчётов: '+diagnostic.overlap_issues+'.');
   const total=Number.isSafeInteger(result.total_rows)?result.total_rows:result.summary.rows;
   $('changesWarnings').append(UI.el('p','Сопоставимых строк по текущим фильтрам: '+total+'. '+problems.join(' ')+' Пропуски не считаются нулём.','warn small'));
  }
  for(const pair of result.missing_examples||[])$('changesWarnings').append(UI.el('p',pair.org+': нет отчётов за '+[pair.missing_base?pair.base_start:null,pair.missing_current?pair.current_start:null].filter(Boolean).map(date=>periodLabel(date,captured.scope.displayType)).join(', '),'warn small'));
  if(first>=end&&!window.referenceDetail?.setEmpty?.('changes',diagnostic?.missing_pairs&&diagnostic.rows===0?'range':'filtered',diagnostic?.missing_pairs&&diagnostic.rows===0?undefined:'Измените диапазон или условия отбора соседних периодов.'))clear('changesResults','Нет сопоставимых записей по выбранным условиям. Измените фильтры или проверьте наличие соседних отчётов.',false);
  const rows=[],raw=[];
  for(let position=first;position<end;position++){
   const row=result.rows[Math.floor(position/chosen.length)],metric=chosen[position%chosen.length];
   const m=changeMeasure(row,metric),name=itemButton(row,{...captured.scope,from:row.baseStart,to:captured.scope.source==='daily'?periodEnd(row.currentStart,captured.scope.displayType):row.currentStart},row.org,'change');const shown=window.analysisSummary.displayedChange(m.delta,metric,fmt),direction=changeLabel(row,m,shown),kind=m.smallBase?' · малая база':'';
   rows.push([name,row.org,periodLabel(row.baseStart,captured.scope.displayType),periodLabel(row.currentStart,captured.scope.displayType),titles[metric],fmt(m.base,metric),fmt(m.current,metric),delta(m.delta,metric),percent(m.percent),UI.el('span',direction+kind,changeColor(shown.direction))]);raw.push([row.name,row.org,row.baseStart,row.currentStart,titles[metric],m.base,m.current,m.delta,m.percent,direction+kind]);}
  if(rows.length){
   const s=captured.scope,root=$('changesResults'),title='Изменения между соседними периодами';
   const headers=['Работа / группа','Подразделение','Базовый период','Текущий период','Показатель','Было','Стало','Изменение','Изменение, %','Направление'];
   const isCurrent=outputCurrent(task,s);
   UI.table(root,'count',caption(s),headers,rows,{title,totalRow:false,csvRows:raw,
    csvContext:{text:'Все строки по текущим фильтрам',visible:Boolean(s.data),export:()=>exportAdjacent(task,captured,isCurrent)}});
   if(s.data){
    const context=A.outputContext(s).map(([key,value])=>key+': '+value).join(' · ');
    const filters='Сортировка: '+captured.options.sort+' · Направление: '+captured.options.direction+
     (captured.options.search?' · Поиск: '+captured.options.search:'');
    UI.addTablePrint?.(root,title,caption(s)+' · '+context+' · '+filters,headers,rows,isCurrent,{label:'Печать страницы'});
   }
  }
  s.displayedContext=context;s.captured=captured;pager('changes',{count:rows.length,total_rows:result.total_rows*chosen.length},index);
 }catch(error){
  task??=loading('changes',ids,paging);
  if(task.valid()){s.displayedContext=null;window.referenceDetail?.resetEmpty?.('changes');}
  task.error(error);
 }finally{task?.done();}
}
function referencePanel(id){return window.referenceDetail?.active===id;}
function emptyDatabase(panel){
 return UI.snapshot?.reports===0&&window.referenceDetail?.setEmpty?.(panel,'database');
}
function sharedRanges(){
 return {before:{...scope,from:scope.baseFrom,to:scope.baseTo},after:{...scope}};
}
function comparisonRanges(){
 const local=window.referenceDetail?.currentComparison?.();
 if(local)return {before:{...scope,...local.before},after:{...scope,...local.after}};
 const ranges=value('periodComparisonScope')==='range';
 if(referencePanel('comparison'))return sharedRanges();
 return {before:fieldsRange(ranges?'baseRangeStart':'basePeriod',ranges?'baseRangeEnd':'basePeriod'),after:fieldsRange(ranges?'currentRangeStart':'currentPeriod',ranges?'currentRangeEnd':'currentPeriod')};
}
// Coverage counts reports, independently of work selection. Reuse the exact
// same revision and date ranges as the displayed comparison.
function sampleFor(s,{before,after}){
 const pages=[before,after];
 const complete=pages.map(rows=>new Set(rows.filter(row=>row.complete).map(row=>row.org)));
 const included=s.organizations.filter(org=>complete.every(list=>list.has(org)));
 return {included,excluded:s.organizations.filter(org=>!included.includes(org)),pages};
}
function sampleNote(root,sample,message,compareAvailable=false){
 if(!sample?.excluded.length){if(message)root.append(UI.el('p',message,'warn small'));return;}
 const banner=UI.el('div',null,'comparison-warning'),total=sample.included.length+sample.excluded.length;
 const label=compareAvailable?'Полные отчёты у '+sample.included.length+' из '+total+' подразделений':sample.included.length?'Сопоставимые подразделения: '+sample.included.length+' из '+total:'Нет сопоставимых подразделений';
 banner.append(UI.el('strong',label),
  UI.el('p',message||'Часть подразделений имеет неполные данные.'));
 const reasons=UI.el('details');reasons.append(UI.el('summary','Причины по подразделениям'));
 sample.pages.forEach((rows,index)=>{for(const org of sample.excluded){
  const row=rows.find(item=>item.org===org);
  if(!row?.complete)reasons.append(UI.el('p',org+' · '+(sample.pages.length===1?'анализируемый период':index===0?'базовый период':'анализируемый период')+' · '+(row?'пропусков: '+row.missing:'нет отчёта')));
 }});
 banner.append(reasons);
 if(sample.included.length){const button=UI.el('button',compareAvailable?'Сравнить только с полными отчётами':'Сравнить только сопоставимые','button secondary');
  button.type='button';button.addEventListener('click',()=>{
   window.referenceFilters.setOrganizations(sample.included);const heading=$('comparisonHeading');heading.tabIndex=-1;heading.focus();
  });banner.append(button);
 }
 root.append(banner);
}
function organizationRange(){return referencePanel('comparison')?scope?.overviewMode==='range':value('comparisonScope')==='range';}
function comparisonLayout(){const organizations=value('comparisonMode')==='organizations',ranges=value('periodComparisonScope')==='range',orgRange=value('comparisonScope')==='range';
 const dynamics=window.periodDynamics?.active()===true;
 window.periodDynamics?.update(scope);
 $('periodComparisonFilters').hidden=organizations;$('orgComparisonFilters').hidden=!organizations;
 for(const id of ['comparisonCharts','comparisonTable','comparisonCoverage','comparisonHelp','kpis']){
  if($(id))$(id).hidden=dynamics;
 }
 const help=$('comparisonHelp')?.nextElementSibling;
 if(help?.classList?.contains('quick-help'))help.hidden=dynamics;
 $('comparisonMetrics').closest?.('fieldset')?.toggleAttribute('hidden',dynamics);
 $('comparisonDynamics').hidden=!organizations;$('contributions').hidden=organizations||dynamics;
 $('periodComparisonSingle').hidden=ranges;$('periodComparisonRanges').hidden=!ranges;$('comparisonPeriodLabel').hidden=orgRange;$('comparisonRangeGroup').hidden=!orgRange;
}
function addBoundedPager(root,state,rows,run,total){
 if(total===0){window.sqlRowScroll?.reset(root);return;}
 const index=state.index,mine=state.ticket,revision=UI.revision,pages=Math.max(1,Math.ceil(total/50));
 const go=i=>{if(current(state,mine,revision)&&Number.isSafeInteger(i)&&i>=0&&i<pages&&i!==index)return run(i);return false;};
 if(window.sqlRowScroll?.attach(root,{index,size:50,total,count:rows.length,label:'Сравнение работ',direct:true,go}))return;
 const bar=UI.el('div',null,'change-pagination'),previous=UI.el('button','← Предыдущая','button secondary'),next=UI.el('button','Следующая →','button secondary');previous.type=next.type='button';previous.disabled=index===0;next.disabled=index+1>=pages;previous.addEventListener('click',()=>go(index-1));next.addEventListener('click',()=>go(index+1));bar.append(previous,UI.el('span','Показано '+rows.length+' из '+total,'muted small'),next);root.append(bar);
}
const comparisonFields=['comparisonTable','comparisonCoverage','comparisonCharts','comparisonDynamicsPlots','kpis'];
const contributionFields=['contributionResults','contributionCheck','referenceContributionPreview'];
function replaceComparison(mode){
 window.referenceDetail?.resetEmpty?.('comparison',mode==='periods');
 for(const id of comparisonFields)clear(id,'',false);
 $('kpis').classList.toggle('kpis',mode==='periods');
 $('comparisonCharts').setAttribute('aria-label',mode==='organizations'?'Графики сравнения подразделений':'Графики сравнения периодов');
}
async function comparison(index=0,paging=false){
 if(window.referenceDetail?.active&&!referencePanel('comparison'))return;
 if(!$('analyticsDetails').hidden)closeHistory('analytics',false);
 comparisonLayout();
 if(window.periodDynamics?.active()){
  // Cancel reads and exports, but keep the completed totals for this exact
  // filter snapshot. On return loading() makes them inert until revalidated.
  const totals=slot('comparison');
  const keep=Boolean(scope&&totals.renderedScope===scope&&totals.renderedRevision===UI.revision&&
   $('referenceComparisonTotals')?.hidden===false&&!$('comparison').dataset.empty);
  invalidate('comparison',keep);
  const contribution=invalidate('contribution',keep);
  if(!keep)totals.renderedRevision=contribution.renderedRevision=null;
  window.referenceDetail.resetEmpty('comparison',keep);
  return window.periodDynamics.refresh(scope,scope&&comparisonRanges());
 }
 if(emptyDatabase('comparison')||!scope)return;
 const mode=value('comparisonMode'),state=slot('comparison');
 const retain=referencePanel('comparison')&&selected()&&!$('comparison').dataset.empty&&
  state.renderedRevision===UI.revision&&A.sameDataContext(state.renderedScope,scope);
 window.referenceDetail?.resetEmpty?.('comparison',retain);
 const task=loading('comparison',[...comparisonFields,'referenceComparisonTotals'],paging,retain);
 const contributionTask=loading('contribution',contributionFields,false,retain);
 window.referenceDetail?.comparisonPending?.(true);
 let contributionInput=null;
 try{if(!selected()){window.referenceDetail?.resetEmpty?.('comparison');if(window.referenceDetail?.setEmpty?.('comparison','selection','Отметьте работы или группы в общих фильтрах.'))return;throw Error('Отметьте работы или группы для сравнения.');}
  if(mode==='organizations'){await departmentComparison(task,index);return;}
  const {before,after}=comparisonRanges(),s=scopeFor(after);
  const req=request(s,{percent:0,min_count:0,min_amount:0});
  const pair={...s,baseFrom:before.from,baseTo:before.to},selectedNames=workSelection(s);
  const [dashboard,windowPage]=await Promise.all([
   A.compare(api,pair,selectedNames,false,task.signal),
   s.data?A.dailyWindow(api,pair,{selectedNames,pageIndex:index},task.signal):
    api.unifiedComparisonWindow(req,{from:before.from,to:before.to},null,index,50)
  ]);
  if(!task.valid())return;
  const sample=referencePanel('comparison')?sampleFor(s,dashboard.organization_ranges):null;
  replaceComparison('periods');
  // The previous preview belongs to the old totals. Retire it in the same
  // paint as the totals, before starting the independent contribution read.
  if(retain&&task.s.renderedScope!==scope){
   for(const id of contributionFields)clear(id);
   if($('referenceContributionPreview'))$('referenceContributionPreview').hidden=true;
  }
  const page=windowPage.rows,summary=dashboard.summary;
  $('comparisonHelp').textContent=workScopeText(s)+' Второй интервал сравнивается с первым в указанной области расчёта. Прочерк означает, что значение нельзя рассчитать. При нулевой базе процент не рассчитывается.';
  const coverage=$('comparisonCoverage'),warnings=[];
  const beforeComplete=summary.before.complete,afterComplete=summary.after.complete;
  const beforeValues=observed(summary.before),afterValues=observed(summary.after);
  const beforeObserved=A.hasReports(summary.before),afterObserved=A.hasReports(summary.after);
  const compareAvailable=beforeObserved&&afterObserved;
  if(!beforeComplete||!afterComplete)warnings.push('Неполные данные '+(!beforeComplete&&!afterComplete?'базового и анализируемого периодов':!beforeComplete?'базового периода':'анализируемого периода')+
   (compareAvailable?'. Разница и проценты рассчитаны по доступным отчётам.':'. Показаны доступные показатели.')+' Пропуски не считаются нулём.');
  const missing=summary.before.missing+summary.after.missing;
  if(missing>0)warnings.push('Пропусков: '+missing+' (подразделение × период).');
  if([summary.before,summary.after].some(period=>period.amount_missing_rows||
     (period.complete&&Number.isFinite(observed(period)?.count)&&period.total.amount==null))){
   warnings.push('Итоги и разница по сумме учитывают заполненные ячейки. Покрытие может различаться.');
   for(const [label,period] of [['База',summary.before],['Анализ',summary.after]]){
    const note=averageNote(period);
    if(note)warnings.push(label+' · '+note);
   }
  }
  sampleNote(coverage,sample,warnings.join(' '),compareAvailable);
  for(const [label,total] of [['Первый интервал',summary.before],['Второй интервал',summary.after]]){
   if(total.complete)coverage.append(UI.el('p',label+': Полные данные · периодов '+total.periods,'muted small'));
  }
  contributionInput={before,after};
  if(!beforeObserved&&!afterObserved){
   window.sqlRowScroll?.reset($('comparisonTable'));
   window.referenceDetail?.resetEmpty?.('comparison');
   const advice='Проверьте наличие отчётов или выберите другие периоды. Пропуск не означает ноль.';
   if(window.referenceDetail?.setEmpty?.('comparison','range','Оба интервала неполны. '+advice))return;
   clear('comparisonTable','Нет доступных значений для сравнения: оба интервала неполны. '+advice);
   return;
  }
  if(referencePanel('comparison')){
   const headers=['Показатель',caption(before)+' · база',caption(after)+' · текущий','Изменение'];
   const rows=['amount','count','average'].map(metric=>{
    const now=afterValues?.[metric],old=beforeValues?.[metric];
    const [d,p]=difference(summary,metric);
    const label=metric==='average'?'Сумма / количество по сопоставимым строкам':titles[metric];
    return [label,fmt(old,metric),fmt(now,metric),Number.isFinite(d)?delta(d,metric)+(Number.isFinite(p)?' · '+percent(p):''):'—'];
   });
   const coverage=[['База',beforeValues],['Анализ',afterValues]].map(([label,values])=>{
    const text=A.averageCoverage(values);return text?label+' · '+text:'';
   });
   window.referenceDetail.periodTotals?.(headers,rows,[warnings[0],...coverage].filter(Boolean).join(' '));
  }
  const onlyOne=beforeObserved!==afterObserved;
  const periods=[before,after].map(range=>({
   type:s.displayType,start:range.from,actualStart:range.from,end:visibleEnd(range),partial:true
  }));
  const data=[beforeValues,afterValues].map(total=>new Map([['total',total??{count:null,amount:null,average:null}]]));
  for(const metric of comparisonMetrics){
   const now=afterValues?.[metric],old=beforeValues?.[metric],card=UI.el('div',null,'kpi');
   const totalDiff=difference(summary,metric);
   card.append(UI.el('span',titles[metric]+' · анализируемый период'),UI.el('strong',fmt(now,metric)),
    UI.el('small',totalDiff[0]==null?'Сравнение недоступно':[delta(totalDiff[0],metric),percent(totalDiff[1])].join(' · ')));
   $('kpis').append(card);
   const section=UI.el('section',null,'metric-chart'),plot=UI.el('div',null,'metric-plot');
   section.append(UI.el('h3',titles[metric]),plot);
   $('comparisonCharts').append(section);
   UI.drawChart(periods,new Set(s.organizations),metric,plot,{
    chart:'bar',comparison:true,categories:['total'],data,label:()=>titles[metric],
    periodLabels:['Базовый период','Анализируемый период']
   });
   const availableRange=afterObserved?after:before;
   const combinedRange={...s,from:before.from<after.from?before.from:after.from,to:before.to>after.to?before.to:after.to};
   const headers=onlyOne?['Работа / группа',afterObserved?'Значение сейчас':'Значение раньше']:
    ['Работа / группа','Значение раньше','Значение сейчас','Разница','Изменение, %'];
   const raw=[],rows=[];
   function append(label,rawLabel,b,a,d,p){
    if(!Number.isFinite(b)&&!Number.isFinite(a))return;
    raw.push(onlyOne?[rawLabel,afterObserved?a:b]:[rawLabel,b,a,d,p]);
    rows.push(onlyOne?[label,fmt(afterObserved?a:b,metric)]:[label,fmt(b,metric),fmt(a,metric),delta(d,metric),percent(p)]);
   }
   append('Итого по выбранным работам','Итого по выбранным работам',old,now,...totalDiff);
   for(const entry of page){
    const measure=entry[metric]||{};
    const b=entry.observed_before?.[metric]??measure.base??(beforeComplete&&!afterComplete?entry.available?.[metric]:null);
    const a=entry.observed_after?.[metric]??measure.current??(afterComplete&&!beforeComplete?entry.available?.[metric]:null);
    append(itemButton(entry,onlyOne?{...s,...availableRange}:combinedRange),entryLabel(entry),b,a,measure.delta??null,measure.percent??null);
   }
   if(rows.length){
    const dates=s.data?caption(before)+' / '+caption(after):onlyOne?caption(availableRange):caption(before)+' / '+caption(after);
    UI.table($('comparisonTable'),metric,dates,headers,rows,A.tableOutput(s,{
     csvRows:raw,csvContext:fullExport(task,req,'comparison',metric,{before:{from:before.from,to:before.to}})
    },outputCurrent(task,s),[['Базовый период',caption(before)],['Анализируемый период',caption(after)],['Состав',workScopeText(s)]]));
   }
  }
  task.s.index=index;addBoundedPager($('comparisonTable'),task.s,page,i=>comparison(i,true),windowPage.total_rows);
 }catch(error){
  if(task.valid())window.referenceDetail?.resetEmpty?.('comparison');
  contributionInput=null;task.error(error);contributionTask.error(error);
 }
 finally{
  task.done();contributionTask.done();
  if(task.valid()&&contributionInput){
   task.s.captured=contributionInput;
   if(!$('contributions').hidden)await contributions();
  }
  if(task.valid())window.referenceDetail?.comparisonPending?.(false);
 }
}
function organizationTotals(s,totals,organizations){
 const title='Итоги по подразделениям',section=UI.el('section',null,'metric-table');
 const scroll=UI.el('div',null,'table-scroll'),table=UI.el('table',null,'table');
 scroll.tabIndex=0;scroll.setAttribute('role','region');scroll.setAttribute('aria-label',title);
 const head=UI.el('thead'),header=UI.el('tr'),body=UI.el('tbody');
 for(const text of ['Подразделение',titles.amount,titles.count,'Доля суммы',titles.average]){
  const cell=UI.el('th',text);cell.setAttribute('scope','col');header.append(cell);
 }
 head.append(header);
 for(const org of s.organizations){
  const {amount,count,average}=totals.get(org),row=UI.el('tr'),label=UI.el('th',org);
  label.setAttribute('scope','row');row.append(label);
  const share=organizations.get(org)?.amount_share;
  for(const text of [fmt(amount,'amount'),fmt(count,'count'),percent(share),fmt(average,'average')])row.append(UI.el('td',text));
  body.append(row);
 }
 table.append(head,body);scroll.append(table);section.append(UI.el('h3',title),scroll);$('kpis').append(section);
}
async function departmentComparison(task,index){
 const range=referencePanel('comparison')?scope:value('comparisonScope')==='range'?fieldsRange('comparisonRangeStart','comparisonRangeEnd'):fieldsRange('comparisonPeriod'),s=scopeFor(range),chosen=[...comparisonMetrics];let baseOrg=value('comparisonBaseOrg');
 const reference=referencePanel('comparison');
 if(!s.organizations.includes(baseOrg))baseOrg=s.organizations[0];
 const all=s.allNames===true;
 const names=all?[]:window.analysisSummary.topLevelWorkRows((s.nameRows||[]).filter(row=>s.selectedKeys.includes(row.key))).slice(0,50);
 if(!all&&!names.length)throw Error('Выберите работы для сравнения.');
 const workPage=await api.unifiedOrganizationWorkWindow(
  request(all?s:{...s,selectedNames:names.map(row=>row.name)}),all?index:0,50,
  all?null:names.map(row=>row.key),task.signal,s.data,baseOrg
 );
 if(!task.valid())return;
 const organizations=workPage.organizations;
 if(!Array.isArray(organizations)||organizations.length!==s.organizations.length||
    !s.organizations.every(org=>organizations.some(row=>row.org===org)))throw Error('Неверный состав подразделений для сравнения.');
 const included=organizations.filter(row=>row.complete).map(row=>row.org);
 const sample={included,excluded:s.organizations.filter(org=>!included.includes(org)),pages:[organizations]};
 const perName=workPage?.rows??[];
 const byOrganization=new Map(organizations.map(row=>[row.org,row]));
 const singlePeriod=!organizationRange()&&s.from===s.to;
 const dynamics=await readDepartmentDynamics(task,s,singlePeriod?{byOrganization,interval:workPage.interval}:null);
 if(!task.valid())return;
 replaceComparison('organizations');
 const coverage=$('comparisonCoverage'),warnings=[];
 if(organizations.some(org=>!org.complete))warnings.push('Сравнение по доступным отчётам. Разница и проценты требуют данных у обоих подразделений.');
 if(organizations.some(org=>org.amount_missing_rows))warnings.push('Итоги, доли и разница по сумме рассчитаны по заполненным ячейкам. Покрытие может различаться.');
 sampleNote(coverage,reference?sample:null,warnings.join(' '),true);
 if(reference){$('comparisonBaseOrg').replaceChildren(...s.organizations.map(org=>{const option=UI.el('option',org);option.value=org;return option;}));$('comparisonBaseOrg').value=baseOrg;}
 $('comparisonHelp').textContent=(s.excludedGroupKeys?.length?workScopeText(s)+' ':'')+'Разница относительно '+baseOrg+'. При нулевой базе процент не рассчитывается. Для одной работы укажите «Работы» и «Показатели сравнения».';
 const unknown={count:null,amount:null,average:null};
 const totals=new Map(s.organizations.map(org=>[org,observed(byOrganization.get(org))??unknown]));
 organizationTotals(s,totals,byOrganization);
 const historyScope={...s,historyMetrics:chosen};
 for(const metric of chosen){const raw=[],rows=[];
  const cells=(org,values)=>{
   const row=values.find(o=>o.org===org),n=observed(row)?.[metric]??null;
   if(org===baseOrg)return [n];
   const changes=row?.differences?.[metric];
   if(!Array.isArray(changes)||changes.length!==2)throw Error('Нет результатов сравнения подразделений.');
   return [n,...changes];
  };
  const make=(label,values)=>[label,...s.organizations.flatMap(org=>cells(org,values).map((n,i)=>i===0?fmt(n,metric):i===1?delta(n,metric):percent(n)))];
  const makeRaw=(label,values)=>[label,...s.organizations.flatMap(org=>cells(org,values))];
  rows.push(make('Итого по выбранным работам',organizations));raw.push(makeRaw('Итого по выбранным работам',organizations));
  for(const item of perName){const button=all?itemButton(item.entry,historyScope,null,'analytics',item.entry.name):itemButton(item.entry,historyScope);
   rows.push(make(button,item.rows));raw.push(makeRaw(all?item.entry.name:entryLabel(item.entry),item.rows));}
  const headers=['Работа / группа',...s.organizations.flatMap(org=>org===baseOrg?[org]:[org,org+' · разница',org+' · %'])];
  const table=$('comparisonTable'),dates=caption(range);
  const isCurrent=outputCurrent(task,s);
  UI.table(table,metric,dates,headers,rows,A.tableOutput(s,{csvRows:raw,csvContext:fullExport(task,request(s),'organizations',metric,{baseOrg})},
   isCurrent,[['Базовое подразделение',baseOrg],['Состав',workScopeText(s)]]));
  const context=s.data?A.outputContext(s).map(([key,value])=>key+': '+value).join(' · ')+' · Базовое подразделение: '+baseOrg+' · ':'';
  UI.addTablePrint?.(table,'Сравнение подразделений · '+titles[metric],dates+' · '+context+workScopeText(s),headers,rows,isCurrent);
  const plot=UI.el('div',null,'metric-plot');$('comparisonCharts').append(UI.el('h3',titles[metric]+' · '+caption(range)),plot);
  UI.drawChart([{type:s.displayType,...workPage.interval}],new Set(s.organizations),metric,plot,{chart:'bar',seriesType:'organizations',categories:s.organizations,data:[totals],hideZeroRankingRows:false,rankingHint:!organizationRange()});
 }
 if(all&&workPage){task.s.index=index;addBoundedPager($('comparisonTable'),task.s,perName,i=>comparison(i,true),workPage.total_rows);}
 else window.sqlRowScroll?.reset($('comparisonTable'));
 departmentDynamics(task,s,range,chosen,unknown,dynamics);
}
async function readDepartmentDynamics(task,s,singlePeriod){
 try{
  const {historyGrouping:grouping}=await A.periodSpan(api,s);
  if(!task.valid())return;
  const read=organizations=>s.data?A.dailyTrend(api,{...s,organizations},grouping,{kind:'organizations'},workSelection(s),task.signal):
   api.nativeOrganizationTrends(s.revision,s.type,s.from,s.to,organizations,null,grouping,workSelection(s));
  const trends=singlePeriod?{granularity:'period',series:s.organizations.map(organization=>({
   organization,points:[{...singlePeriod.byOrganization.get(organization),interval:singlePeriod.interval}]
  }))}:await read(s.organizations.slice(0,8));
  if(!task.valid())return;
  for(let offset=8;!singlePeriod&&offset<s.organizations.length;offset+=8){
   const page=await read(s.organizations.slice(offset,offset+8));
   if(!task.valid())return;
   trends.series.push(...page.series);
  }
  return {trends,grouping};
 }catch(error){return {error};}
}
function departmentDynamics(task,s,range,chosen,unknown,dynamics){
 try{
  if('error' in dynamics)throw dynamics.error;
  const {trends,grouping}=dynamics;
  const first=trends.series[0]?.points||[];
  if(!first.length){clear('comparisonDynamicsPlots','Нет периодов для отображения.',false);return;}
  const periods=window.analysisSummary.timelinePeriods(first,trends.granularity,grouping==='day'?{...s,displayType:'day'}:s);
  const seriesByOrganization=new Map(trends.series.map(series=>[series.organization,series.points]));
  const data=first.map((_,i)=>new Map(s.organizations.map(org=>[org,observed(seriesByOrganization.get(org)?.[i])??unknown])));
  const pointNotice=(i,shown)=>{
   const missing=shown.filter(org=>{const item=seriesByOrganization.get(org)?.[i];return !observed(item)||incomplete(item);});
   return missing.length?'Неполные данные: '+missing.join(', ')+'.':'';
  };
  for(const metric of chosen){
   const plot=UI.el('div',null,'metric-plot');$('comparisonDynamicsPlots').append(UI.el('h3',titles[metric]+' · '+caption(range)),plot);
   UI.drawChart(periods,new Set(s.organizations),metric,plot,{chart:'line',seriesType:'organizations',categories:s.organizations,data,pointNotice});
   const root=$('comparisonDynamicsPlots'),tableRoot=UI.el('div');
   tableRoot.className='comparison-dynamics-table';
   root.append(tableRoot);
   const headers=['Период',...s.organizations,'Неполные данные'];
   const raw=periods.map((period,i)=>[
    dateLabel(period.actualStart)+(period.actualStart===period.end?'':' — '+dateLabel(period.end)),
    ...s.organizations.map(org=>data[i].get(org)[metric]??null),pointNotice(i,s.organizations)
   ]);
   const title='Значения по периодам · '+titles[metric];
   const pageSize=50;
   const render=index=>{
    if(!task.valid())return false;
    window.sqlRowScroll?.reset(tableRoot);
    tableRoot.replaceChildren();
    const visible=raw.slice(index*pageSize,(index+1)*pageSize);
    const rows=visible
     .map(([period,...cells])=>[period,...cells.slice(0,-1).map(n=>fmt(n,metric)),cells.at(-1)]);
    const isCurrent=outputCurrent(task,s);
    UI.table(tableRoot,metric,caption(range),headers,rows,A.tableOutput(s,{title,totalRow:false,csvRows:s.data?visible:raw,csvContext:{
     allRows:true,metadata:[['Подразделения',s.organizations.join(', ')],['Работы и группы',s.excludedGroupKeys?.length?excludedWorksLabel:s.allNames?'Все':s.selectedNames.join(', ')]]
    }},isCurrent,[['Состав',workScopeText(s)]]));
    if(raw.length>pageSize)window.sqlRowScroll?.attach(tableRoot,{
     index,size:pageSize,count:rows.length,total:raw.length,label:title,direct:true,go:render
    });
    const context=s.data?A.outputContext(s).map(([key,value])=>key+': '+value).join(' · ')+' · ':'';
    UI.addTablePrint?.(tableRoot,title,caption(range)+' · '+context+workScopeText(s),headers,rows,isCurrent);
    return true;
   };
   render(0);
  }
 }catch(error){if(task.valid())clear('comparisonDynamicsPlots','Не удалось загрузить график. '+textError(error),false);}
}
async function contributions(index=0,paging=false){
 const input=slot('comparison').captured;
 if(!scope||!input||value('comparisonMode')!=='periods')return;
 const task=loading('contribution',contributionFields,paging);
 try{const {before,after}=input,s=scopeFor(after),chosen=metrics().filter(m=>m!=='average');
  if(index===0)task.s.metricTotals={};const metricTotals=task.s.metricTotals||{};
  const result=await Promise.all(chosen.map(metric=>index>0&&Number.isSafeInteger(metricTotals[metric])&&index*50>=metricTotals[metric]?null:api.nativeCompositionPageAtPage(compositionRequest(s,{percent:0,min_count:0,min_amount:0}),{from:before.from,to:before.to},'contributions',metric,index,null,s.data)));
  if(!task.valid())return;clear('contributionResults','',false);clear('contributionCheck','',false);
  $('contributionCheck').append(UI.el('p',s.excludedGroupKeys?.length?excludedWorksLabel+'.':s.allNames?'Область расчёта: все работы.':'Область расчёта: отмеченные работы и группы.','muted small'));
  const partial=result.filter(page=>page&&(!page.baseComplete||!page.currentComplete));
  if(partial.length)$('contributionCheck').append(UI.el('p','Показаны доступные значения. Изменение и вклад рассчитаны по работам, для которых показатель доступен в обоих интервалах.','warn small'));
  if(referencePanel('comparison')&&index===0){
   const page=result[0], metric=chosen[0];
   const rows=(page?.rows||[]).filter(row=>Number.isFinite(row.delta)).slice(0,3)
    .map(row=>[entryLabel(row,workLabel(row.name)),delta(row.delta,metric),changeColor(window.analysisSummary.displayedChange(row.delta,metric,fmt).direction)]);
   window.referenceDetail.contributionPreview?.(rows,metric,Boolean(page&&(!page.baseComplete||!page.currentComplete)));
  }
  result.forEach((page,i)=>{const metric=chosen[i];if(!page)return;metricTotals[metric]=page.total_rows;
   if(page.check){
    const check=page.check;$('contributionCheck').append(UI.el('p',titles[metric]+': сумма вкладов '+fmt(check.sum,metric)+'; общее изменение '+fmt(check.delta,metric)+' — '+(check.reconciled?'совпадает':'расхождение '+fmt(check.residual,metric)),check.reconciled?'positive small':'negative small'));
   }else if(!page.rows.length)return;
   const rows=page.rows.map(row=>[itemButton(row,{...s,from:before.from<after.from?before.from:after.from,to:before.to>after.to?before.to:after.to}),fmt(row.base,metric),fmt(row.current,metric),delta(row.delta,metric),percent(row.percent),percent(row.contribution)]);
   UI.table($('contributionResults'),metric,caption(before)+' / '+caption(after),['Услуга / группа','Значение раньше','Значение сейчас','Изменение значения','Изменение, %','Вклад в общее изменение, %'],rows,{totalRow:false,
    headerHelp:[
     null, null, null, null,
     'Изменение значения / модуль прежнего значения × 100%. При нулевой базе процент недоступен.',
     'Изменение работы / изменение общего итога × 100%. Вклад может быть отрицательным или больше 100%, если изменения других работ его компенсируют. При нулевом общем изменении доля недоступна.'
    ],
    csvContext:fullExport(task,compositionRequest(s),'contributions',metric,{before:{from:before.from,to:before.to}}),
    csvRows:page.rows.map(r=>[entryLabel(r),r.base,r.current,r.delta,r.percent,r.contribution])});
  });
  task.s.metricTotals=metricTotals;const total=Math.max(0,...chosen.map(metric=>metricTotals[metric]||0));pager('contribution',{total_rows:total,count:Math.max(0,...result.filter(Boolean).map(p=>p.rows.length))},index);
 }catch(error){if(task.valid())window.referenceDetail?.contributionPreview?.([],null,false);task.error(error);}finally{task.done();}
}
async function structure(){
 if(emptyDatabase('structurePanel'))return;
 const sourceId=scope?.data?.source_id??null,state=slot('structure');
 if((state.sourceId??null)!==sourceId)clear('structureResults');
 state.sourceId=sourceId;
 const task=loading('structure',['structureResults']);
 try{if(!scope)throw Error('Выберите период.');if(value('structureScope')!=='all'&&!selected()){if(window.referenceDetail?.setEmpty?.('structurePanel','selection'))return;throw Error('Отметьте работы или выберите все выполненные работы.');}
  const useShared=referencePanel('structurePanel'),shared=useShared?sharedRanges():null;
  const before=shared?.before.from?shared.before:fieldsRange('structureBase');
  const after=shared?shared.after:fieldsRange('structureCurrent');
  const metric=value('structureMetric'),s=scopeFor(after,value('structureScope')==='all'?{selectedNames:[],selectedKeys:[],excludedGroupKeys:[],allNames:true}:{});
  const selectedLimit=Number(value('structureLimit'));
  const page=sourceId?await api.nativeDailyStructure({
   request:A.dailyPair({...s,baseFrom:before.from,baseTo:before.to}),selectedNames:workSelection(s),
   metric,structureLimit:selectedLimit
  },task.signal):await api.nativeCompositionPage(compositionRequest(s,{percent:0,min_count:0,min_amount:0}),{from:before.from,to:before.to},'structure',metric,null,selectedLimit);
  if(!task.valid())return;window.referenceDetail?.resetEmpty?.('structurePanel');clear('structureResults');const root=$('structureResults');
  if(!page.currentComplete&&!page.currentAvailable){if(window.referenceDetail?.setEmpty?.('structurePanel','range'))return;clear('structureResults','Нет доступных значений за анализируемый период.');return;}
  if(s.excludedGroupKeys?.length)root.append(UI.el('p',excludedWorksLabel+'.','muted small'));
  root.append(UI.el('p',(page.currentComplete?'Итог: ':'Частичный итог: ')+fmt(page.total,metric),'small'));
  const warnings=[];
  const baselineAvailable=page.baseAvailable||page.baseComplete;
  if(!page.currentComplete||(baselineAvailable&&!page.baseComplete))warnings.push(page.sharesValid?'Доли рассчитаны от доступного итога каждого периода.':'Показаны доступные значения.');
  if(!page.sharesValid||(baselineAvailable&&page.baseSharesValid===false))warnings.push('Доли рассчитываются при положительном итоге и отсутствии отрицательных значений.');
  if(!baselineAvailable)warnings.push('За базовый период нет доступных значений.');
  if(warnings.length)root.append(UI.el('p',warnings.join(' '),'warn small'));
  const visible=page.rows.filter(row=>Number.isFinite(row.current)&&row.current!==0);
  if(visible.length<selectedLimit)root.append(UI.el('p','Показано '+visible.length+' из '+selectedLimit+': у остальных нет ненулевых значений за этот период.','muted small'));
  if(!visible.length){root.append(UI.el('p','Нет ненулевых значений за выбранный период. Нулевые строки рейтинга скрыты.','muted small'));return;}
  const baselineValid=baselineAvailable;
  const label=row=>row.other?row.name:itemButton(row,{...s,from:before.from<after.from?before.from:after.from,to:before.to>after.to?before.to:after.to});
  const raw=visible.map(row=>baselineValid?
   [entryLabel(row),row.base,row.current,row.baseShare,row.share,row.cumulative,row.shareChange]:
   [entryLabel(row),row.current,row.share,row.cumulative]);
  const rows=visible.map(row=>baselineValid?
   [label(row),fmt(row.base,metric),fmt(row.current,metric),percent(row.baseShare),percent(row.share),percent(row.cumulative),Number.isFinite(row.shareChange)?(row.shareChange>0?'+':'')+row.shareChange.toLocaleString('ru-RU',{minimumFractionDigits:1,maximumFractionDigits:1})+' п.п.':'—']:
   [label(row),fmt(row.current,metric),percent(row.share),percent(row.cumulative)]);
  const headers=baselineValid?['Услуга / группа','Значение раньше','Значение сейчас','Доля раньше','Доля сейчас','Накопленная доля','Изменение доли']:
   ['Услуга / группа','Значение сейчас','Доля сейчас','Накопленная доля'];
  const help=UI.el('details',null,'structure-table-help');
  help.append(UI.el('summary','ⓘ Как читать состав работ'),UI.el('p','Доля показывает вклад работы в итог своего периода. Накопленная доля складывается из долей до текущей строки включительно. Изменение доли выражается в процентных пунктах. Строка «Остальные услуги» объединяет работы за пределами выбранного топа.'));
  root.append(help);
  UI.table(root,metric,caption(before)+' / '+caption(after),headers,rows,{totalRow:false,csvRows:raw,
   csvContext:fullExport(task,compositionRequest(s),'structure',metric,{before:{from:before.from,to:before.to},limit:selectedLimit})});
  const plot=UI.el('div',null,'metric-plot');root.append(plot);
  const key=row=>row.other?'others':row.key;
  UI.drawChart([{type:s.displayType,start:after.from,end:visibleEnd(after)}],new Set(s.organizations),metric,plot,
   {chart:'bar',orientation:orientation(),categories:visible.map(key),limit:visible.length,
    data:[new Map(visible.map(r=>[key(r),{[metric]:r.current}]))],label:k=>{const row=visible.find(r=>key(r)===k);return entryLabel(row,workLabel(row.name));}});
 }catch(error){task.error(error);}finally{task.done();}
}
async function patterns(mode,index=0,paging=false){
 const sourceId=scope?.data?.source_id??null;
 if(emptyDatabase(mode+'Panel'))return;
 const name=mode==='usual'?'usual':'regularity',ids=[name+'Results',name+'Coverage'];
 const state=slot(name);
 if((state.sourceId??null)!==sourceId)for(const id of ids)clear(id);
 state.sourceId=sourceId;
 const task=loading(name,ids,paging);
 try{if(!scope||!selected()){if(scope&&window.referenceDetail?.setEmpty?.(name+'Panel','selection','Отметьте работы или группы в общих фильтрах.'))return;throw Error('Отметьте услуги или группы в списке работ.');}const normal=referencePanel(mode==='usual'?'usualPanel':'regularityPanel'),range=mode==='usual'&&!normal?fieldsRange('usualPeriod'):scope,s=scopeFor(range),windowSize=Number(value(mode==='usual'?'usualWindow':'regularityGap'));
  const opts={search:mode==='usual'?'':value('regularitySearch'),status:mode==='usual'?'all':value('regularityStatus')};
  if(!Number.isInteger(windowSize)||windowSize<1||windowSize>120)throw Error('Введите целое число периодов от 1 до 120.');
  if(normal){
   if(mode==='usual')opts.range_window=true;
   else if(($('regularityUseBaseline')?.checked??true)&&scope.baseFrom&&scope.baseTo)opts.baseline={from:scope.baseFrom,to:scope.baseTo};
  }
  const req=request(s,{method:'range',percent:mode==='usual'?number('usualPercent'):0,min_count:0,min_amount:0});
  const readNamedPage=mode==='usual'?api.unifiedDailyDeviationsPage:api.unifiedDailyFrequencyPage;
  const page=sourceId?await readNamedPage({request:req,windowSize,options:opts,pageIndex:index,dailyData:s.data},task.signal):
   await api.unifiedPatternPageAtPage(req,mode,windowSize,opts,index,task.signal);
  if(!task.valid())return;window.referenceDetail?.resetEmpty?.(name+'Panel');clear(name+'Results','',false);clear(name+'Coverage','',false);
  const coverage=$(name+'Coverage');
  if(s.excludedGroupKeys?.length)coverage.append(UI.el('p',excludedWorksLabel+'.','muted small'));
  const baselineCaption=opts.baseline?caption({...s,...opts.baseline}):sampleCaption(page.baseline_from,page.baseline_to,s.displayType);
  coverage.append(UI.el('p','История: '+baselineCaption+'. '+(mode==='usual'?
   'Исторических окон с отчётами: '+page.used+' из '+page.expected+'.':
   'Периодов с отчётами: '+page.used+' из '+page.expected+'. В истории: '+page.previous_used+(opts.baseline?'':' из '+windowSize)+'.')
   +(page.current_complete?'':' Анализируемый интервал неполон.'),'muted small'));
  if(mode==='usual'){
   const warnings=[];
   if(!page.current_complete)warnings.push('Показатели рассчитаны по доступным отчётам. Пропуски могут влиять на отклонение.');
   if(page.current_amount_incomplete&&(usualMetrics.has('amount')||usualMetrics.has('average')))warnings.push('В некоторых строках сумма не указана. Показана сумма заполненных ячеек.');
   if(page.used<2)warnings.push('Для оценки отклонения нужны минимум два исторических окна с отчётами.');
   if(warnings.length)$(name+'Coverage').append(UI.el('p',warnings.join(' '),'warn small'));
   if(usualMetrics.has('amount')||usualMetrics.has('average'))$(name+'Coverage').append(UI.el('p','Среднее рассчитано по строкам с суммой и сопоставимым количеством. При нулевой базе процент недоступен.','muted small'));
  }else if(normal){
   $(name+'Coverage').append(UI.el('p','Для частоты учитываются календарные периоды, в которых есть отчёты выбранных подразделений в пределах соответствующего диапазона.','muted small'));
   if(sourceId)coverage.append(UI.el('p','Строка с неизвестной суммой учитывается как признак активности. При нулевом количестве и нулевой сумме активность не учитывается.','muted small'));
  }
  const root=$(name+'Results');
  if(!page.rows.length&&window.referenceDetail?.setEmpty?.(name+'Panel',page.used?'filtered':'range',page.used?'Попробуйте изменить условия отбора или выбор работ.':undefined)){pager(name,page,index);return;}
  if(!page.rows.length)root.append(UI.el('p','Нет услуг по выбранным фильтрам.','muted small'));
  const historyScope={...s,from:page.baseline_from<s.from?page.baseline_from:s.from,
   to:opts.baseline?.to>s.to?opts.baseline.to:s.to};
  if(mode==='usual')for(const metric of usualMetrics){const headers=['Услуга / группа','Среднее раньше','Сейчас','Отклонение','Отклонение, %','Оценка'];const rows=page.rows.map(row=>{const m=row[metric];return [row.key?itemButton(row,historyScope):row.name,fmt(m.base,metric),fmt(m.current,metric),delta(m.delta,metric),percent(m.percent),UI.el('span',usualLabels[m.status]||m.status,m.status==='high'?'numeric-rise':m.status==='low'?'numeric-fall':'')];});const dates='Среднее: '+baselineCaption+'. Анализ: '+caption(s);UI.table(root,metric,dates,headers,rows,{
   totalRow:false,headerHelp:[
    null,
    'Количество и сумма усредняются по окнам с данными для соответствующего показателя. Частичное среднее на единицу количества использует парные сумму и количество сопоставимых строк.',
    null, null,
    null,
    'Для оценки нужны хотя бы два предыдущих окна с данными по показателю. Отклонение отмечается при достижении порога, а при нулевой базе — при любом ненулевом изменении.'
   ],
   csvContext:fullExport(task,req,'usual',metric,{options:opts,window:windowSize}),csvRows:page.rows.map(row=>{const m=row[metric];return [entryLabel(row),m.base,m.current,m.delta,m.percent,usualLabels[m.status]||m.status];})});
   if(!sourceId)UI.addTablePrint?.(root,'Отклонения · '+titles[metric],dates+' · '+coverage.textContent,headers,rows,task.valid);
  }
  else {const raw=page.rows.map(row=>[entryLabel(row),page.used?row.hits:null,row.frequency,page.previous_used?row.previousHits:null,row.previousFrequency,Number.isFinite(row.frequency)&&Number.isFinite(row.previousFrequency)?row.frequency-row.previousFrequency:null,row.first,row.last,row.trailing,(row.statuses||[]).map(s=>regularLabels[s]||s).join('; ')]);const rows=raw.map((row,i)=>[itemButton(page.rows[i],historyScope),row[1]??'—',percent(row[2]),row[3]??'—',percent(row[4]),Number.isFinite(row[5])?fmt(row[5],'count')+' п. п.':'—',row[6]||'—',row[7]||'—',row[8]??'—',row[9]]);const headers=['Услуга / группа','Была в периодах','Частота сейчас, %','Была раньше','Частота раньше, %','Разница частоты, п. п.','Впервые в истории','Последний раз','Подряд без активности','Что это значит'];UI.table(root,'count',caption(s),headers,rows,{title:'Как часто выполнялись услуги',totalRow:false,csvRows:raw,
   headerHelp:[
    null, null,
    'Число периодов с активностью / число периодов с доступными отчётами в анализируемом диапазоне × 100%.',
    null,
    'Число периодов с активностью / число периодов с доступными отчётами в базовом диапазоне × 100%.',
    null, null, null,
    'Число периодов подряд без активности в доступных отчётах к концу диапазона. Период совсем без отчётов прерывает подсчёт.',
    null
   ],
   csvContext:fullExport(task,req,'regularity','count',{options:opts,window:windowSize})});
   if(!sourceId)UI.addTablePrint?.(root,'Частота выполнения работ',caption(s)+' · '+coverage.textContent,headers,rows,task.valid);
  }
  pager(name,page,index);
 }catch(error){task.error(error);}finally{task.done();}
}
function clearExtended(){
 window.periodDynamics?.clear();
 window.referenceDetail?.resetEmpty?.('comparison');
 window.referenceDetail?.comparisonPending?.(false);
 for(const name of channels.keys())invalidate(name).renderedRevision=null;
 for(const id of [...comparisonFields,'contributionResults','contributionCheck','structureResults','usualResults','usualCoverage',
  'regularityResults','regularityCoverage','changesResults','changesWarnings','changesSummary'])clear(id);
 $('analyticsDetails').hidden=true;$('changeDetails').hidden=true;
}

const localPeriods={
 comparison:['basePeriod','currentPeriod','baseRangeStart','baseRangeEnd','currentRangeStart','currentRangeEnd','comparisonPeriod','comparisonRangeStart','comparisonRangeEnd'],
 structure:['structureBase','structureCurrent'],
 changes:['changesFrom','changesTo']
};
function periodExpected(id){
 if(!scope)return null;
 if(['basePeriod','baseRangeStart','structureBase'].includes(id))return scope.baseFrom;
 if(id==='baseRangeEnd')return scope.baseTo||scope.baseFrom;
 if(['currentRangeStart','comparisonRangeStart','changesFrom'].includes(id))return scope.from;
 return scope.to;
}
function updatePeriodOverrides(){
 for(const [name,ids] of Object.entries(localPeriods)){
  const indicator=$(name+'PeriodOverride');if(!indicator)continue;
  const organizations=name==='comparison'&&value('comparisonMode')==='organizations';
  const mode=organizations?'comparisonScope':'periodComparisonScope';
  const activeIds=name!=='comparison'?ids:organizations?
   value(mode)==='range'?['comparisonRangeStart','comparisonRangeEnd']:['comparisonPeriod']:
   value(mode)==='range'?['baseRangeStart','baseRangeEnd','currentRangeStart','currentRangeEnd']:['basePeriod','currentPeriod'];
  const different=Boolean(scope)&&activeIds.some(id=>{
   const control=$(id);
   if(!control?.dataset.unifiedTouched)return false;
   const kind=name==='changes'?changesKind:scope.displayType,expected=periodExpected(id);
   const expectedInput=window.nativePeriodSelection?.fromIsoDate?.(expected,kind)||expected;
   return control.value!==expectedInput;
  });
  indicator.hidden=!different&&!(name==='comparison'&&scope&&$(mode)?.dataset.unifiedTouched&&value(mode)!==(scope.overviewMode==='range'?'range':'single'))&&
    !(name==='changes'&&scope&&(changesKind!==scope.displayType||value('changesMethod')==='range'));
 }
}
function resetLocalPeriod(name){
 if(!scope)return;
 for(const id of localPeriods[name]||[])if($(id)?.dataset)delete $(id).dataset.unifiedTouched;
 if(name==='comparison')for(const id of ['periodComparisonScope','comparisonScope'])if($(id)?.dataset)delete $(id).dataset.unifiedTouched;
 if(name==='changes'){changesKind=scope.displayType;$('changesType').value=changesKind;$('changesMethod').value='previous';}
 resetScope(scope);
}
function resetScope(next){
 if(!next){
  scope=null;clearExtended();
  if(window.periodDynamics?.active())return window.periodDynamics.refresh(null);
  return;
 }
 scope=copyScope(next);
 scope.workspaceToken??=window.sharedWorkspace?.state?.workspace_token;
 const refreshingComparison=referencePanel('comparison')&&activeView==='dashboard'&&$('advancedAnalytics').open;
 for(const name of channels.keys())if(!refreshingComparison||!['comparison','contribution'].includes(name))invalidate(name);
 $('analyticsDetails').hidden=true;$('changeDetails').hidden=true;
 const force=dateKind!==scope.displayType;dateKind=scope.displayType;
 if(force){for(const ids of Object.values(localPeriods))for(const id of ids)if($(id)?.dataset)delete $(id).dataset.unifiedTouched;for(const id of ['periodComparisonScope','comparisonScope'])if($(id)?.dataset)delete $(id).dataset.unifiedTouched;}
 const before=scope.baseFrom||'',beforeEnd=scope.baseTo||before;
 for(const id of ['periodComparisonScope','comparisonScope'])if(!$(id)?.dataset.unifiedTouched)$(id).value=scope.overviewMode==='range'?'range':'single';
 for(const id of ['basePeriod','baseRangeStart','structureBase'])setDate(id,scope.displayType,before,force);
 setDate('baseRangeEnd',scope.displayType,beforeEnd,force);
 for(const id of ['currentPeriod','currentRangeEnd','comparisonPeriod','comparisonRangeEnd','structureCurrent','usualPeriod'])setDate(id,scope.displayType,scope.to,force);
 for(const id of ['currentRangeStart','comparisonRangeStart'])setDate(id,scope.displayType,scope.from,force);
 if(!changesKind||force){$('changesType').value=scope.displayType;changesKind=scope.displayType;}
 for(const id of ['changesFrom','changesTo'])setDate(id,changesKind,id==='changesFrom'?scope.from:scope.to);
 const yearOption=[...($('changesType').options||[])].find(option=>option.value==='year');if(scope.source==='daily'&&!yearOption){const option=UI.el('option','Годы');option.value='year';$('changesType').append(option);}if(yearOption)yearOption.disabled=scope.source!=='daily';if(scope.source!=='daily'&&changesKind==='year'){changesKind=scope.displayType;$('changesType').value=changesKind;for(const id of ['changesFrom','changesTo'])setDate(id,changesKind,scope.to,true);}
 const orgNames=scope.data?scope.organizations:UI.snapshot?.org_names||scope.organizations;
 if(scope.data||!changeOrganizations.size)changeOrganizations=new Set(orgNames);
 changeOrganizations=new Set([...changeOrganizations].filter(org=>orgNames.includes(org)));
 checkboxList('changesOrganizations',orgNames.map(o=>[o,o]),changeOrganizations,()=>changes());
 const oldBase=value('comparisonBaseOrg');$('comparisonBaseOrg').replaceChildren(...scope.organizations.map(org=>{const option=UI.el('option',org);option.value=org;return option;}));if(scope.organizations.includes(oldBase))$('comparisonBaseOrg').value=oldBase;
 if(!customComparisonMetrics)comparisonMetrics=new Set(metrics());checkboxList('comparisonMetrics',Object.entries(titles),comparisonMetrics,()=>{customComparisonMetrics=true;comparison();});
 updatePeriodOverrides();
 if(activeView==='changes')changes();
 if($('advancedAnalytics').open){
  if(activeView==='dashboard'){comparison();if(compositionVisible())structure();}
  if(referencePanel('usualPanel'))patterns('usual');
  if(referencePanel('regularityPanel'))patterns('regularity');
 }
}
function bind(ids,event,handler){for(const id of ids)$(id)?.addEventListener(event,handler);}

function compositionVisible(){return value('workViewMode')==='composition'&&!$('structurePanel').hidden&&(!window.referenceDetail?.active||referencePanel('structurePanel'));}
function workView(){
 const mode=value('workViewMode')==='composition'?'composition':'trend',showComposition=mode==='composition';
 const chart=$('chartPanel'),composition=$('structurePanel');
 if(chart)chart.hidden=showComposition;
 if(composition)composition.hidden=!showComposition;
 const help=$('workViewDescription');
 if(help)help.textContent=showComposition?
  'Рейтинг по доле работ и сравнению с базовым периодом; расчёт выполняется отдельно в SQLite.':
  'Значения по периодам. Выбранные работы не влияют на итог по всем работам без явного фильтра.';
 if(showComposition&&compositionVisible()&&scope&&(activeView==='dashboard'||referencePanel('structurePanel')))void structure();
 else if(!showComposition)invalidate('structure');
}
function init(){if(initialized)return;initialized=true;explainSensitivity();describeActiveFilters();
 $('workViewMode')?.addEventListener('change',workView);
 workView();
 const dateIds=['changesFrom','changesTo','basePeriod','currentPeriod','baseRangeStart','baseRangeEnd','currentRangeStart','currentRangeEnd','comparisonPeriod','comparisonRangeStart','comparisonRangeEnd','structureBase','structureCurrent','usualPeriod'];for(const id of dateIds){for(const event of ['input','change'])$(id)?.addEventListener(event,()=>{$(id).dataset.unifiedTouched='true';updatePeriodOverrides();});}
 for(const id of ['periodComparisonScope','comparisonScope'])$(id)?.addEventListener('change',()=>{$(id).dataset.unifiedTouched='true';updatePeriodOverrides();});
 $('comparisonMode').addEventListener('change',updatePeriodOverrides);
 for(const name of Object.keys(localPeriods))$(name+'PeriodReset')?.addEventListener('click',()=>resetLocalPeriod(name));
 $('changesType')?.addEventListener('change',updatePeriodOverrides);
 $('changesMethod')?.addEventListener('change',updatePeriodOverrides);
 checkboxList('changesMetrics',[['count','Количество'],['amount','Сумма']],changeMetrics,()=>changes());
 checkboxList('usualMetrics',Object.entries(titles),usualMetrics,()=>patterns('usual'));
 bind(['changesMethod','changesFrom','changesTo','changesMode','changesDirection','changesSort'],'change',()=>{invalidate('changes');changes();});
 bind(['changesPercent','changesCountMin','changesAmountMin','changesSearch'],'input',()=>{
  if($('changesPercent').validity?.valid===false)return;
  explainSensitivity();describeActiveFilters();schedule('changes',changes);
 });
 $('changesPercent').addEventListener('change',event=>event.target.reportValidity());
 $('changesType').addEventListener('change',()=>{changesKind=value('changesType');for(const id of ['changesFrom','changesTo'])setDate(id,changesKind,scope?.to||new Date().toISOString().slice(0,10),true);invalidate('changes');changes();});
 for(const name of ['changes','contribution','usual','regularity']){const run=name==='changes'?changes:name==='contribution'?contributions:index=>patterns(name,index);$(name+'Prev').addEventListener('click',()=>{const state=slot(name);if(state.index>0)return run(state.index-1);});$(name+'Next').addEventListener('click',()=>{const state=slot(name);if((state.index+1)*RESULTS_PAGE_SIZE<(state.page?.total_rows||0))return run(state.index+1);});}
 // Apply the history source before the regularity field's calculation listener.
 $('regularityGap').addEventListener('change',()=>{
  if($('regularityUseBaseline'))$('regularityUseBaseline').checked=false;
 });
 bind(['regularityUseBaseline'],'change',()=>patterns('regularity'));
 for(const size of [4,8])$('usualWindow'+size)?.addEventListener('click',()=>{
  $('usualWindow').value=String(size);
  patterns('usual');
 });
 bind(['comparisonMode','periodComparisonScope','basePeriod','currentPeriod','baseRangeStart','baseRangeEnd','currentRangeStart','currentRangeEnd','comparisonScope','comparisonPeriod','comparisonRangeStart','comparisonRangeEnd','comparisonBaseOrg'],'change',()=>comparison());
 bind(['structureBase','structureCurrent','structureMetric','structureLimit','structureScope'],'change',structure);bind(['usualPeriod','usualWindow'],'change',()=>patterns('usual'));bind(['usualPercent'],'input',()=>schedule('usual',()=>patterns('usual')));bind(['regularityGap','regularityStatus'],'change',()=>patterns('regularity'));bind(['regularitySearch'],'input',()=>schedule('regularity',()=>patterns('regularity')));
 $('advancedAnalytics').addEventListener('toggle',()=>{
  if(!$('advancedAnalytics').open||!scope||window.referenceDetail?.active)return;
  comparison();if(compositionVisible())structure();
 });
 $('closeAnalyticsDetails').addEventListener('click',()=>closeHistory('analytics'));$('closeChangeDetails').addEventListener('click',()=>closeHistory('change'));
 $('overviewShowComparison').addEventListener('click',()=>{
  $('comparisonMode').value='periods';
  if(referencePanel('overviewPanel'))return window.referenceDesktop.openPanel('comparison',$('overviewShowComparison'));
  $('advancedAnalytics').open=true;comparison();$('comparison').scrollIntoView?.({block:'start'});
 });
 UI.onScope(resetScope);UI.onSnapshot(snapshot=>{if(!snapshot){scope=null;clearExtended();}});
 UI.onView('changes',()=>{activeView='changes';const saved=slot('changes');if(scope&&!(saved.renderedRevision===UI.revision&&saved.captured&&saved.page))changes();});UI.onView('dashboard',()=>{activeView='dashboard';if(!window.referenceDetail?.active&&scope?.revision===UI.revision&&$('advancedAnalytics').open){comparison();if(compositionVisible())structure();}});for(const view of ['upload','groups','storage'])UI.onView(view,()=>{activeView=view;});
}
function leaveDetail(){
 window.periodDynamics?.suspend();
 window.referenceDetail?.comparisonPending?.(false);
 if(referencePanel('changes')&&channels.has('changes')){
  const s=slot('changes');
  if(s.control||$('changes')?.dataset.empty){invalidate('changes');s.displayedContext=null;s.renderedRevision=null;}
 }
 // Retire old requests and callbacks without collapsing the retained tables' footers.
 for(const key of ['analyticsHistory','comparison','contribution','structure','usual','regularity']){
  if(channels.has(key))invalidate(key,key==='comparison'||key==='contribution');
 }
 historyTriggers.delete('analytics');$('analyticsDetails').hidden=true;
 if(channels.has('changes'))slot('changes').exportControl?.abort();
}
window.unifiedExtended=Object.freeze({init,openComparison:comparison,openPatterns:mode=>scope&&patterns(mode),leaveDetail});
})();
