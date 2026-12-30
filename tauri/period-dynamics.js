/* Paired-period view for the existing desktop comparison panel. */
(function(){
'use strict';
const UI=window.unifiedUI,O=window.unifiedOriginal,A=window.analysisSummary,api=UI.api;
const units={day:'День',week:'Неделя',month:'Месяц'};
const roles={before:'Базовый',after:'Анализируемый'};
const statuses={
 complete:'Полные данные',partial:'Неполные данные',missing:'Нет отчёта',
 unknown:'Показатель недоступен',outside:'Вне интервала'
};
const finite=value=>Number.isFinite(value)?value:null;
const rangeLabel=(start,end)=>start===end?O.displayDay(start):O.displayDay(start)+' — '+O.displayDay(end);
const displayValue=(value,metric)=>value===null?'—':UI.fmt(value,metric);

function displayPoint(point,metric){
 if(!point)return {value:null,status:'outside',missing:null};
 const status=point.metric_status[metric],missing=point.missing;
 if(status==='missing')return {value:null,status,missing};
 const observed=A.observed(point),value=finite(observed?.[metric]);
 const note=metric==='average'?(value===null?O.averageQuantityReason?.(observed?.count)||'':A.averageNote(point)):'';
 return {value,status,missing,note};
}

function printList(labels){
 const limit=4;
 const rest=labels.length-limit;
 return labels.slice(0,limit).join(', ')+(rest>0?' и ещё '+rest:'');
}

// A missing selection needs a change in the common filters, not another read.
class FilterChoice extends Error{
 constructor(field,reason,steps){
  super(reason);
  this.field=field;
  this.steps=steps;
 }
}
function missingOrganizations(){
 return new FilterChoice('orgs','Не выбрано ни одного подразделения',
  'Для графика отметьте хотя бы одно подразделение. Нажмите «Применить» в списке, затем «Применить» в общих фильтрах.');
}

async function capture(scope,ranges,settings){
 const {source,type,revision,organizations}=scope;
 if(!organizations.length)throw missingOrganizations();
 const step=source==='daily'?settings.step:type;
 const byWork=settings.kind==='works';
 const selected=byWork||settings.composition==='selected';
 const explicit=!scope.allNames&&scope.selectedKeys.length>0;
 if(selected&&!explicit&&!(scope.excludedGroupKeys?.length&&!byWork)){
  const reason=scope.excludedGroupKeys?.length?'В фильтре «Работы» заданы только исключения':
   scope.allNames?'Сейчас выбраны все работы':'Не выбрано ни одной работы или группы';
  throw new FilterChoice('works',reason,byWork?
   'Для графика отметьте хотя бы одну работу или группу. У каждой будет две линии — по одной за каждый период.':
   'Для расчёта по отмеченным работам выберите хотя бы одну работу или группу. Линии покажут итоги по подразделениям.');
 }
 const keys=new Set(scope.selectedKeys);
 const filtered=A.topLevelWorkRows(scope.nameRows.filter(row=>keys.has(row.key)));
 const workScope={...scope,allNames:!selected,organizations:[...organizations],
  selectedKeys:selected?filtered.map(row=>row.key):[],
  selectedNames:selected?filtered.map(row=>row.name):[],
  excludedGroupKeys:selected?[...(scope.excludedGroupKeys||[])]:[]};
 if(selected&&explicit&&!filtered.length)throw new FilterChoice('works','Выбранных работ больше нет в списке',
  'Откройте фильтр «Работы» и заново отметьте хотя бы одну работу или группу.');
 if(new Set(workScope.selectedNames).size!==workScope.selectedNames.length){
  throw new FilterChoice('works','У выбранных работ или групп совпадают названия',
   'В фильтре «Работы» оставьте по одной позиции с каждым названием.');
 }
 const selectedObjects=selected?filtered.map(row=>({key:row.key,label:A.itemLabel(row,true)})):[];
 const objects=byWork?selectedObjects:
  organizations.map(org=>({key:org,label:org}));
 const selection=A.workSelection(workScope);
 const printComposition=selection.excludeGroups?.length?
  'Все работы, кроме выбранных групп ('+selection.excludeGroups.length+')':
  workScope.allNames?'Все работы':printList(selectedObjects.map(object=>object.label));
 const workspace=window.sharedWorkspace?.state?.workspace_token;
 const bounds=({from,to})=>({from,to});
 const before=bounds(ranges.before),after=bounds(ranges.after);
 const grid=await api.nativeDynamicsGrid({source,step,before,after});
 if(!Number.isInteger(grid?.chunkSize)||grid.chunkSize<1||grid.chunkSize>366)
  throw Error('Неверный размер страницы календаря.');
 if(!grid.before?.length||!grid.after?.length||grid.before.length>3661||grid.after.length>3661)
  throw Error('Неверное число точек календаря.');
 const rangeData={before:{...before,grid:grid.before,days:grid.beforeDays},after:{...after,grid:grid.after,days:grid.afterDays}};
 return {scope:workScope,revision,source,type,step,byWork,objects,ranges:rangeData,metric:settings.metric,
  descendants:selected?scope.selectedKeys.length-filtered.length:0,
  workspace,chunkSize:grid.chunkSize,
  selection,printComposition};
}

async function side(snapshot,range,signal){
 const {source,type,step,byWork,objects,scope,revision,selection,metric}=snapshot;
 const grouping=source==='daily'?step:null;
 // Rust supplies chunks that preserve the selected granularity.
 const chunkSize=snapshot.chunkSize;
 const result=new Map(objects.map(({key})=>[key,[]]));
 for(let offset=0;offset<range.grid.length;offset+=chunkSize){
  signal.throwIfAborted();
  const buckets=range.grid.slice(offset,offset+chunkSize);
  const from=buckets[0].actualStart, last=buckets.at(-1),to=source==='daily'?last.end:last.start;
  const args=[revision,type,from,to];
  const check=(series,keys)=>{
   signal.throwIfAborted();
   if(series.length!==keys.length||series.some((item,index)=>item.key!==keys[index]||
      item.granularity!==(source==='daily'&&step!=='day'?step:'period')||item.points.length!==buckets.length)){
    throw Error('Источник вернул несовместимые ряды для сравнения.');
   }
   for(const {key,points} of series){
    points.forEach((point,index)=>{
     const bucket=buckets[index],{start,actualStart,end}=point.interval;
     if(start!==bucket.start||actualStart!==bucket.actualStart||end!==bucket.end||point.periods!==(source==='daily'?bucket.days:1)){
      throw Error('Границы точки SQLite не совпали с выбранным интервалом.');
     }
     result.get(key).push({...bucket,...displayPoint(point,metric)});
    });
   }
  };
  if(byWork){
   const keys=objects.map(object=>object.key);
   const series=scope.data?await A.dailyTrend(api,{...scope,from,to},step,{kind:'works',keys},selection,signal):
    await api.nativeWorkTimelines(...args,scope.organizations,keys,grouping,selection,signal);
   check(series,keys);
  }else{
   // Native organization trends returns at most eight organizations per call.
   for(let i=0;i<scope.organizations.length;i+=8){
    signal.throwIfAborted();
    const keys=scope.organizations.slice(i,i+8);
    const page=scope.data?await A.dailyTrend(api,{...scope,from,to,organizations:keys},step,{kind:'organizations'},selection,signal):
     await api.nativeOrganizationTrends(...args,keys,null,grouping,selection);
    check(page.series.map(({organization,points})=>({key:organization,points,granularity:page.granularity})),keys);
   }
  }
 }
 return result;
}

function difference(before,after,metric,change){
 if(before.value===null||after.value===null)return [null,null,'Недостаточно данных'];
 const delta=finite(change?.delta),percent=finite(change?.percent);
 if(delta===null)return [null,null,metric==='average'?'Средние рассчитаны по несопоставимым строкам':'Показатели несопоставимы'];
 return [delta,percent,before.value===0?'База равна нулю':''];
}

async function totals(snapshot,channels,signal){
 const {scope,selection,byWork,ranges,objects,metric}=snapshot,{before,after}=ranges;
 const pair={...scope,from:after.from,to:after.to,baseFrom:before.from,baseTo:before.to};
 const results=await (byWork?Promise.all([
  A.compare(api,pair,selection,false,signal),
  scope.data?A.dailyWindow(api,pair,{selectedNames:selection},signal):
   api.unifiedComparisonWindow(UI.request({...scope,...after},{percent:0,min_count:0,min_amount:0}),{from:before.from,to:before.to},null,0,50)
 ]):A.organizationRanges(api,pair,selection,signal));
 signal.throwIfAborted();
 if(byWork){
  const [{summary},page]=results;
  const rows=new Map(page.rows.map(row=>[row.key.startsWith('absent:')?'work:'+row.name:row.key,row]));
  const observedSide=(row,coverage,points)=>{
   const state=coverage.metric_status[metric];
   const value=state==='missing'?null:finite(row?.[metric]);
   const status=state==='missing'?'missing':value===null?'unknown':
    state!=='complete'||points?.some(point=>point.status!=='complete')?'partial':'complete';
   const note=metric==='average'&&value!==null?A.averageNote({available_total:row}):'';
   return {value,status,missing:coverage.missing,note};
  };
  const resultRow=(label,base,current,measure,points)=>{
   const a=observedSide(base,summary.before,points?.before);
   const b=observedSide(current,summary.after,points?.after);
   return {label,before:a,after:b,change:difference(a,b,metric,measure)};
  };
  return [resultRow('Итого по выбранным работам',A.observed(summary.before),A.observed(summary.after),summary[metric]),
   ...objects.map(({key,label})=>{
    const row=rows.get(key);
    if(!row)throw Error('SQLite не вернул итог по выбранной работе или группе.');
    return resultRow(label,row.observed_before,row.observed_after,row[metric],{
     before:channels.before.get(key),after:channels.after.get(key)
    });
   })];
 }
 const [base,current]=[results.before,results.after].map(rows=>new Map(rows.map(row=>[row.org,row])));
 return objects.map(({key,label})=>{
  const a=base.get(key),b=current.get(key);
  if(!a||!b)throw Error('SQLite не вернул итог по выбранному подразделению.');
  const before=displayPoint(a,metric),after=displayPoint(b,metric);
  const changes=b.differences?.[metric];
  if(!Array.isArray(changes)||changes.length!==2)throw Error('Нет результатов сравнения подразделений.');
  return {label,before,after,change:difference(before,after,metric,{delta:changes[0],percent:changes[1]})};
 });
}

async function load(snapshot,signal){
 signal.throwIfAborted();
 const {ranges,objects,step}=snapshot;
 const read=role=>side(snapshot,ranges[role],signal).catch(error=>{
  signal.throwIfAborted();
  throw Error(roles[role]+' период. '+(window.analizUserError?.(error)||error?.message||String(error)));
 });
 const [before,after]=await Promise.all([read('before'),read('after')]);
 const channels={before,after},summaries=await totals(snapshot,channels,signal);
 const length=Math.max(ranges.before.grid.length,ranges.after.grid.length);
 const points=Array.from({length},(_,index)=>({
  label:units[step]+' '+(index+1),
  objects:objects.map(object=>({...object,
   before:before.get(object.key)[index]||displayPoint(null),
   after:after.get(object.key)[index]||displayPoint(null)
  }))
 }));
 return {snapshot,points,summaries};
}

let controls,host,result,notice,guide,output,toggle,settings,chart,table,pointRows,trigger,retry,scopeLabel;
let kind,composition,metric,step,run=null,renderedScope=null,periodGraph=false;
const button=(text,action)=>{
 const node=UI.el('button',text);
 node.type='button';node.addEventListener('click',action);return node;
};
function selectChoice(label,items){
 const group=UI.el('fieldset',null,'period-dynamics-choice'),select=UI.el('select',null,'sel');
 select.setAttribute('aria-label',label);
 for(const [key,text] of items){const option=UI.el('option',text);option.value=key;select.append(option);}
 select.addEventListener('change',()=>trigger());
 group.append(UI.el('legend',label),select);
 return {group,get value(){return select.value;}};
}
function buttonChoice(label,items,initial){
 const group=UI.el('div',null,'analysis-choice-field'),choices=UI.el('div',null,'segmented analysis-choice-bar');
 choices.setAttribute('role','group');choices.setAttribute('aria-label',label);
 const [selected]=items.find(([key])=>key===initial)??items[0];
 let activeButton;
 for(const [key,text] of items){
  const option=button(text,()=>{
   if(activeButton===option)return;
   activeButton.setAttribute('aria-pressed','false');
   activeButton=option;activeButton.setAttribute('aria-pressed','true');
   trigger();
  });
  option.value=key;
  option.setAttribute('aria-pressed',String(key===selected));
  if(key===selected)activeButton=option;
  choices.append(option);
 }
 group.append(UI.el('span',label,'analysis-choice-caption'),choices);
 return {group,get value(){return activeButton.value;}};
}
function active(){return Boolean(periodGraph&&
 window.referenceDetail?.active==='comparison'&&UI.$('comparisonMode').value==='periods');}
function suspend(){
 run?.abort();run=null;
 if(!output)return;
 host.setAttribute('aria-busy','false');
 output.inert=true;
}
function clear(){
 suspend();
 if(!output)return;
 clearOutput();
}
function clearOutput(){
 renderedScope=null;
 const focused=output.contains(document.activeElement)||guide.contains(document.activeElement);
 window.sqlRowScroll?.reset(pointRows);
 chart.replaceChildren();pointRows.replaceChildren();result.replaceChildren();
 scopeLabel.textContent='';notice.textContent='';retry.hidden=true;
 guide.hidden=true;guide.replaceChildren();
 output.hidden=true;output.inert=false;
 if(focused)toggle.focus();
}
function guideSelection(issue,scope){
 const works=issue.field==='works',orgs=issue.field==='orgs';
 const description=UI.el('div');
 description.setAttribute('role','status');
 description.append(UI.el('h3',issue.message),UI.el('p',issue.steps));
 if(works)description.append(UI.el('p',scope.allNames?
  'В списке нажмите «Снять выбор», отметьте нужные строки и нажмите «Готово». Затем в общих фильтрах нажмите «Применить».':
  'Нажмите «Готово» в списке, затем «Применить» в общих фильтрах.'));
 const actions=UI.el('div',null,'detail-empty-actions');
 const choose=button(works?'Выбрать работы и группы':orgs?'Выбрать подразделения':'Открыть фильтры',()=>{
  window.referenceFilters.openFilters();
  if(works||orgs)UI.$(works?'referenceWorks':'referenceOrgs').click();
 });
 choose.className='button detail-primary';
 actions.append(choose);
 if(works&&scope.allNames&&!scope.excludedGroupKeys?.length){
  const byOrg=button('Показать все работы по подразделениям',()=>{
   // Only change the local series settings. Preserve the shared filters and dates.
   const target=kind.group.querySelector('button[value="organizations"]');
   composition.group.querySelector('select').value='all';
   target.focus();
   if(kind.value==='organizations')trigger();else target.click();
  });
  byOrg.className='button secondary';
  actions.append(byOrg);
 }
 guide.replaceChildren(description,actions);guide.hidden=false;
}
function update(scope){
 if(!controls)return;
 const periods=UI.$('comparisonMode').value==='periods';
 toggle.disabled=!periods;
 toggle.title=periods?'':'Для динамики выберите «Периоды».';
 toggle.setAttribute('aria-pressed',String(periods&&periodGraph));
 controls.firstElementChild.setAttribute('aria-pressed',String(!periods||!periodGraph));
 settings.hidden=!active();host.hidden=!active();
 composition.group.hidden=kind.value!=='organizations';
 if(!active()||!scope){
  if(scope&&scope===renderedScope)suspend();else clear();
  return;
 }
 step.group.hidden=scope.source!=='daily';
}
function mount(parent,settingsHost,onChange){
 trigger=onChange;
 const totalsButton=button('Итоги',()=>changeMode(false));
 toggle=button('Динамика периодов',()=>changeMode(true));
 controls=UI.el('div',null,'segmented analysis-choice-bar period-dynamics-switch');
 controls.setAttribute('role','group');controls.setAttribute('aria-label','Представление сравнения периодов');
 function changeMode(dynamic){
  if(toggle.disabled||periodGraph===dynamic)return;
  periodGraph=dynamic;
  trigger();
 }
 totalsButton.setAttribute('aria-pressed','true');toggle.setAttribute('aria-pressed','false');
 controls.append(totalsButton,toggle);settingsHost.prepend(controls);
 metric=buttonChoice('Показатель динамики',Object.entries(A.titles),UI.scope?.metric);
 metric.group.classList.add('period-dynamics-metric');
 kind=buttonChoice('Линии',[['works','Работы и группы'],['organizations','Подразделения']]);
 composition=selectChoice('Состав показателя',[['all','Все работы'],['selected','Отмеченные работы и группы']]);
 step=buttonChoice('Шаг динамики',[['day','День'],['week','Неделя'],['month','Месяц']]);
 settings=UI.el('div',null,'period-dynamics-settings');settings.hidden=true;
 // Optional composition can grow or wrap without moving the shared controls.
 settings.append(metric.group,kind.group,step.group,composition.group);
 settingsHost.append(settings);
 host=UI.el('section',null,'period-dynamics');host.hidden=true;
 scopeLabel=UI.el('p',null,'muted');
 output=UI.el('div');output.hidden=true;
 result=UI.el('section',null,'period-dynamics-totals');
 chart=UI.el('div',null,'metric-plot');table=UI.el('div',null,'period-dynamics-points');
 pointRows=UI.el('div');table.append(pointRows);
 const graphButton=button('Линии',()=>show(false)),tableButton=button('Таблица точек',()=>show(true));
 const views=UI.el('div',null,'segmented analysis-choice-bar period-dynamics-switch');views.setAttribute('role','group');views.setAttribute('aria-label','Отображение динамики');
 views.append(graphButton,tableButton);
 function show(asTable){
  graphButton.setAttribute('aria-pressed',String(!asTable));tableButton.setAttribute('aria-pressed',String(asTable));
  chart.hidden=asTable;table.hidden=!asTable;
  if(!asTable)O.redrawCharts(chart.parentElement,true);
 }
 output.append(views,chart,table,result);show(false);
 notice=UI.el('p',null,'muted');notice.setAttribute('role','status');
 guide=UI.el('section',null,'detail-empty period-dynamics-guide');guide.hidden=true;
 retry=button('Повторить загрузку',()=>trigger());retry.className='button secondary';retry.hidden=true;
 host.append(scopeLabel,notice,guide,retry,output);parent.append(host);
}
function periodText(point){
 return point.start?rangeLabel(point.actualStart,point.end)+' · '+point.days+' дн.':'—';
}
function statusText(point){
 return statuses[point.status]+(point.missing?(' · пропусков: '+point.missing):'')+(point.note?' · '+point.note:'');
}
function tooltipPoint(point,metric){
 return periodText(point)+' · '+displayValue(point.value,metric)+' · '+statusText(point);
}
function render(model,current){
 const {snapshot,points,summaries}=model,{metric,byWork,objects,step}=snapshot;
 const unit=O.metricUnit(metric), caption=scopeLabel.textContent;
 const printCaption=caption+' · Подразделения: '+printList(snapshot.scope.organizations)+' · Состав: '+snapshot.printComposition;
 const keys=objects.flatMap(({key})=>Object.keys(roles).map(role=>role+':'+key));
 const series=new Map(objects.flatMap(object=>Object.keys(roles).map(role=>[role+':'+object.key,{...object,role}])));
 const colors=(byWork?O.visibleWorkColors:O.visibleDepartmentColors)(objects.map(({key})=>key));
 const getObject=(index,name)=>points[index].objects.find(object=>object.key===series.get(name).key);
 const labels=points.map(point=>point.label);
 const plotPeriods=points.map(({objects})=>{
  const p=objects[0].after.start?objects[0].after:objects[0].before;
  return {...p,type:step};
 });
 const data=points.map(point=>new Map(point.objects.flatMap(object=>Object.keys(roles).map(role=>
  [role+':'+object.key,{[metric]:object[role].value}]))));
 const describe=(index,name)=>{
  const object=getObject(index,name);
  return object.label+' · '+A.titles[metric]+' · '+unit+' · '+
   Object.keys(roles).map(role=>roles[role]+': '+tooltipPoint(object[role],metric)).join(' / ');
 };
 UI.drawChart(plotPeriods,new Set(snapshot.scope.organizations),metric,chart,{
  chart:'line',comparison:true,continuous:true,relativeAxis:true,separateCoincident:true,periodLabels:labels,
  categories:keys,data,label:name=>series.get(name).label+' · '+roles[series.get(name).role],
  seriesStyle:name=>({color:colors(series.get(name).key),role:series.get(name).role}),
  tooltipRows:(index,shown)=>shown.map(name=>({label:series.get(name).label+' · '+roles[series.get(name).role],
   value:tooltipPoint(getObject(index,name)[series.get(name).role],metric),color:colors(series.get(name).key)})),
  tooltipLabel:index=>labels[index]+' · '+A.titles[metric]+' · '+unit,
  describePoint:(index,name)=>describe(index,name),
  partialPoint:(index,name)=>getObject(index,name)[series.get(name).role].status==='partial',
  selectionLabel:'Все выбранные объекты доступны в таблице.'
 });
 const pointHeaders=['Шаг','Объект','База · с','База · по','Дней','Значение базы','Полнота базы',
  'Анализ · с','Анализ · по','Дней','Значение анализа','Полнота анализа'];
 const detail=point=>[point.actualStart??null,point.end??null,point.days??null,point.value,statusText(point)];
 const raw=points.flatMap(({label,objects})=>objects.map(object=>[label,object.label,...detail(object.before),...detail(object.after)]));
 const totalHeaders=['Объект','Базовый период','Полнота базы','Анализируемый период','Полнота анализа','Разница','Изменение, %','Пояснение'];
 const exportTotals=summaries.map(({label,before,after,change})=>[label,before.value,statusText(before),after.value,statusText(after),...change]);
 const formatTotal=([label,a,sa,b,sb,delta,percent,reason])=>[label,displayValue(a,metric),sa,displayValue(b,metric),sb,
  A.displayedChange(delta,metric,UI.fmt).value,percent===null?'—':UI.fmt(percent,'count')+'%',reason];
 const totalRows=exportTotals.map(formatTotal);
 const formatPoint=([label,name,a,b,c,d,e,f,g,h,i,j])=>[label,name,a?O.displayDay(a):'—',b?O.displayDay(b):'—',c??'—',displayValue(d,metric),e,
  f?O.displayDay(f):'—',g?O.displayDay(g):'—',h??'—',displayValue(i,metric),j];
 const pageSize=50;
 const renderPage=index=>{
  if(!current())return false;
  const rows=raw.slice(index*pageSize,(index+1)*pageSize).map(formatPoint);
  pointRows.replaceChildren();
  UI.table(pointRows,metric,caption,pointHeaders,rows,A.tableOutput(snapshot.scope,{title:'Точки динамики периодов',totalRow:false}));
  UI.addTablePrint(pointRows,'Точки динамики периодов',printCaption,pointHeaders,rows,current,{
   label:'Печать страницы',tableClass:'period-dynamics-print period-dynamics-print-points'
  });
  if(raw.length>pageSize)window.sqlRowScroll.attach(pointRows,{index,size:pageSize,total:raw.length,count:rows.length,
   label:'Точки динамики периодов',direct:true,go:renderPage});
  return true;
 };
 renderPage(0);
 UI.table(result,metric,caption,totalHeaders,totalRows,A.tableOutput(snapshot.scope,{title:'Итоги двух интервалов',totalRow:false}));
 UI.addTablePrint(result,'Итоги двух интервалов',printCaption,totalHeaders,totalRows,current,{
  label:'Печать итогов',full:true,tableClass:'period-dynamics-print period-dynamics-print-totals'
 });
 const download=UI.el('div',null,'period-dynamics-actions');
 const metadata=snapshot.scope.data?A.outputContext(snapshot.scope):[['Подразделения',snapshot.scope.organizations.join(', ')]];
 O.tableCsvButton(download,'Динамика периодов',metric,caption,totalHeaders,
  [...exportTotals,[],pointHeaders,...raw],[['Источник',snapshot.source==='daily'?'Дневные отчёты':'Импортированные отчёты'],
   ...metadata,['Состав',snapshot.scope.allNames?'Все работы':snapshot.scope.selectedNames.join(', ')||
   ('Все работы, кроме выбранных групп ('+snapshot.scope.excludedGroupKeys.length+')')],['Шаг',units[step]]],unit);
 const csv=download.querySelector('button');csv.hidden=false;
 csv.addEventListener('click',event=>{if(!current())event.stopImmediatePropagation();},true);
 result.prepend(download);
}
async function refresh(scope,ranges){
 update(scope);
 if(!active())return;
 if(!UI.snapshot||UI.snapshot.reports===0){clear();return;}
 if(!scope){
  // The overview cannot publish a scope with zero departments. Read the applied
  // filters only for this hint, never for calculations or a pending draft.
  const applied=window.referenceFilters?.readyScope;
  if(!applied)return;
  guideSelection(!applied.organizations.length?missingOrganizations():
   new FilterChoice('dates','Проверьте периоды сравнения',
    'Для графика нужны период анализа и базовый период. Проверьте даты в общих фильтрах и нажмите «Применить».'));
  return;
 }
 if(!A.sameDataContext(renderedScope,scope))clear();
 else run?.abort();
 const control=new AbortController();run=control;
 const origin=UI.scope,generation=UI.generation,workspace=window.sharedWorkspace?.state?.workspace_token;
 const current=()=>run===control&&!control.signal.aborted&&active()&&UI.scope===origin&&
  UI.revision===scope.revision&&UI.generation===generation&&window.sharedWorkspace?.state?.workspace_token===workspace;
 // Until the first graph is ready leave the matching, read-only summary
 // on screen. Later visits keep this same scope's chart during refresh.
 host.hidden=output.hidden&&guide.hidden&&retry.hidden;
 host.setAttribute('aria-busy','true');
 window.referenceDetail?.comparisonPending?.(true);
 output.inert=true;
 try{
  const snapshot=await capture(scope,ranges,{kind:kind.value,composition:composition.value,
   metric:metric.value,step:step.value});
  if(!current())return;
  const model=await load(snapshot,control.signal);
  if(!current())return;
  const dates=Object.entries(snapshot.ranges).map(([role,range])=>{
   const end=range.grid.at(-1).end,days=range.days;
   return {days,text:roles[role]+' период '+rangeLabel(range.from,end)+' ('+days+' дн.)'};
  });
  const caption=dates.map(item=>item.text).join(' · ')+' · '+A.titles[snapshot.metric]+' ('+O.metricUnit(snapshot.metric)+')'+
   (scope.dataLabel?' · Данные: '+scope.dataLabel+' · Ревизия '+scope.revision:'')+
   ' · Шаг: '+units[snapshot.step].toLowerCase()+
   (snapshot.descendants?' · Потомки выбранных групп включены в родительский ряд.':'')+
   (dates[0].days!==dates[1].days?' · Интервалы разной длины. Итоги относятся к разному времени.':'');
  const partial=model.points.some(({objects})=>objects.some(object=>
   Object.keys(roles).some(role=>['missing','partial','unknown'].includes(object[role].status))));
  clearOutput();
  scopeLabel.textContent=caption;
  host.hidden=false;
  output.hidden=false;
  render(model,current);
  renderedScope=scope;
  notice.textContent=partial?'Есть неполные данные. Пропуски не считаются нулями.':'';
 }catch(error){
  if(current()){
   clearOutput();
   if(error instanceof FilterChoice)guideSelection(error,scope);
   else{
    notice.textContent='Не удалось построить сравнение. '+(window.analizUserError?.(error)||error.message||String(error));
    retry.hidden=false;
   }
   control.abort();
  }
 }finally{if(run===control){host.hidden=false;host.setAttribute('aria-busy','false');window.referenceDetail?.comparisonPending?.(false);}}
}
window.periodDynamics=Object.freeze({mount,active,update,clear,suspend,refresh,capture,load});
})();
