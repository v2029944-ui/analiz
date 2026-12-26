// Dashboard presentation uses the original DOM and pure drawing helpers.
// SQLite returns metadata pages and bounded aggregates, never report JSON.
(function(){
'use strict';
const {observed,summaryAverage,incomplete,topLevelWorkRows,workSelection,workSelectionText,dailyTrend,dailyWindow,organizationRanges,tableOutput,outputContext}=window.analysisSummary;
const excludedWorksLabel='Все работы, кроме выбранных групп';
const partialChartNote=' Частичные значения рассчитаны по доступным отчётам и заполненным суммам. Пропуски не считаются нулём.';
const summaryAverageNote='Известная сумма / всё известное количество.';
const UI=window.unifiedUI,O=window.unifiedOriginal,api=UI.api,$=UI.$;
const titles=window.analysisSummary.titles;
let initialized=false,scope=null,ticket=0,nameTicket=0,selectionTicket=0,chartTicket=0,selectionReady=false,allNames=false,totalNames=0;
let chartRequest=null,dailyChartGrouping='day',tablePeriodPage=0,customChartMetrics=false;
let displayedOverviewScope=null,displayedChart=null,lastReferenceMetric=null,workTotal=null,workCountTicket=0;
const overviewResults=['overviewKpis','overviewInsights','overviewOrganizations','overviewAlerts'];
const chartResults=['chartsContainer','dataTable','chartOrgTotals'];
let selectedRows=new Map(),excludedGroupKeys=[],nameIndex=0,seriesIndex=0,printCapture=null,lastRevision=null,lastWorkspaceToken=null,searchTimer=null;
const state=UI.state;
function clear(id,text='',reset=true){const node=$(id);if(!node)return;if(reset)window.sqlRowScroll?.reset(node);node.replaceChildren();if(text)node.append(UI.el('p',text,'muted small'));}
function value(id){return $(id)?.value||'';}
 function orientation(){return value('chartOrientation')==='horizontal'?'horizontal':'vertical';}
function chartBusy(busy){
 $('chartTablePeriods').inert=busy;
 for(const id of chartResults){
  const node=$(id);
  node.inert=busy;node.setAttribute('aria-busy',String(busy));
  const pager=node.nextElementSibling;
  if(pager?.matches('.sql-pager'))pager.inert=busy;
 }
}
function clearChart(){
 displayedChart=null;
 resetTablePeriods();
 for(const id of chartResults)clear(id);
 clear('chartHelp');
 chartBusy(false);
}
function resetTablePeriods(){
 $('chartTablePeriods').hidden=true;
 window.sqlRowScroll?.reset($('chartTablePeriodPager'));
}
function renderChartTablePeriods(root,periods,isCurrent,renderPage){
 const size=24,total=periods.length,host=$('chartTablePeriodPager');
 const pages=Math.max(1,Math.ceil(total/size));
 function draw(index){
  if(!isCurrent())return false;
  tablePeriodPage=index;
  root.replaceChildren();
  const start=index*size,page=periods.slice(start,start+size);
  renderPage(root,page,start);
  if(pages>1){
   $('chartTablePeriods').hidden=false;
   window.sqlRowScroll.attach(host,{index,size,total,count:page.length,axis:'x',label:'Периоды таблицы',
    controlsOnly:true,footer:host,go:draw});
  }
  return true;
 }
 draw(Math.min(tablePeriodPage,pages-1));
 return pages>1;
}
function invalidateChart(){
 chartRequest?.abort();chartRequest=null;
 return ++chartTicket;
}
function clearOverview(){
 printCapture=null;displayedOverviewScope=null;
 for(const id of overviewResults){clear(id);$(id).inert=false;$(id).setAttribute('aria-busy','false');}
 clear('overviewPeriodText');$('printSummary').disabled=true;
}
function invalidateScope(){
 scope=null;invalidateChart();clearChart();clearOverview();UI.publishScope(null);
}
function valid(mine,revision){return ticket===mine&&UI.revision===revision;}
function fmt(n,m='count'){return UI.fmt(n,m);}
function errorText(e){return window.analizUserError?window.analizUserError(e):(e?.message||String(e));}
function chosenMetrics(){return [...state.selectedMetrics].filter(m=>titles[m]);}
const chartSizes={line:{spacing:90,height:420},bar:{spacing:16,height:420}};
function chartSizing(mode){
 const size=chartSizes[mode];
 return {chartHeight:()=>size.height,[mode==='bar'?'barWidth':'periodSpacing']:()=>size.spacing};
}
function updateSizeLabel(slider){
 const description=`${slider.valueAsNumber} px`;
 $(slider.id+'Value').textContent=description;
 slider.setAttribute('aria-valuetext',description);
 const progress=(slider.valueAsNumber-Number(slider.min))/(Number(slider.max)-Number(slider.min));
 slider.style.setProperty('--chart-range-progress',`${progress*100}%`);
}
function displayedChartMode(){
 return displayedChart&&displayedChart.scope.revision===UI.revision?displayedChart.mode:state.chart;
}
function syncChartSize(){
 const mode=displayedChartMode(),size=chartSizes[mode];if(!size)return;
 const bar=mode==='bar',spacing=$('chartPeriodSpacing'),height=$('chartHeight');
 spacing.min=bar?'4':'24';spacing.max=bar?'48':'176';spacing.value=String(size.spacing);
 $('chartPeriodSpacingTitle').textContent=bar?'Ширина столбцов':'Расстояние между отметками';
 height.value=String(size.height);
 updateSizeLabel(spacing);updateSizeLabel(height);
}
function orgs(){return [...state.selectedOrganizations];}
async function chosenBaseRange(current,isCurrent){
 const kind=current.displayType,node=$('analysisBasePeriod');
 const chosen=node.dataset.periodType===kind&&node.dataset.userSelected;
 const custom=chosen?window.nativePeriodSelection.normalize(kind,node.value):null;
 if(chosen&&!custom)throw Error('Выберите корректный базовый период.');
 const {base}=await api.nativeFilterPeriods({kind,rule:'units',current:{from:current.from,to:current.to},custom});
 if(!isCurrent())return null;
 if(!chosen){
  delete node.dataset.userSelected;
  UI.setPeriodInput('analysisBasePeriod',kind,base.from);
 }
 return {...current,from:base.from,to:base.to};
}
function layout(){const single=value('overviewMode')==='single';$('overviewSingle').hidden=!single;$('overviewRange').hidden=single;if(single){$('rangeStart').value=value('overviewPeriod');$('rangeEnd').value=value('overviewPeriod');}
 const departments=value('chartBreakdown')==='organizations',multiple=state.chartMetrics.size>1;
 const daily=(scope?.source||'daily')==='daily';
 const displayed=displayedChartMode();
 if(window.referenceDetail?.active==='chartPanel')$('chartOrientationLabel').hidden=displayed!=='bar';
 $('chartPeriodGrouping').disabled=!daily;
 $('chartPeriodGrouping').value=daily?dailyChartGrouping:'';
 $('chartPeriodSpacingLabel').hidden=displayed==='table'||displayed==='bar'&&$('chartOrientation').disabled;
 $('chartHeightLabel').hidden=displayed==='table';
 syncChartSize();
 $('chartOrgScopeLabel').hidden=!departments;
 $('chartSeriesLayoutLabel').hidden=!departments||!multiple||displayed==='table';
 $('chartNotes').hidden=!departments||window.referenceDetail?.active==='chartPanel';$('chartComparisonHint').hidden=!departments;$('chartReadGuide').hidden=!departments||displayed==='table';
 for(const group of document.querySelectorAll('#chartPanel [data-chart-choice]')){
  const input=$(group.dataset.chartChoice);
  group.disabled=input.disabled;
  for(const button of group.querySelectorAll('button'))button.setAttribute('aria-pressed',String(button.value===input.value));
 }
 $('chartDescription').textContent=displayedChart?.scope.revision===UI.revision && displayedChart?.caption || (departments?'Выбранные подразделения.':'Отмеченные работы и группы из общих фильтров.');
 $('chartComparisonHint').textContent='Подразделения выбираются вверху страницы. Выбор показателей в динамике сохраняется при переключении между работами и подразделениями.';
 $('chartReadGuide').textContent=multiple&&value('chartSeriesLayout')==='combined'?'Цвет обозначает подразделение. В совместной диаграмме значения показаны в % от максимума каждого показателя, а не как процент изменения.':'У каждого показателя своя шкала в исходных единицах. Цвет обозначает подразделение.';
 $('chartsContainer').hidden=displayed==='table';$('dataTable').hidden=displayed!=='table';
 document.querySelectorAll('[data-chart]').forEach(button=>button.classList.toggle('active',button.dataset.chart===state.chart));
}
function filters(){O.renderMultiFilter('orgFilter',(UI.snapshot?.org_names||[]).map(n=>[n,n]),state.selectedOrganizations,()=>window.referenceDetail?.active==='overviewPanel'
 ?window.referenceFilters.setOrganizations(orgs()):calculate());O.renderMultiFilter('metric',[['amount','Сумма'],['count','Количество']],state.selectedMetrics,()=>{if(printCapture?.revision===UI.revision)drawOverview(printCapture.result,printCapture.organizations,printCapture.scope,printCapture.before);publish();renderCharts();});
 O.renderMultiFilter('chartMetrics',Object.entries(titles),state.chartMetrics,()=>{
  customChartMetrics=true;seriesIndex=0;void renderCharts();
 },{inline:true});
}
function publish(){
 if(!scope)return;
 scope={...scope,organizations:orgs(),allNames,selectedNames:allNames?[]:[...selectedRows.values()].map(r=>r.name),selectedKeys:allNames?[]:[...selectedRows.keys()],nameRows:[...selectedRows.values()]};
 if(excludedGroupKeys.length)scope.excludedGroupKeys=excludedGroupKeys;
 else delete scope.excludedGroupKeys;
 state.selectedCategories=new Set(scope.selectedNames);UI.publishScope(scope);
}
function selectionCount(){
 state.selectedCategories=new Set([...selectedRows.values()].map(r=>r.name));
 const label=$('categoryCount'),mine=++workCountTicket,revision=UI.revision;
 if(excludedGroupKeys.length){label.textContent=excludedWorksLabel;return;}
 if(workTotal===null){label.textContent=allNames?'Все работы и группы':'Выбрано '+selectedRows.size+' из '+totalNames;return;}
 const format=selected=>workSelectionText({selected,total:workTotal});
 if(allNames||!selectedRows.size){label.textContent=format(allNames?workTotal:0);return;}
 label.textContent='Подсчёт работ…';
 api.unifiedSelectedNameOptions(revision,[...selectedRows.keys()]).then(page=>{
  if(mine===workCountTicket&&revision===UI.revision)label.textContent=workSelectionText(page.work_counts);
 }).catch(()=>{if(mine===workCountTicket&&revision===UI.revision)label.textContent='Не удалось подсчитать работы';});
}
function changeWorks(refreshNames=false){
 ++selectionTicket;selectionReady=true;seriesIndex=0;selectionCount();
 publish();
 if(window.referenceDetail?.active==='overviewPanel'){
  if(excludedGroupKeys.length)window.referenceFilters?.setWorks(allNames,selectedRows,true,false,excludedGroupKeys);
  else window.referenceFilters?.setWorks(allNames,selectedRows,true);
 }
 if(refreshNames)void names(nameIndex);
 return renderCharts();
}
function pager(root,index,run,options){
 const pages=Math.max(1,Math.ceil(options.total/options.size));
 const go=i=>{if(options.current()&&Number.isSafeInteger(i)&&i>=0&&i<pages&&i!==index)return run(i);return false;};
 if(window.sqlRowScroll?.attach(root,{index,size:options.size,total:options.total,count:options.count,hasNext:index+1<pages,label:options.label,controlsOnly:['chartsContainer','dataTable'].includes(root.id),direct:true,go}))return;
 const bar=UI.el('div',null,'change-pagination'),previous=UI.el('button','← Предыдущая','button secondary'),forward=UI.el('button','Следующая →','button secondary');previous.type=forward.type='button';previous.disabled=index===0;forward.disabled=index+1>=pages;previous.addEventListener('click',()=>go(index-1));forward.addEventListener('click',()=>go(index+1));bar.append(previous,UI.el('span','Показано '+options.count+' из '+options.total,'muted small'),forward);root.append(bar);
}
async function names(index=0,paging=false){
 if(!Number.isSafeInteger(UI.revision))return;const mine=++nameTicket,revision=UI.revision;clear('categories','Загрузка названий…',!paging);
 try{const page=await api.unifiedNameOptionsAtPage(revision,value('categorySearch'),index,50);if(mine!==nameTicket||revision!==UI.revision)return;nameIndex=index;workTotal=page.work_counts?.total??null;if(!value('categorySearch'))totalNames=page.total_rows;
  clear('categories','',false);const root=$('categories');
  for(const row of page.rows){const label=UI.el('label',null,'category-row'),box=UI.el('input');box.type='checkbox';box.checked=allNames||selectedRows.has(row.key);box.disabled=allNames;box.addEventListener('change',()=>{if(box.checked){if(selectedRows.size>=50){box.checked=false;UI.notice('Можно отметить до 50 отдельных работ. «Выбрать все» включает все работы без ограничения.',true);return;}selectedRows.set(row.key,row);}else selectedRows.delete(row.key);void changeWorks();});
   const caption=UI.el('span',window.analysisSummary.itemLabel(row),row.kind==='group'?'work-group-option':null);
   label.append(box,caption);root.append(label);
  }
  if(!page.rows.length)root.append(UI.el('p','Совпадений нет.','muted small'));
  if(excludedGroupKeys.length)root.append(UI.el('p',excludedWorksLabel+'.','muted small'));
  else if(allNames)root.append(UI.el('p','Выбраны все работы, включая строки, которые не отображаются сейчас. Чтобы отметить отдельные работы, нажмите «Снять всё».','muted small'));
  pager(root,index,i=>names(i,true),{size:50,total:page.total_rows,count:page.rows.length,label:'Названия работ',current:()=>mine===nameTicket&&revision===UI.revision});selectionCount();
 }catch(error){if(mine===nameTicket&&revision===UI.revision)clear('categories','Не удалось загрузить названия. '+errorText(error));}
}
async function top(eager=false){
 if(!scope)return false;const mine=ticket,request=++selectionTicket,s={...scope,organizations:orgs()};
 const current=()=>valid(mine,s.revision)&&request===selectionTicket;
 try{const result=await api.nativeAnalysisRanking(s.revision,s.type,s.from,s.to,s.organizations,null,chosenMetrics()[0]||'amount','selectable',null,s.excludedGroupKeys?.length?workSelection(s):null,s.data);if(!current())return null;
  if(!result.complete&&!result.rows.length){if(!eager)UI.notice('Нет данных для рейтинга за выбранный диапазон.','info');return false;}
  if(!eager&&!result.complete)UI.notice('Рейтинг рассчитан по доступным отчётам. В выбранном диапазоне есть пропуски.','warning');
  let rows=result.rows.slice(0,8);
  if(workTotal!==null&&rows.length){
   const options=await api.unifiedSelectedNameOptions(s.revision,rows.map(row=>row.key));
   if(!current())return null;
   const metadata=new Map(options.rows.map(row=>[row.key,row]));
   rows=rows.flatMap(row=>metadata.has(row.key)?[metadata.get(row.key)]:[]);
  }
  selectedRows=new Map(rows.map(row=>[row.key,row]));allNames=false;excludedGroupKeys=[];selectionReady=true;selectionCount();return true;
 }catch(error){if(!current())return null;if(!eager)UI.notice(errorText(error),'error');return false;}
}
function changeValue(delta,metric){return window.analysisSummary.displayedChange(delta,metric,fmt);}
function changeClass(direction){return direction==='up'?'numeric-rise':direction==='down'?'numeric-fall':'';}
function overviewDifference(measure,metric){
 if(!Number.isFinite(measure?.delta))return 'Недостаточно данных для сравнения';
 const change=changeValue(measure.delta,metric);
 if(change.direction==='neutral')return change.label;
 return change.value+' ('+(!Number.isFinite(measure.percent)?'процент не рассчитан':measure.percent.toLocaleString('ru-RU',{maximumFractionDigits:1})+'%')+')';
}
const overviewValue=(period,metric)=>metric==='average'?summaryAverage(observed(period)):observed(period)?.[metric];
function dateLabel(iso){return /^\d{4}-\d{2}-\d{2}$/.test(iso)?iso.slice(8,10)+'.'+iso.slice(5,7)+'.'+iso.slice(0,4):iso;}
function rangeLabel(from,to){return dateLabel(from)+(from===to?'':' — '+dateLabel(to));}
function sourceRangeLabel(s){return rangeLabel(s.from,s.source==='daily'?s.to:O.periodEnd(s.to,s.displayType));}
async function renderMissingMatrix(root,s){
 await window.unifiedCoverage.render(root,s,()=>UI.revision===s.revision&&printCapture?.scope===s);
}
function coverageDetails(label,s){
 const details=UI.el('details',null,'coverage-details'),matrix=UI.el('div');
 details.append(UI.el('summary',label),matrix);let loaded=false;
 details.addEventListener('toggle',()=>{if(details.open&&!loaded){loaded=true;void renderMissingMatrix(matrix,s);}});
 return details;
}
function drawOverview(result,organizations,s,before){
 for(const id of overviewResults)clear(id);
 const summary=result.summary,current=summary.after,previous=summary.before,root=$('overviewKpis'),insights=$('overviewInsights');
 $('overviewPeriodText').textContent=sourceRangeLabel(s)+' · '+s.organizations.join(', ')+(s.dataLabel?' · Данные: '+s.dataLabel:'');
 $('printSummary').disabled=!current.periods;
 for(const [metric,label] of [['amount','Сумма выполненных работ'],['count','Количество'],['average','Сумма / количество']]){
  const card=UI.el('div',null,'kpi'),now=overviewValue(current,metric),measure=summary[metric==='average'?'summary_average':metric];
  const comparable=Number.isFinite(measure?.delta);
  card.append(UI.el('span',label),UI.el('strong',fmt(now,metric)),UI.el('small',!comparable&&incomplete(current)&&Number.isFinite(now)?'Частичное значение':overviewDifference(measure,metric),comparable?changeClass(changeValue(measure.delta,metric).direction):''));root.append(card);
 }
 const orgCard=UI.el('div',null,'kpi');orgCard.append(UI.el('span','Выбрано подразделений'),UI.el('strong',String(s.organizations.length)),UI.el('small','Из '+UI.snapshot.org_names.length+' подразделений'));root.append(orgCard);
 for(const item of organizations){const line=UI.el('div',null,'overview-unit');line.append(UI.el('span',item.org),UI.el('strong',fmt(observed(item)?.amount,'amount')+' · Количество: '+fmt(observed(item)?.count,'count')+(incomplete(item)?' · Неполные данные':''),incomplete(item)?'quality-bad':''));$('overviewOrganizations').append(line);}
 if(Number.isFinite(overviewValue(current,'average')))root.append(UI.el('p',summaryAverageNote,'muted small'));
 const flagged=!current.complete||Boolean(current.invalid_reports||current.duplicate_issues||current.overlap_issues||current.import_warning_reports);
 if(!current.complete){
  const alert=UI.el('div',null,'overview-alert warn');
  alert.setAttribute('role','status');
  alert.append(UI.el('p','Неполные данные: '+current.missing+' пропусков (подразделение × '+({day:'день',week:'неделя',month:'месяц'}[s.type]||'период')+') за '+sourceRangeLabel(s)+'.'));
  alert.append(coverageDetails('Показать где',s));
  if(current.available_reports>0)alert.append(UI.el('p','Частичный итог по '+current.available_reports+' доступным отчётам: сумма '+fmt(current.available_total.amount,'amount')+' · количество '+fmt(current.available_total.count,'count')+'.','muted small'));
  $('overviewAlerts').append(alert);
 }
 if(current.complete&&incomplete(current))$('overviewAlerts').append(UI.el('p',partialChartNote.trim(),'warn small'));
 if(current.complete)$('overviewAlerts').append(coverageDetails('Качество данных по подразделениям и периодам',s));
 if(flagged){
  const info=UI.el('div',null,'overview-alert');
  if(current.invalid_reports||current.duplicate_issues||current.overlap_issues||current.import_warning_reports)
   info.append(UI.el('p','Есть замечания к отчётам: некорректных '+current.invalid_reports+', повторов '+current.duplicate_issues+', пересечений '+current.overlap_issues+', с предупреждениями импорта '+current.import_warning_reports+'.','muted small'));
  const inspect=UI.el('button','Проверить данные','button primary');inspect.type='button';
  inspect.addEventListener('click',()=>window.referenceDesktop.openPanel('upload',inspect));info.append(inspect);$('overviewAlerts').append(info);
 }
 insights.append(UI.el('p','Сравнение с базовым периодом: '+sourceRangeLabel(before)+'.','muted small'));
 if(!current.complete||!previous.complete)insights.append(UI.el('p','Сравнение учитывает доступные отчёты. Пропусков в обоих диапазонах: '+(current.missing+previous.missing)+'.','muted small'));
 for(const metric of ['amount','count']){const line=UI.el('div',null,'overview-line');line.append(UI.el('strong',titles[metric]+': '+overviewDifference(summary[metric],metric)));insights.append(line);}const metric=state.selectedMetrics.has('amount')?'amount':'count';for(const row of (result['top_'+metric]||[]).filter(row=>Number.isFinite(row[metric]?.delta)&&row[metric].delta!==0).slice(0,2)){const change=changeValue(row[metric].delta,metric),line=UI.el('div',null,'overview-line');line.append(UI.el('strong',window.analysisSummary.itemLabel(row)+': '+(change.direction==='neutral'?change.label:change.value),changeClass(change.direction)),UI.el('small','Один из крупнейших вкладов в изменение показателя «'+titles[metric]+'»'));insights.append(line);}
 insights.append(UI.el('p','Единицы суммы и количества необходимо сверять с источником. Дробное количество может означать объём, а не число работ.','muted small'));
 printCapture={revision:s.revision,scope:s,before,summary,organizations,result};
 displayedOverviewScope=s;window.referenceDetail?.refreshOverviewCaption?.();
}
async function calculate(shared=null){
 if(!shared&&window.referenceFilters?.scope?.data)shared=window.referenceFilters.scope;
 const mine=++ticket,revision=UI.revision;
 let chart,sharedPublished=false;
 printCapture=null;invalidateChart();$('printSummary').disabled=true;
 if(displayedChart){
  if(displayedChart.scope.revision!==revision)clearChart();
  else chartBusy(true);
 }
 if(displayedOverviewScope?.revision!==revision){
  displayedOverviewScope=null;clear('overviewPeriodText');
  for(const id of overviewResults)clear(id,'Загрузка…');
 }
 for(const id of overviewResults){$(id).inert=true;$(id).setAttribute('aria-busy','true');}
 try{
  if(!Number.isSafeInteger(revision))throw Error('Дождитесь подготовки данных.');
  layout();
  const displayType=value('periodType'),source=shared?.source||'daily';
  const range=shared?{displayType,source,type:shared.type,from:shared.from,to:shared.to}:UI.range(displayType,value('rangeStart'),value('rangeEnd'),source);
  if(!range||!orgs().length)throw Error('Выберите корректный период и подразделения.');
  const {exceedsAnalysisDuration}=window.nativePeriodSelection;
  if(exceedsAnalysisDuration(range.from,range.to))throw Error('Диапазон анализа не должен превышать десяти лет.');
  const s={...range,revision,organizations:orgs(),selectedNames:[],selectedKeys:[],allNames:false,nameRows:[],
   ...(shared?.data?{data:shared.data,dataLabel:shared.dataLabel,workspaceToken:shared.workspaceToken}:{}),
   chartGroupDetails:shared?.chartGroupDetails===true};
  const before=shared?{...range,from:shared.baseFrom,to:shared.baseTo}:await chosenBaseRange(s,()=>valid(mine,revision));
  if(!valid(mine,revision))return;
  if(!before)throw Error('Базовый период выходит за допустимые календарные границы.');
  if(exceedsAnalysisDuration(before.from,before.to))throw Error('Базовый период не должен превышать десяти лет.');
  s.baseFrom=before.from;s.baseTo=before.to;s.overviewMode=value('overviewMode');scope=s;
  // Shared filters already contain the work selection. Start the chart before
  // reading the independent overview, which always covers all works.
  if(shared){
   publish();sharedPublished=true;
   if($('advancedAnalytics').open)chart=renderCharts();
  }
  const [overview,organizations]=await window.analysisSummary.read(api,shared||s);
  if(!valid(mine,revision))return;drawOverview(overview,organizations,s,before);
  if(!selectionReady){
   const ranked=await top(true);if(!valid(mine,revision))return;
   if(ranked===false){
    const selection=selectionTicket,page=await api.unifiedNameOptionsAtPage(revision,'',0,8);
    if(!valid(mine,revision))return;
    if(selection===selectionTicket){selectedRows=new Map(page.rows.map(r=>[r.key,r]));selectionReady=true;}
   }
  }
  if(!shared){
   publish();
   if($('advancedAnalytics').open)chart=renderCharts();
  }
  selectionCount();void names(nameIndex);
 }catch(error){if(valid(mine,revision)){
  if(sharedPublished)clearOverview();else invalidateScope();
  clear('overviewAlerts','Не удалось загрузить обзор. '+errorText(error));
 }}
 finally{if(valid(mine,revision))for(const id of overviewResults){$(id).inert=false;$(id).setAttribute('aria-busy','false');}}
 await chart;
}
function bucketLabel(granularity,s){
 const unit=granularity==='period'?s.displayType:granularity;
 return {day:'по дням',week:'по неделям',month:'по месяцам',year:'по годам'}[unit]||'по периодам';
}
function descriptors(points,granularity,s){return window.analysisSummary.timelinePeriods(points,granularity,s);}
const allPeriodsHidden='Фильтр скрыл все периоды в этой выборке. Отключите скрытие нулевых периодов и периодов без отчётов, чтобы увидеть их.';
function confirmedZero(point){return point&&point.missing===0&&point.total?.count===0&&point.total?.amount===0;}
function reportBuckets(result){return Array.isArray(result.buckets_with_reports)?new Set(result.buckets_with_reports):null;}
function withoutReports(point,buckets){return point.missing>0&&buckets!==null&&!buckets.has(point.start);}
function chartInterval(s){const to=s.source==='daily'?s.to:O.periodEnd(s.to,s.displayType);return O.displayDay(s.from)+(to===s.from?'':' — '+O.displayDay(to));}
function chartOutputCurrent(s,current){
 const token=s.workspaceToken??window.sharedWorkspace?.state?.workspace_token;
 return ()=>current()&&window.referenceDetail?.active==='chartPanel'&&token===window.sharedWorkspace?.state?.workspace_token;
}
function plotSection(root,metric,title=titles[metric]){const section=UI.el('section',null,'metric-chart'),plot=UI.el('div',null,'metric-plot');section.append(UI.el('h3',title),plot);root.append(section);return plot;}
function chartExport(scope,isCurrent,table,metrics){
 if(window.referenceDetail?.active!=='chartPanel')return null;
 const req=UI.request(scope),options={table,metrics:[...metrics],hideEmpty:$('hideEmptyPeriods').checked,matchChart:true};
 const valid=chartOutputCurrent(scope,isCurrent);
 return {visible:Boolean(scope.data),export:async()=>{
  if(!valid())throw Error('Параметры графика изменились. Повторите расчёт.');
  const path=await api.chooseCsvPath('dinamika-'+table+'-'+scope.from+'-'+scope.to+'.csv');
  if(!path)return;
  if(!valid())throw Error('Данные изменились. Повторите расчёт.');
  await api.referenceTrendCsv(req,options,path,...(scope.data?[scope.data]:[]));
 }};
}
async function readWorkSeries(s,rows,current,signal){
 if(!rows.length||!current())return [];
 const keys=rows.map(row=>row.key);
 const series=s.data?await dailyTrend(api,s,s.displayType,{kind:'works',keys},workSelection(s),signal):
  await api.nativeWorkTimelines(s.revision,s.type,s.from,s.to,s.organizations,keys,
   s.source==='daily'?s.displayType:null,workSelection(s),signal);
 if(!current())return [];
 if(!Array.isArray(series)||series.length!==keys.length||series.some((item,i)=>item?.key!==keys[i])){
  throw Error('Несовпадающий набор рядов графика.');
 }
 return series;
}
function validateWorkSeries(series,totals){
 if(series.some(item=>item.granularity!==totals.granularity||item.points.length!==totals.points.length||
  item.points.some((point,i)=>point.start!==totals.points[i].start)))throw Error('Несовпадающие границы SQL-серий. Повторите расчёт.');
}
function treeWorkLabel(row,depth,render){
 if(!row.has_children&&!depth)return row.name;
 const label=UI.el(row.has_children?'button':'span',row.name,row.has_children?'text-button work-group-option chart-group-toggle':'chart-group-label');
 label.style.setProperty('--chart-tree-indent',Math.min(depth,8)*0.85+'rem');
 label.dataset.workName=row.name;
 if(!row.has_children)return label;
 label.type='button';
 label.setAttribute('aria-expanded','false');
 let expanded=false,ticket=0,rows=[],request=null;
 function clearRows(){for(const tr of rows){tr.firstElementChild?.firstElementChild?.clearTree?.();tr.remove();}rows=[];}
 function collapse(){
  expanded=false;ticket++;request?.abort();request=null;label.setAttribute('aria-expanded','false');clearRows();
 }
 async function open(index,restoreFocus){
  expanded=true;label.setAttribute('aria-expanded','true');clearRows();
  request?.abort();
  const active=new AbortController();request=active;
  const signal=AbortSignal.any([render.signal,active.signal]);
  const mine=++ticket,anchor=label.closest('tr');
  const current=()=>mine===ticket&&expanded&&label.isConnected&&render.current();
  function append(tr){
   tr.classList.add('chart-group-child');tr.dataset.treeDepth=String(depth+1);
   (rows.at(-1)||anchor).after(tr);rows.push(tr);
  }
  function status(text){
   const tr=UI.el('tr'),cell=UI.el('td',text,'muted small chart-group-status');
   cell.colSpan=render.columns;tr.append(cell);append(tr);return cell;
  }
  status('Загрузка работ и подгрупп…');
  try{
   const exclusions=render.scope.excludedGroupKeys;
   const page=await api.unifiedGroupChildrenAtPage(render.scope.revision,row.key,index,...(exclusions?.length?[exclusions]:[]));
   if(!current())return;
   const series=await readWorkSeries(render.scope,page.rows,current,signal);
   if(!current())return;
   validateWorkSeries(series,render.totals);clearRows();
   const groupPath=render.csvRows?[...render.groupPath,row.name]:null;
   const childRender=groupPath?{...render,groupPath}:render;
   for(const [i,entry] of page.rows.entries()){
    const tr=UI.el('tr'),first=UI.el('td');
    const child=treeWorkLabel(entry,depth+1,childRender);
    if(typeof child==='string')first.textContent=child;else first.append(child);
    const value=p=>observed(series[i].points[p])?.[render.metric];
    const values=render.indices.map(value);
    const detailGroup=groupPath&&entry.has_children;
    tr.append(first,...values.map(n=>UI.el('td',detailGroup?'':fmt(n,render.metric))));
    if(detailGroup)tr.classList.add('chart-detail-group');
    if(groupPath)render.csvRows.set(tr,[[...groupPath,entry.name].join(' / '),...render.csvIndices.map(p=>detailGroup?null:value(p)??null)]);
    append(tr);
   }
   if(!page.rows.length)status('В группе нет работ или подгрупп.');
   if(page.total_rows>50){
    const controls=status(''),host=UI.el('span');
    controls.append(host);
    const pager=window.sqlRowScroll.attach(host,{
     index,size:50,total:page.total_rows,count:page.rows.length,controlsOnly:true,footer:controls,
     label:'Страницы группы '+row.name,go:next=>open(next,true)
    });
    if(restoreFocus)(pager?.querySelector('[data-page-action=choose]')||label).focus({preventScroll:true});
   }
  }catch(error){if(current()){clearRows();status('Не удалось открыть группу. '+errorText(error));if(restoreFocus)label.focus({preventScroll:true});}}
  finally{if(request===active)request=null;}
 }
 label.addEventListener('click',()=>{if(expanded)collapse();else void open(0);});
 label.openTree=()=>open(0);
 label.clearTree=collapse;
 return label;
}
function printWorkTree(section,interval,scope){
 const button=UI.el('button','Печать текущей страницы','button secondary');button.hidden=true;
 button.type='button';
 button.addEventListener('click',()=>{
  const root=UI.el('section'),table=section.querySelector('table').cloneNode(true);
  table.querySelectorAll('td.chart-group-status').forEach(cell=>cell.parentElement.remove());
  table.querySelectorAll('button[data-work-name]').forEach(toggle=>{
   const label=UI.el('span',toggle.dataset.workName,'chart-group-label');
   label.style.setProperty('--chart-tree-indent',toggle.style.getPropertyValue('--chart-tree-indent'));
   toggle.replaceWith(label);
  });
  root.id='referencePrintDocument';
  root.append(UI.el('h1','Динамика работ · '+section.querySelector('h3').textContent),
   UI.el('p','Период '+interval+'. Текущая страница и раскрытые группы.'));
  if(scope.excludedGroupKeys?.length)root.append(UI.el('p',excludedWorksLabel+'.'));
  root.append(table);
  document.body.append(root);
  document.body.dataset.referencePrint='document';
  try{window.print();}finally{root.remove();delete document.body.dataset.referencePrint;}
 });
 section.append(button);
}
async function renderCharts(index=seriesIndex,paging=false){
 const mine=invalidateChart();
 if(displayedChart?.scope.revision!==UI.revision)resetTablePeriods();
 layout();
 if(UI.snapshot?.reports===0&&window.referenceDetail?.setEmpty?.('chartPanel','database'))return;
 if(window.referenceDetail?.active&&window.referenceDetail.active!=='chartPanel')return;
 if(value('workViewMode')==='composition'||!scope||scope.revision!==UI.revision)return;const s={...scope,organizations:orgs(),selectedNames:allNames?[]:[...selectedRows.values()].map(r=>r.name),allNames},revision=s.revision;
 // The reference detail charts daily observations even when the shell selects a whole week or month.
 const detail=window.referenceDetail?.active==='chartPanel';
 if(detail&&s.source==='daily')s.displayType=dailyChartGrouping;
 const metrics=[...state.chartMetrics];
 const signal=(chartRequest=new AbortController()).signal;
 const sameRequest=()=>chartTicket===mine&&UI.revision===revision;
 const isCurrent=()=>sameRequest()&&(!detail||window.referenceDetail.active==='chartPanel');
 const requestedScope=scope;
 if(displayedChart?.scope.revision!==revision)for(const id of chartResults)clear(id,detail?'':'Загрузка…',!paging);
 chartBusy(true);
 // A mode change does not invalidate the last result for the same shared scope.
 if(displayedChart?.scope!==requestedScope)window.referenceDetail?.resetEmpty?.('chartPanel');
 const commitView=(granularity,metrics=[],hasTablePager=false)=>{
  if(!hasTablePager)resetTablePeriods();
  const grouping=granularity&&bucketLabel(granularity,s);
  const metricCaption=grouping&&metrics.length?metrics.map(m=>titles[m]).join(', ')+' · '+grouping:null;
  const appliesExclusions=s.excludedGroupKeys?.length&&!(value('chartBreakdown')==='organizations'&&value('chartOrgScope')==='all');
  const caption=[appliesExclusions?excludedWorksLabel:null,metricCaption].filter(Boolean).join(' · ')||null;
  displayedChart={scope:requestedScope,mode:state.chart,caption};layout();
  if(granularity&&state.chart==='line'){
   const caption=s.data?[chartInterval(s),...outputContext(s).map(([key,value])=>key+': '+value),grouping].join(' · '):undefined;
   if(s.data)window.unifiedChartPrint?.($('chartsContainer'),{caption,isCurrent:chartOutputCurrent(s,isCurrent)});
   else window.unifiedChartPrint?.($('chartsContainer'));
  }
  window.referenceDetail?.refreshChartCaption?.();
 };
 const commitEmpty=reason=>{
  if(!window.referenceDetail?.setEmpty?.('chartPanel',reason))return false;
  for(const id of chartResults)clear(id);
  clear('chartHelp');
  commitView();
  return true;
 };
 try{if(value('chartBreakdown')==='organizations'){const granularity=await departmentCharts(s,isCurrent,metrics);if(isCurrent())commitView(granularity,metrics);return;}
  if(!allNames&&!selectedRows.size){if(commitEmpty('selection'))return;throw Error('Выберите хотя бы одну работу или группу.');}
  const continuous=state.chart!=='table'&&detail;
  const ranked=continuous&&allNames;
  const sourceCatalog=Boolean(s.data?.source_id)&&allNames;
  const chartRanks=new Map();
  const pageSize=state.chart==='table'?50:ranked?10:continuous&&!allNames?selectedRows.size:8;let rows,seriesTotal;
  if(ranked){
   const rankings=await Promise.all(metrics.map(metric=>api.nativeAnalysisRanking(
    revision,s.type,s.from,s.to,s.organizations,null,metric,'chart',null,s.excludedGroupKeys?.length?workSelection(s):null,s.data)));
   if(!isCurrent())return;
   for(const [index,metric] of metrics.entries())chartRanks.set(metric,rankings[index].rows);
   rows=[...new Map(rankings.flatMap(ranking=>ranking.rows.map(row=>[row.key,row]))).values()];
  }else if(allNames){
   const exclusions=s.excludedGroupKeys;
   const page=sourceCatalog?
    await dailyWindow(api,{...s,baseFrom:s.from,baseTo:s.to},{selectedNames:workSelection(s),pageIndex:index,limit:pageSize},signal):
    await api.unifiedNameOptionsAtPage(revision,'',index,pageSize,true,...(exclusions?.length?[exclusions]:[]));
   if(!isCurrent())return;rows=page.rows;seriesTotal=page.total_rows;
  }
  else {const roots=topLevelWorkRows([...selectedRows.values()]),offset=index*pageSize;seriesTotal=roots.length;rows=roots.slice(offset,offset+pageSize);}
  if(!rows.length){if(commitEmpty('range'))return;commitView();clear('chartsContainer','Нет работ для графика.');clear('dataTable','Нет работ для таблицы.');clear('chartOrgTotals');return;}
  const [totals,series]=await Promise.all([
   s.data?dailyTrend(api,s,s.displayType,{kind:'total'},workSelection(s),signal):
    api.nativeAnalysisTimeline(revision,s.type,s.from,s.to,s.organizations,null,s.source==='daily'?s.displayType:null,workSelection(s)),
   readWorkSeries(s,rows,isCurrent,signal)
  ]);
  if(!isCurrent())return;
  validateWorkSeries(series,totals);
  const nonzeroWorkBuckets=new Set(totals.zero_buckets_with_nonzero_works);
  const buckets=reportBuckets(totals),hide=$('hideEmptyPeriods').checked;
  if((!totals.points.length||totals.points.every(p=>withoutReports(p,buckets)))&&commitEmpty('range'))return;
  window.referenceDetail?.resetEmpty?.('chartPanel');
  const hiddenZero=p=>confirmedZero(p)&&!nonzeroWorkBuckets.has(p.start);
  const points=hide?totals.points.filter(p=>!hiddenZero(p)&&!withoutReports(p,buckets)):totals.points;
  const periods=descriptors(points,totals.granularity,s);
  const hiddenPeriods=hide?descriptors(totals.points.filter(hiddenZero),totals.granularity,s):[];
  window.referenceDetail?.setChartPeriodCount?.(points.length);
  const indices=points.map(p=>totals.points.indexOf(p));
  const data=points.map((p,i)=>{if(p.missing>0&&!Number.isFinite(observed(p)?.count))return null;return new Map(rows.map((row,j)=>[row.key,observed(series[j].points[indices[i]])]));});
  const root=state.chart==='table'?$('dataTable'):$('chartsContainer');
  for(const id of chartResults)clear(id,'',$(id)!==root);
  chartStatus(s,totals.granularity,points.length,totals.points.length,totals.points.some(incomplete),s.excludedGroupKeys?.length?excludedWorksLabel+'.':'Показаны выбранные работы.');
  if(totals.points.length&&!points.length){
   clear(root.id,allPeriodsHidden,false);
   commitView(totals.granularity,metrics);seriesIndex=index;
   return;
  }
  let hasTablePager=false;
  if(state.chart==='table'){
   const detailed=s.chartGroupDetails,csvHeaders=['Работа / группа',...periods.map(O.displayPeriod)];
   let labels=[];
   hasTablePager=renderChartTablePeriods(root,periods,isCurrent,(tableRoot,page,offset)=>{
    if(!isCurrent())return;
    for(const label of labels)label.clearTree?.();
    labels=[];
    const end=offset+page.length;
    for(const metric of metrics){
     const visible=rows.map(row=>{
      const values=data.map(map=>map?.get(row.key)?.[metric]??null);
      return {row,values,zero:values.length>0&&values.every(n=>n===0)};
     }).sort((a,b)=>Number(a.zero)-Number(b.zero));
     const total=['Итого по выбранным работам',...points.map(p=>observed(p)?.[metric]??null)];
     const csvRows=detailed?new WeakMap():null;
     const detail={scope:s,metric,totals,indices:indices.slice(offset,end),csvIndices:indices,
      columns:page.length+1,current:isCurrent,signal,csvRows,groupPath:[]};
     const raw=[total],contents=[[total[0],...total.slice(offset+1,end+1).map(n=>fmt(n,metric))]];
     let firstGroup;
     for(const {row,values} of visible){
      const label=treeWorkLabel(row,0,detail),detailGroup=detailed&&row.has_children;
      if(row.has_children)labels.push(label);
      if(detailGroup&&!firstGroup)firstGroup=label;
      raw.push([row.name,...values.map(n=>detailGroup?null:n)]);
      contents.push([label,...values.slice(offset,end).map(n=>detailGroup?'':fmt(n,metric))]);
     }
     let table;
     const pageValues=values=>s.data?values.map(row=>[row[0],...row.slice(offset+1,end+1)]):values;
     const rowsForCsv=detailed?()=>pageValues(Array.from(table.tBodies[0].rows)
      .flatMap(tr=>csvRows.has(tr)?[csvRows.get(tr)]:[])):pageValues(raw);
     const caption=chartInterval(s)+(detailed?' · Работы внутри групп. Раскройте группу для детализации.':'')
      +(metric==='average'?' · прочерк означает неполные данные или неположительное количество.':' · прочерк означает неполные данные.');
     UI.table(tableRoot,metric,caption,['Работа / группа',...page.map(O.displayPeriod)],contents,tableOutput(s,{
      title:detailed?titles[metric]+' · Работы внутри групп':undefined,
      tableClass:'chart-work-table',
      csvHeaders:s.data?['Работа / группа',...page.map(O.displayPeriod)]:csvHeaders,
      csvRows:rowsForCsv,
      csvContext:detailed?null:chartExport(s,isCurrent,'works',[metric])
     },chartOutputCurrent(s,isCurrent),[['Группировка',bucketLabel(totals.granularity,s)]]));
     if(detailed){
      table=tableRoot.lastElementChild.querySelector('table');
      Array.from(table.tBodies[0].rows).forEach((tr,i)=>{
       csvRows.set(tr,raw[i]);
       if(visible[i-1]?.row.has_children)tr.classList.add('chart-detail-group');
      });
      void firstGroup?.openTree();
     }
     if(!s.data?.source_id&&rows.some(row=>row.has_children))printWorkTree(tableRoot.lastElementChild,chartInterval(s),s);
    }
   });
  }else for(const metric of metrics){
   const visible=chartRanks.get(metric)??rows;
   const plot=plotSection($('chartsContainer'),metric,titles[metric]+' · '+chartInterval(s));
   if(!visible.length){plot.append(UI.el('p','Нет ненулевых значений по показателю за выбранный диапазон.','muted small'));continue;}
   UI.drawChart(periods,new Set(s.organizations),metric,plot,{chart:state.chart,orientation:orientation(),continuous,...chartSizing(state.chart),
    hiddenPeriods,categories:visible.map(row=>row.key),limit:pageSize,data,
    label:key=>window.analysisSummary.itemLabel(visible.find(row=>row.key===key),true),
    pointNotice:i=>incomplete(points[i])?(points[i].missing?'Неполные данные: пропусков '+points[i].missing:'В некоторых строках сумма не указана.'):''});
  }
  commitView(totals.granularity,metrics,hasTablePager);seriesIndex=index;
  if(ranked&&sourceCatalog){
   pager(root,index,i=>renderCharts(i,true),{size:pageSize,total:seriesTotal,count:rows.length,label:'Работы на графике',current:isCurrent});
  }else if(ranked)root.prepend(UI.el('p','До 10 работ и групп по каждому показателю. Полный список доступен в таблице.','muted small'));
  else if(!continuous)pager(root,index,i=>{seriesIndex=i;return renderCharts(i,true);},{size:pageSize,total:seriesTotal,count:rows.length,label:state.chart==='table'?'Страницы таблицы':'Работы на графике',current:isCurrent});
 }catch(error){if(isCurrent()){window.referenceDetail?.resetEmpty?.('chartPanel');for(const id of ['chartsContainer','dataTable'])clear(id,'Не удалось построить аналитику. '+errorText(error));clear('chartOrgTotals');clear('chartHelp');commitView();}}
 finally{if(sameRequest())chartBusy(false);}
}
function chartStatus(s,granularity,shown,total,partial,selection){
 const host=$('chartHelp'),grouping=bucketLabel(granularity,s);
 const info=UI.el('button','ⓘ','text-button'),note=UI.el('span',selection+' Группировка '+grouping+'. Прочерк означает отсутствие пригодного значения. Пропуски не считаются нулём. Сумма / количество рассчитывается при положительном количестве.');
 note.id='chartStatusInfo';note.hidden=true;info.type='button';
 info.setAttribute('aria-label','Пояснение о пропусках и расчёте показателей');
 info.setAttribute('aria-controls',note.id);info.setAttribute('aria-expanded','false');
 info.addEventListener('click',()=>{note.hidden=!note.hidden;info.setAttribute('aria-expanded',String(!note.hidden));});
 host.replaceChildren(UI.el('span','Подразделений: '+s.organizations.length+' · '),UI.el('span','Периодов: '+shown+' из '+total+' · '),
  UI.el('span',total===0?'Нет данных':partial?'Частичные значения':'Полные данные',partial?'warn':''),info,note);
 if(s.source==='daily'&&granularity==='month'&&s.displayType!=='month'){
  host.append(UI.el('span',' · Для этого диапазона используется группировка по месяцам.'));
 }
}
async function departmentCharts(base,isCurrent,chosen){
 const signal=chartRequest?.signal;
 const all=value('chartOrgScope')==='all',s=all?{...base,selectedNames:[],selectedKeys:[],excludedGroupKeys:[],allNames:true}:base;
 if(!all&&!base.allNames&&!selectedRows.size)throw Error('Нет отмеченных работ. Выберите работы или учитывайте все выполненные работы.');
 const selection=workSelection(s);
 const read=organizations=>s.data?dailyTrend(api,{...s,organizations},s.displayType,{kind:'organizations'},selection,signal):
  api.nativeOrganizationTrends(s.revision,s.type,s.from,s.to,organizations,null,s.source==='daily'?s.displayType:null,selection);
 const [trends,organizations]=await Promise.all([read(s.organizations.slice(0,8)),s.data?
  organizationRanges(api,s,selection,signal).then(ranges=>ranges.after):
  api.nativeAnalysisOrganizations(s.revision,s.type,s.from,s.to,s.organizations,null,selection)]);
 if(!isCurrent())return;
 let buckets=reportBuckets(trends);
 for(let offset=8;offset<s.organizations.length;offset+=8){
  const page=await read(s.organizations.slice(offset,offset+8));
  if(!isCurrent())return;
  trends.series.push(...page.series);
  const extra=reportBuckets(page);
  if(buckets&&extra){for(const start of extra)buckets.add(start);}else buckets=null;
 }
 for(const id of ['chartsContainer','dataTable','chartOrgTotals'])clear(id);
 const rawSeries=trends.series||[],first=rawSeries[0]?.points||[],hide=$('hideEmptyPeriods').checked;
 if((!first.length||first.every(p=>withoutReports(p,buckets)))&&window.referenceDetail?.setEmpty?.('chartPanel','range')){clear('chartHelp');return trends.granularity;}
 window.referenceDetail?.resetEmpty?.('chartPanel');
 const zeros=first.map((_,i)=>hide&&rawSeries.every(series=>confirmedZero(series.points[i])));
 const keep=first.map((p,i)=>!hide||(!zeros[i]&&!withoutReports(p,buckets)));
 const points=first.filter((_,i)=>keep[i]),periods=descriptors(points,trends.granularity,s);
 const hiddenPeriods=descriptors(first.filter((_,i)=>zeros[i]),trends.granularity,s);
 window.referenceDetail?.setChartPeriodCount?.(points.length);
 const data=first.map((_,i)=>new Map(rawSeries.map(series=>[series.organization,observed(series.points[i])]))).filter((_,i)=>keep[i]);
 function pointNotice(i,shown=s.organizations){
  const index=first.indexOf(points[i]);
  const missing=rawSeries.filter(series=>shown.includes(series.organization)&&incomplete(series.points[index])).map(series=>series.organization);
  return missing.length?'Неполные данные: '+missing.join(', ')+'.':'';
 }
 const filteredAll=first.length>0&&!points.length;
 if(filteredAll)clear(state.chart==='table'?'dataTable':'chartsContainer',allPeriodsHidden,false);
 if(state.chart==='table'){
  const includePeriod=periods.length>1;
  const headers=['Подразделение',...(includePeriod?['Период']:[]),...chosen.map(metric=>titles[metric])];
  const raw=s.organizations.flatMap(org=>data.map((map,index)=>[
   org,...(includePeriod?[O.displayPeriod(periods[index])]:[]),...chosen.map(metric=>map.get(org)?.[metric]??null)
  ]));
  const metricsStart=includePeriod?2:1,root=$('dataTable'),pageSize=50;
  const csvContext=chartExport(s,isCurrent,'organizations',chosen);
  function drawPage(index){
   clear('dataTable','',false);
   const rows=raw.slice(index*pageSize,(index+1)*pageSize);
   UI.table(root,'amount',chartInterval(s),headers,
    rows.map(row=>[...row.slice(0,metricsStart),...row.slice(metricsStart).map((n,i)=>fmt(n,chosen[i]))]),
    tableOutput(s,{title:'Все выбранные показатели по подразделениям',tableClass:includePeriod?'chart-departments-by-period':'chart-departments-table',
     totalRow:false,csvRows:s.data?raw.slice(index*pageSize,(index+1)*pageSize):raw,csvContext},
     chartOutputCurrent(s,isCurrent),[['Группировка',bucketLabel(trends.granularity,s)]]));
   if(raw.length>pageSize)pager(root,index,drawPage,{size:pageSize,total:raw.length,count:rows.length,label:'Страницы подразделений',current:isCurrent});
  }
  if(!filteredAll)drawPage(0);
 }else if(!filteredAll){
  const continuous=window.referenceDetail?.active==='chartPanel';
  const sizing=chartSizing(state.chart);
  if(chosen.length>1&&value('chartSeriesLayout')==='combined')UI.drawDepartments(periods,s.organizations,chosen,data,plotSection($('chartsContainer'),'amount',O.departmentChartTitle(s.organizations.length,chosen.length)+' · '+chartInterval(s)),{orientation:orientation(),continuous,...sizing});
  else for(const metric of chosen)UI.drawChart(periods,new Set(s.organizations),metric,plotSection($('chartsContainer'),metric,titles[metric]+' · '+chartInterval(s)),{chart:state.chart,orientation:orientation(),continuous,...sizing,limit:continuous?s.organizations.length:undefined,hiddenPeriods,seriesType:'organizations',categories:s.organizations,data,pointNotice});
 }
 const raw=organizations.map(org=>[org.org,...chosen.map(metric=>observed(org)?.[metric]??null),incomplete(org)?(org.missing?'Пропусков: '+org.missing:'Есть строки без суммы'):'Полные данные']);
 UI.table($('chartOrgTotals'),'amount',chartInterval(s),['Подразделение',...chosen.map(m=>titles[m]),'Полнота данных'],raw.map(row=>[row[0],...row.slice(1,-1).map((n,i)=>fmt(n,chosen[i])),row.at(-1)]),tableOutput(s,{title:'Итог по подразделениям за диапазон',totalRow:false,csvRows:raw,
  headerHelp:[null,...chosen.map(()=>null),
   'При пропусках итог учитывает доступные отчёты, а здесь указано число пропущенных периодов.'],
  csvContext:chartExport(s,isCurrent,'organizationTotals',chosen)},chartOutputCurrent(s,isCurrent)));
 chartStatus(s,trends.granularity,points.length,first.length,rawSeries.some(series=>series.points.some(incomplete)),s.excludedGroupKeys?.length?excludedWorksLabel+'.':all?'Учитываются все выполненные работы.':'Учитываются отмеченные работы и группы.');
 return trends.granularity;
}
async function configure(snapshot){
 if(!snapshot){ticket++;nameTicket++;invalidateScope();clear('overviewAlerts','Подготовка данных…');clear('categories');return;}
 const mine=++ticket,revision=snapshot.revision,workspaceToken=window.sharedWorkspace?.state?.workspace_token;
 workTotal=null;++workCountTicket;invalidateScope();
 if(lastRevision!==null&&(lastRevision!==revision||lastWorkspaceToken!==workspaceToken)){selectionReady=false;allNames=false;excludedGroupKeys=[];selectedRows.clear();}
 lastRevision=revision;lastWorkspaceToken=workspaceToken;
 // The report shell supplies its single resolved scope. Do not race it with
 // an independent default period or a ranking while the picker is open.
 if(window.reportPicker)return;
 if(window.referenceFilters?.activeData?.source_id){
  const shared=window.referenceFilters.scope;
  if(shared?.data?.source_id===window.referenceFilters.activeData.source_id)return applyReferenceScope(shared);
  return;
 }
 filters();const kind=value('periodType')||'week';
 try{const options=await api.unifiedPeriodOptions(revision,'day',kind,null,1);if(!valid(mine,revision))return;
  for(const id of ['overviewPeriod','rangeStart','rangeEnd']){const old=$(id).dataset.periodType,reset=old!==kind||!$(id).value;UI.setPeriodInput(id,kind,reset?(options.max||new Date().toISOString().slice(0,10)):undefined);}
  if(!options.total_rows){scope=null;for(const id of ['overviewKpis','overviewInsights','overviewOrganizations'])clear(id);clear('overviewAlerts','Дневных отчётов пока нет.');$('printSummary').disabled=true;void names();return;}
  nameIndex=0;seriesIndex=0;await calculate();
 }catch(error){if(valid(mine,revision)){scope=null;clear('overviewAlerts','Не удалось открыть периоды. '+errorText(error));}}
}
function print(){const captured=printCapture;
 if(!captured||captured.revision!==UI.revision||captured.scope.workspaceToken!=null&&captured.scope.workspaceToken!==window.sharedWorkspace?.state?.workspace_token){UI.notice('Дождитесь загрузки сводки.',true);return;}
 const root=$('printReport');root.replaceChildren();root.append(UI.el('h1','Сводка выполненных работ'),UI.el('p','Анализируемый период: '+sourceRangeLabel(captured.scope)),
  UI.el('p','Базовый период: '+sourceRangeLabel(captured.before)),UI.el('p','Подразделения: '+captured.scope.organizations.join(', ')),UI.el('p','Дата подготовки: '+new Date().toLocaleDateString('ru-RU')));
 if(captured.scope.data)root.append(UI.el('p','Данные: '+captured.scope.dataLabel+' · Ревизия '+captured.revision));
 const add=(title,headers,rows)=>{root.append(UI.el('h2',title));const table=UI.el('table'),head=UI.el('thead'),tr=UI.el('tr');for(const label of headers)tr.append(UI.el('th',label));head.append(tr);table.append(head);const body=UI.el('tbody');for(const values of rows){const line=UI.el('tr');for(const v of values)line.append(UI.el('td',v));body.append(line);}table.append(body);root.append(table);};
 const {before,after:current}=captured.summary;
 const average=overviewValue(current,'average');
 add('Основные показатели',['Показатель','Текущий результат','Относительно базового периода'],Object.keys(titles).map(metric=>{
  const value=overviewValue(current,metric);
  return [titles[metric],fmt(value,metric),overviewDifference(captured.summary[metric==='average'?'summary_average':metric],metric)];
 }));
 if(!current.complete||!before.complete)root.append(UI.el('p','Сравнение учитывает доступные отчёты. Пропуски не считаются нулём.'));
 if(Number.isFinite(average))root.append(UI.el('p',summaryAverageNote));
 if(!current.complete&&current.available_reports>0)add('Частичный итог по доступным отчётам',['Исходных отчётов','Сумма','Количество','Сумма / количество'],[[String(current.available_reports),fmt(current.available_total.amount,'amount'),fmt(current.available_total.count,'count'),fmt(average,'average')]]);
 if(current.invalid_reports||current.duplicate_issues||current.overlap_issues||current.import_warning_reports)root.append(UI.el('p','В исходных отчётах есть замечания. Некорректных: '+current.invalid_reports+', дубликатов: '+current.duplicate_issues+', перекрытий: '+current.overlap_issues+', с замечаниями импорта: '+current.import_warning_reports+'. Суммы относятся к распознанной детализации; перед использованием проверьте контроль качества данных.'));
 add('По подразделениям',['Подразделение','Сумма','Количество'],captured.organizations.map(org=>[org.org,fmt(observed(org)?.amount,'amount'),fmt(observed(org)?.count,'count')]));
 for(const metric of ['amount','count']){const entries=(captured.result['top_'+metric]||[]).filter(row=>Number.isFinite(row[metric]?.delta)&&row[metric].delta!==0).slice(0,5);if(entries.length)add('Крупнейшие изменения: '+titles[metric],['Услуга или группа','Было','Стало','Изменение'],entries.map(row=>[window.analysisSummary.itemLabel(row),fmt(row[metric].base,metric),fmt(row[metric].current,metric),changeValue(row[metric].delta,metric).value]));}
 root.append(UI.el('p','Единицы суммы и количества необходимо сверять с исходными Excel. Дробное количество может означать объём, а не число работ.'),UI.el('p','Сводка сформирована локально. Группы учитываются без двойного подсчёта. Отсутствие отчёта не считается нулём. Рост показателя сам по себе не означает улучшение эффективности.'));window.print();
}
function init(){if(initialized)return;initialized=true;state.selectedMetrics=state.selectedMetrics||new Set(['amount','count']);state.chartMetrics=state.chartMetrics||new Set(['amount','count']);state.chart='bar';
 $('periodType').addEventListener('change',()=>{invalidateScope();void configure(UI.snapshot);});
 for(const id of ['overviewMode','overviewPeriod','rangeStart','rangeEnd'])$(id).addEventListener('change',()=>{seriesIndex=0;void calculate();});
 $('analysisBasePeriod').addEventListener('change',()=>{$('analysisBasePeriod').dataset.userSelected='true';seriesIndex=0;void calculate();});
 for(const id of ['chartBreakdown','chartOrgScope','chartSeriesLayout','chartOrientation'])$(id).addEventListener('change',()=>{seriesIndex=0;void renderCharts();});
 for(const group of document.querySelectorAll('#chartPanel [data-chart-choice]')){
  group.addEventListener('click',({target})=>{
   const button=target.closest('button');
   const input=$(group.dataset.chartChoice);
   if(!button||input.disabled||button.value===input.value)return;
   input.value=button.value;
   input.dispatchEvent(new Event('change',{bubbles:true}));
  });
 }
 $('hideEmptyPeriods').addEventListener('change',()=>{seriesIndex=0;void renderCharts();});
 $('hideEmptyPeriods').addEventListener('keydown',event=>{
  if(event.key==='Enter'&&!event.repeat){event.preventDefault();event.currentTarget.click();}
 });
 $('chartPeriodGrouping').addEventListener('change',()=>{
  if(!['day','week','month'].includes(value('chartPeriodGrouping')))return;
  dailyChartGrouping=value('chartPeriodGrouping');seriesIndex=0;tablePeriodPage=0;void renderCharts();
 });
 let sizingFramePending=false;
 for(const [id,key] of [['chartPeriodSpacing','spacing'],['chartHeight','height']]){
  const slider=$(id);
  slider.addEventListener('input',()=>{
   const size=chartSizes[displayedChartMode()];if(!size)return;
   size[key]=slider.valueAsNumber;
   updateSizeLabel(slider);
   if(sizingFramePending)return;
   sizingFramePending=true;
   requestAnimationFrame(()=>{
    sizingFramePending=false;
    O.redrawCharts($('chartsContainer'));
   });
  });
 }
 syncChartSize();
 $('workViewMode').addEventListener('change',()=>{void renderCharts();});
 document.querySelectorAll('[data-chart]').forEach(button=>button.addEventListener('click',()=>{state.chart=button.dataset.chart;seriesIndex=0;void renderCharts();}));
 $('categorySearch').addEventListener('input',()=>{nameTicket++;window.sqlRowScroll?.reset($('categories'));if(searchTimer)clearTimeout(searchTimer);searchTimer=setTimeout(()=>{searchTimer=null;void names();},160);});
 $('selectAll').addEventListener('click',()=>{allNames=true;excludedGroupKeys=[];selectedRows.clear();void changeWorks(true);});
 $('clearAll').addEventListener('click',()=>{allNames=false;excludedGroupKeys=[];selectedRows.clear();void changeWorks(true);});
 $('selectTop').addEventListener('click',async()=>{if(await top())await changeWorks(true);});
 $('advancedAnalytics').addEventListener('toggle',()=>{if($('advancedAnalytics').open)void renderCharts();});$('printSummary').addEventListener('click',print);
 UI.onSnapshot(configure);UI.onView('dashboard',()=>{if(!window.reportPicker&&!scope&&UI.snapshot)void configure(UI.snapshot);});
}
// Apply the shared shell filters in one revision. Dispatching several native change
// events here would publish transient mixtures of old and new date boundaries.
function applyReferenceScope(shared){
 if(!shared||shared.revision!==UI.revision){lastReferenceMetric=null;++ticket;invalidateScope();return;}
 const kind=shared.displayType;
 $('periodType').value=kind;$('overviewMode').value=shared.overviewMode;
 for(const [id,date] of [['rangeStart',shared.from],['rangeEnd',shared.to],['overviewPeriod',shared.from],['analysisBasePeriod',shared.baseFrom]])UI.setPeriodInput(id,kind,date);
 $('analysisBasePeriod').dataset.userSelected='true';
 state.selectedOrganizations=new Set(shared.organizations);
 if(window.referenceDetail?.active!=='overviewPanel'||lastReferenceMetric!==shared.metric)state.selectedMetrics=new Set([shared.metric]);
 if(!customChartMetrics)state.chartMetrics=new Set([shared.metric]);
 lastReferenceMetric=shared.metric;
 selectedRows=new Map(shared.nameRows.map(row=>[row.key,row]));
 allNames=shared.allNames;excludedGroupKeys=[...(shared.excludedGroupKeys||[])];selectionReady=true;seriesIndex=0;nameIndex=0;tablePeriodPage=0;
 filters();selectionCount();return calculate(shared);
}
window.unifiedAnalytics=Object.freeze({init,applyReferenceScope,get displayedOverviewScope(){return displayedOverviewScope;},get displayedChartScope(){return displayedChart?.scope||null;}});
})();
