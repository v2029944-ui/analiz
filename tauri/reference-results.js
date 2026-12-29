/* Reference summary and changes presentation over bounded native SQL queries. */
(function(){
'use strict';
const api=window.desktopAPI,$=selector=>document.querySelector(selector),all=selector=>[...document.querySelectorAll(selector)];
const {titles,observed,hasReports,summaryAverage,incomplete,workLabel,workSelection}=window.analysisSummary,categories={up:'Рост',down:'Снижение',new:'Новые работы',gone:'Только в периоде сравнения'};
let initialized=false,scope=null,screen='s1',generation=0,changesTicket=0,modalTicket=0,searchTimer=null,summaryData=null,changeData=null,changeRequest=null;
let selectedSummaryAbort=null,selectedSummaryRows=null;
let csvJob=null,pairedCsv=null,csvExplanation=null;
let modalHeading=null,shownSummaryRevision=null,shownChangesRevision=null,scopeBlocked=false;
const CHANGES_PAGE_SIZE=50;
let orgSort='amount',orgAscending=false,leaderDirection='up';
let kind='significant',page=0,percent=30,minCount=5,minAmount=1000;
const el=(tag,text,cls)=>{const n=document.createElement(tag);if(text!==undefined&&text!==null)n.textContent=String(text);if(cls)n.className=cls;return n;};
const button=(text,run,cls='btn')=>{const n=el('button',text,cls);n.type='button';n.addEventListener('click',run);return n;};
const fmt=(n,metric='amount')=>Number.isFinite(n)?new Intl.NumberFormat('ru-RU',{minimumFractionDigits:metric==='count'?3:2,maximumFractionDigits:metric==='count'?3:2}).format(n===0?0:n):'—';
const quantityDisplay=new Intl.NumberFormat('ru-RU',{maximumFractionDigits:3});
const thresholdsFormat=new Intl.NumberFormat('ru-RU',{maximumFractionDigits:20});
const overviewValue=(value,metric)=>metric==='count'&&Number.isFinite(value)?quantityDisplay.format(value===0?0:value):fmt(value,metric);
const displayedChange=(delta,metric)=>window.analysisSummary.displayedChange(delta,metric,fmt);
function pct(n,summary=false){
 if(!Number.isFinite(n))return '—';
 if(n===0)return '0,0%';
 if(Math.abs(n)<0.05)return summary?'< 0,1%':Math.abs(n)<1e-9?'0,0%':'≈ 0,0%';
 return (n>0?'+':'−')+new Intl.NumberFormat('ru-RU',{maximumFractionDigits:1,minimumFractionDigits:1}).format(Math.abs(n))+'%';
}
const date=d=>/^\d{4}-\d{2}-\d{2}$/.test(d||'')?d.slice(8)+'.'+d.slice(5,7)+'.'+d.slice(0,4):'—';
const rangeFormat=new Intl.DateTimeFormat('ru-RU',{day:'numeric',month:'short',year:'numeric',timeZone:'UTC'});
const compactRangeFormat=new Intl.DateTimeFormat('ru-RU',{day:'numeric',month:'long',timeZone:'UTC'});
const datedCompactRangeFormat=new Intl.DateTimeFormat('ru-RU',{day:'numeric',month:'long',year:'numeric',timeZone:'UTC'});
function range(a,b,formatter=rangeFormat){
 const first=new Date(a+'T12:00:00Z'),last=new Date(b+'T12:00:00Z');
 if(!Number.isFinite(first.getTime())||!Number.isFinite(last.getTime())||first>last)return '—';
 if(a===b)return formatter.format(first);
 return formatter.formatRange?formatter.formatRange(first,last):formatter.format(first)+' — '+formatter.format(last);
}
const visibleRange=s=>range(s.displayFrom||s.from,s.displayTo||s.to);
function compactRange(s){
 const from=s.displayFrom||s.from,to=s.displayTo||s.to,year=String(new Date().getUTCFullYear());
 const current=from?.slice(0,4)===year&&to?.slice(0,4)===year;
 return range(from,to,current?compactRangeFormat:datedCompactRangeFormat);
}
const baseRange=s=>range(s.displayBaseFrom||s.baseFrom,s.displayBaseTo||s.baseTo);
const textError=e=>window.analizUserError?window.analizUserError(e):(e?.message||String(e));
const usable=s=>s&&Number.isSafeInteger(s.revision)&&Array.isArray(s.organizations)&&s.organizations.length>0;
function resultDialog(title,anchor){const body=window.referenceDesktop.dialog(title,anchor);modalHeading=body.firstElementChild;return body;}
function notify(message){if(window.unifiedUI?.notice)window.unifiedUI.notice(message,true);else if(window.referenceDesktop?.notice)window.referenceDesktop.notice(message,true);else $('#referenceChangesMessage')?.replaceChildren(el('p',message));}
function updatePrintButtons(id){
 const root=$(id),summary=id==='#s1';
 const busy=root?.getAttribute('aria-busy')==='true'||(summary&&selectedSummaryAbort!==null);
 for(const node of root?.querySelectorAll('button')||[])if(node.textContent.includes('Печать')){
  node.inert=busy;
  node.disabled=busy||!(summary?summaryData:changeData);
 }
}
function setBusy(id,busy){
 const root=$(id);root?.setAttribute('aria-busy',String(busy));
 const selectors=id==='#s1'?'.metrics-grid,.quality-notice,.data-card,.insight-card,#divisionChart':'.kpi,.leaders,.table-viewport,.pager-footer,.match-note,.quality-notice,[data-export-changes]';
 for(const node of root?.querySelectorAll(selectors)||[])node.inert=busy;
 if(id==='#s2')$('#referenceChangesRetry').setAttribute('aria-disabled',String(busy));
 updatePrintButtons(id);
}
function captions(s,roots=['#s1','#s2']){
 for(const root of roots){
  const caption=$(root+' .report-range');
  if(!caption)continue;
  if(root==='#s1'){
   caption.textContent=s?'Сводка за выбранный период':'Выберите периоды и подразделения';
   const compact=$('#s1 .compact-report-range');
   const selection=$('#reportShell [data-pick="orgs"]')?.textContent?.trim();
   const organizations=selection?.startsWith('Все (')?'Все подразделения':selection;
   if(compact)compact.textContent=s?compactRange(s)+(organizations?' · '+organizations:'')+(s.dataLabel?' · '+s.dataLabel:''):'';
  }else if(s){
   const [from,to,baseFrom,baseTo]=[s.displayFrom||s.from,s.displayTo||s.to,s.displayBaseFrom||s.baseFrom,s.displayBaseTo||s.baseTo];
   const sameYear=[from,baseFrom,baseTo].every(value=>value?.slice(0,4)===to?.slice(0,4));
   caption.replaceChildren(el('span',range(from,to,sameYear?compactRangeFormat:datedCompactRangeFormat).replace(/ г\.$/,'')),' · ',
    el('span','Сравнение с '+range(baseFrom,baseTo,datedCompactRangeFormat).replace(/ г\.$/,'')));
   if(s.dataLabel)caption.append(' · ',el('span','Данные: '+s.dataLabel));
  }
  else caption.textContent='Выберите периоды и подразделения';
 }
}
const summaryAverageBasis='По доступным данным';
const summaryMetricTitle=(metric,values)=>metric==='average'&&Number.isFinite(summaryAverage(values))&&
 (Number.isFinite(values?.partial_average_quantity)||!Number.isFinite(values?.average))
 ?'Известная сумма / всё количество':titles[metric];
const pairedMetricTitle=metric=>metric==='average'?'Сумма / количество по сопоставимым строкам':titles[metric];
function labeledSummaryAverage(values){
 const average=summaryAverage(values);
 return Number.isFinite(average)?fmt(average,'average')+' '+summaryAverageBasis:'—';
}
const hasMetricData=value=>Number.isFinite(value?.count)||Number.isFinite(value?.amount);
const completeDivisionSide=(row,side)=>row?.[side+'_complete']??hasMetricData(row?.[side]);
function divisionCoverageText(row){
 const before=completeDivisionSide(row,'before'),after=completeDivisionSide(row,'after');
 const hasBefore=row?.before_observed??before,hasAfter=row?.after_observed??after;
 const coverage=before&&after?'полные отчёты за оба интервала':
  !hasBefore&&!hasAfter?'нет пригодных отчётов за оба интервала':
  !before&&!after?'неполные базовый и анализируемый интервалы':
  !before?'неполный базовый интервал':'неполный анализируемый интервал';
 const notes=[];
 for(const [side,label,complete] of [['before','база',before],['after','анализ',after]]){
  if(!complete)continue;
  const missing=['count','amount'].filter(metric=>!Number.isFinite(row?.[side]?.[metric])).map(metric=>titles[metric].toLowerCase());
  if(missing.length)notes.push(label+' · нет полного значения: '+missing.join(', '));
 }
 return [coverage,...notes].join('. ');
}
const canCompare=summary=>hasReports(summary?.before)&&hasReports(summary?.after);
const partialComparison=summary=>canCompare(summary)&&!(summary.before.complete&&summary.after.complete);
function amountComparisonNote(summary){
 if(!canCompare(summary))return '';
 const periods=[summary.before,summary.after];
 if(periods.some(period=>!Number.isFinite(observed(period)?.amount)))return 'Для сравнения нужна указанная сумма в каждом интервале.';
 if(!periods.some(period=>period.amount_missing_rows))return '';
 return 'Сравниваются известные суммы. На разницу могут влиять пропуски в Excel.';
}
function averageComparisonNote(summary){
 return [summary.before,summary.after].map((period,i)=>{
  const text=window.analysisSummary.averageNote(period);
  return text?(i?'Текущий период: ':'База: ')+text:'';
 }).filter(Boolean).join(' ');
}
function averageDisplay(values){
 if(Number.isFinite(values?.average))return fmt(values.average,'average');
 if(!Number.isFinite(values?.count))return '—';
 if(values.count<=0)return 'Количество ≤ 0';
 return 'Нет сопоставимых строк';
}
function pairedAverageCaption(values,base,change){
 let text='Среднее по заполненным строкам — '+averageDisplay(values);
 if(!Number.isFinite(values?.average))return text;
 if(!Number.isFinite(base))return text+', нет базы сравнения';
 if(!Number.isFinite(change?.delta))return text+', сравнение недоступно';
 text+=', было '+fmt(base,'average');
 if(base!==0&&Number.isFinite(change.percent))text+=', '+pct(change.percent,true).replace(/,0%$/,'%');
 return text;
}
function summaryCards(values,comparison,comparable,totalOrganizations){
 const cards=all('#s1 .metric-card'),metrics=['amount','count','average'];
 // Older shells have no metric attributes. Never infer a missing key in a marked grid.
 const keyed=cards.some(card=>card.dataset.metric);
 for(const [index,card]of cards.entries()){
  const metric=keyed?card.dataset.metric:metrics[index];if(!metrics.includes(metric))continue;
  const value=metric==='average'?summaryAverage(values):values?.[metric];
  const split=metric==='average'&&Number.isFinite(value)&&
   (Number.isFinite(values?.partial_average_quantity)||!Number.isFinite(values?.average));
  card.querySelector('.metric-name').textContent=summaryMetricTitle(metric,values)+(split?' — ':'');
  card.querySelector('.metric-value').textContent=overviewValue(value,metric);
  const delta=card.querySelector('.metric-delta');delta.replaceChildren();const m=comparison?.summary?.[metric];
  const base=observed(comparison?.summary?.before)?.[metric];
  if(metric==='average')delta.style.gridColumn=split?'1 / -1':'';
  if(split){
   const coverage=window.analysisSummary.averageCoverage(values);
   delta.append(el('span',summaryAverageBasis+' · '+overviewValue(values.amount,'amount')+' / '+overviewValue(values.count,'count'),'mut'));
   if(coverage)delta.append(el('span',coverage,'mut'));
   delta.append(el('strong',pairedAverageCaption(values,base,m),'paired-average'));
  }
  if(Number.isFinite(m?.delta)&&(metric!=='average'||(Number.isFinite(base)&&Number.isFinite(values?.average)))){
   const change=window.analysisSummary.displayedChange(m.delta,metric,overviewValue);
   const showPercent=Number.isFinite(m.percent)&&(metric!=='average'||base!==0);
   const percentText=showPercent?' ('+pct(m.percent,true)+')':'';
   const compactValue=showPercent?
    (change.direction==='up'?'▲ ':change.direction==='down'?'▼ ':'')+pct(m.percent,true):change.label;
   const basis=metric==='average'?'По сопоставимым строкам · ':'';
   const full=el('span',basis+change.label+percentText,change.direction),compact=el('span',basis+compactValue,change.direction);
   full.dataset.metricVariant='full';
   compact.dataset.metricVariant='compact';
   delta.append(full,compact);
  }
  else if(!comparison)delta.append(el('span','Загрузка…','mut'));
  if(comparison?.summary?.before){
   const summary=comparison.summary;
   const label=metric==='average'?'Было по сопоставимым строкам ':'Было ';
   const baseLabel=el('span',label+overviewValue(base,metric),'mut metric-base');
   if(!split)delta.append(baseLabel);
   if(metric==='amount'){
    const note=amountComparisonNote(summary);
    if(note)delta.append(el('span',note,'mut'));
   }
   if(metric==='average'&&canCompare(summary)){
    const note=averageComparisonNote(summary);
    if(note||!Number.isFinite(m?.delta)){
     const details=el('details',null,'metric-average-details');
     details.append(el('summary','Данные для сравнения средних'),el('p',note||'Для сравнения нужны сопоставимые строки с суммой и положительным количеством в обоих интервалах.','mut'));
     if(split)details.append(baseLabel);
     delta.append(details);
    }
   }
  }
  if(metric==='amount'&&comparison&&totalOrganizations>0){
   const label=partialComparison(comparison.summary)?'По доступным отчётам':comparable?'по '+comparable+' из '+totalOrganizations:'Почему недоступно?';
   delta.append(button(label,e=>openSample(e.target),'metric-sample sample-link'));
  }
  if(metric==='average'&&Number.isFinite(value)&&!split)delta.append(el('span',summaryAverageBasis,'mut'));
  const note=el('p',null,'metric-info');
  const icon=el('span',null,'metric-info-icon');
  icon.setAttribute('aria-hidden','true');
  note.append(icon,split?'Данные заполнены частично':metric==='average'?'Известная сумма / всё известное количество':'Единица измерения не задана');
  card.querySelector('.metric-info')?.remove();
  card.append(note);
 }
}
function historicalQuality(period){
 if(!period)return '';
 const parts=[];
 if(period.invalid_reports>0)parts.push('ошибочных отчётов по всем подразделениям — '+period.invalid_reports);
 if(period.import_warning_reports>0)parts.push('отчётов с замечаниями в выбранных подразделениях — '+period.import_warning_reports);
 if(period.duplicate_issues>0)parts.push('признаков дублирования в выбранных подразделениях — '+period.duplicate_issues);
 if(period.overlap_issues>0)parts.push('признаков пересечения в выбранных подразделениях — '+period.overlap_issues);
 return parts.length?'За всю историю отчётов этого типа: '+parts.join(', ')+'.':'';
}
function comparisonStatus(comparable,total,summary){
 const noBaseline=summary?.before?.available_reports===0,noCurrent=summary?.after?.available_reports===0;
 if(noBaseline&&noCurrent)return 'За оба интервала нет пригодных данных.';
 if(noBaseline)return 'За базовый интервал нет пригодных данных.';
 if(noCurrent)return 'За анализируемый интервал нет пригодных данных.';
 if(partialComparison(summary))return 'Сравнение по доступным отчётам. Полные отчёты у '+comparable+' из '+total+' подразделений.';
 if(comparable)return 'Полные отчёты у '+comparable+' из '+total+' подразделений.';
 return 'Ни у одного выбранного подразделения нет пригодных отчётов за весь базовый и анализируемый интервалы.';
}
function notice(root,s,comparable,summary){
 const current=summary?.after,baseline=summary?.before;
 const n=$(root+' .quality-notice');if(!n)return;const span=n.querySelector('span');const excluded=s.organizations.filter(org=>!comparable.includes(org));
 const warnings=historicalQuality(current);
 const missingAmounts=[[current,'отчётный'],[baseline,'базовый']].filter(([period])=>
  period?.available_reports>0&&(period.amount_missing_rows===true||(period.amount_missing_rows==null&&period.available_total?.amount==null)));
 const missingAmount=missingAmounts.length>0;
 const quantityPartial=[current,baseline].some(period=>period?.quantity_missing_rows);
 const quantityNotice=quantityPartial?' В исходных строках есть суммы без количества.':'';
 const averageNotice=window.analysisSummary.averageNote(current);
 const amountNotice=missingAmounts.map(([period,label])=>
  ' За '+label+' период количество учтено, а сумма '+(Number.isFinite(observed(period)?.amount)?
   'рассчитана по заполненным ячейкам.':'недоступна, поскольку не указана ни в одной строке.')).join('')+
  ((missingAmount||quantityPartial)&&averageNotice?' '+averageNotice:'')+quantityNotice;
 const shareNotice=root==='#s1'&&current?.amount_missing_rows&&observed(current)?.amount>0?' Доли рассчитаны по заполненным суммам.':'';
 const gap=current?.missing===1&&baseline?.missing===0?current.single_missing:baseline?.missing===1&&current?.missing===0?baseline.single_missing:null;
 const detail=excluded.length===1&&gap?.org===excluded[0]&&date(gap.start)!=='—'?' · '+date(gap.start)+': нет пригодного отчёта':'';
 const partial=excluded.length>0||current?.complete===false||baseline?.complete===false;
 n.hidden=!partial&&current?.complete===true&&baseline?.complete===true&&!warnings&&!missingAmount&&!quantityPartial;
 if(n.hidden){span.replaceChildren();return;}
 const knownMissing=[baseline,current].every(period=>Number.isSafeInteger(period?.missing)&&period.missing>=0);
 const missing=knownMissing?baseline.missing+current.missing:'—';
 const absent=baseline?.available_reports===0||current?.available_reports===0;
 const partialCurrent=root==='#s1'&&current?.available_reports>0&&current.complete===false;
 const coverage=absent?(partialCurrent?'Итоги частичные. ':'')+comparisonStatus(0,s.organizations.length,summary):
  partialCurrent?'Итоги частичные':partial?'Неполное сравнение':summary?'Оба интервала покрыты':'Полнота уточняется';
 const details=el('span',null,'quality-details');details.id=root.slice(1)+'QualityDetails';details.hidden=true;
 const explanation=partial&&!absent?(root==='#s1'?'Сравнение по доступным отчётам. ':'В таблице показаны изменения по доступным отчётам. '):'';
 details.textContent=explanation+'Пропуск — сочетание «подразделение × период» без пригодного отчёта. Учитываются оба выбранных интервала, включая будущие даты. Пропуски не считаются нулём. Наличие отчётов не подтверждает полноту источника.'+
  (detail?' '+excluded[0]+detail+'.':'')+(warnings?' '+warnings:'')+amountNotice+shareNotice;
 const info=button('ⓘ',()=>{
  details.hidden=!details.hidden;info.setAttribute('aria-expanded',String(!details.hidden));
 },'quality-info');
 info.setAttribute('aria-expanded','false');info.setAttribute('aria-controls',details.id);info.setAttribute('aria-label','Подробности о полноте и замечаниях отчётов');
 const counters=el('span',null,'quality-counters');
 counters.append(el('span',coverage.replace(/\.$/,'')+' · полные подразделения: '+comparable.length+' из '+s.organizations.length),
  el('span','Пропусков: '+missing));
 const issues=[warnings?'Есть замечания':'',missingAmount?'Есть строки без суммы':''].filter(Boolean);
 n.classList.toggle('coverage-confirmed',!partial&&!absent&&current?.complete===true&&baseline?.complete===true);
 if(issues.length)counters.append(el('span',issues.join(' · '),'coverage-issues'));
 counters.append(info);span.replaceChildren(counters,details);
}
function appendTableRow(body,values){
 const tr=el('tr');
 values.forEach((value,i)=>{const td=el('td',typeof value==='object'&&value!==null?null:value,i?'num':'');if(value&&typeof value==='object')td.append(value);tr.append(td);});
 body.append(tr);
}
function writeTable(table,headers,rows){if(!table)return;table.querySelector('tfoot')?.replaceChildren();let head=table.querySelector('thead'),body=table.querySelector('tbody');if(!head){head=el('thead');table.append(head);}if(!body){body=el('tbody');table.append(body);}const tr=el('tr');for(const h of headers){const th=el('th',h);th.setAttribute('scope','col');tr.append(th);}head.replaceChildren(tr);
 body.replaceChildren();for(const row of rows)appendTableRow(body,row);return body;}
function summaryLeaders(result,metric){
 const root=$('#s1 .insight-card');if(!root)return;
 root.querySelector('h2').textContent='Изменения по работам';
 const body=root.querySelector('.leader-list');
 body.replaceChildren();
 for(const control of root.querySelectorAll('[data-leader-direction]')){
  const direction=control.dataset.leaderDirection, rising=direction==='up';
  const count=result?.[metric+'_leaders']?.[direction]?.length;
  control.setAttribute('aria-pressed',String(direction===leaderDirection));
  control.textContent=(rising?'▲ Рост':'▼ Снижение')+(count===undefined?'':' · '+count);
 }
 if(partialComparison(result?.summary))body.append(el('p','По доступным отчётам','mut'));
 const rows=result?.[metric+'_leaders']?.[leaderDirection]||[];
 for(const row of rows){
  const line=el('div',null,'insight-row'),change=displayedChange(row.delta,metric);
  const comparison=Number.isFinite(row.percent)?pct(row.percent,true):row.is_new?'Новая':'';
  const value=el('strong',change.label,change.direction);
  if(comparison)value.append(el('span',' '+comparison,'insight-percent'));
  line.append(el('span',row.name),value);body.append(line);
 }
 if(!rows.length)body.append(el('p','Нет сопоставимых работ с '+(leaderDirection==='up'?'ростом.':'снижением.'),'mut'));
}
function divisionHeaders(metric){
 const measure=metric==='count'?'количества':metric==='average'?'суммы на единицу':'суммы';
 return ['Подразделение',titles.amount,titles.count,'Доля',titles.average,'Изменение '+measure];
}
function drawDivisions(data,restoreFocus=false){
 const {organizations,result,observed:total,comparable,scope:s}=data;
 const metric=s.metric,divisions=new Map(result.divisions.map(row=>[row.organization,row]));
 const keys=['org','amount','count','share','average','delta'];
 const rows=organizations.map(org=>({...org,...org.observed,share:total?.amount>0?org.amount_share:null,
  delta:divisions.get(org.org)?.[metric]?.delta}));
 rows.sort((a,b)=>{
  const x=a[orgSort],y=b[orgSort];
  if(orgSort!=='org'&&Number.isFinite(x)!==Number.isFinite(y))return Number.isFinite(x)?-1:1;
  const diff=orgSort==='org'?x.localeCompare(y,'ru'):(x??0)-(y??0);
  return (orgAscending?diff:-diff)||a.org.localeCompare(b.org,'ru');
 });
 data.csvOrganizations=rows.map(row=>row.org);
 const table=$('#s1 table'),headers=divisionHeaders(metric);
 writeTable(table,headers,rows.map(org=>{
   const value=org.observed;
   const label=el('span',org.org);
   if(incomplete(org))label.append(' ',el('small',hasMetricData(value)?'частичные данные':'Нет данных','coverage-label'));
   if(!comparable.includes(org.org)&&hasMetricData(value)){const warning=button('',e=>openSample(e.target.closest?e.target.closest('button'):e.target),'org-warning');warning.setAttribute('aria-label',org.org+' · неполные отчёты. Показать состав сравнения');warning.title='В базовом или анализируемом интервале есть пропуски отчётов';const icon=document.createElementNS('http://www.w3.org/2000/svg','svg');icon.setAttribute('viewBox','0 0 24 24');icon.setAttribute('width','17');icon.setAttribute('height','17');icon.setAttribute('fill','none');icon.setAttribute('stroke-width','1.7');icon.setAttribute('aria-hidden','true');const path=document.createElementNS('http://www.w3.org/2000/svg','path');path.setAttribute('d','M12 3 2 21h20L12 3zM12 10v5M12 18v.5');icon.append(path);warning.append(icon);label.append(warning);}
   const share=org.share,shareCell=el('span',Number.isFinite(share)?new Intl.NumberFormat('ru-RU',{maximumFractionDigits:1,minimumFractionDigits:1}).format(share)+'%':'—');
   if(Number.isFinite(share)&&share>=0){const bar=el('div',null,'bar'),fill=el('i');fill.style.width=Math.min(100,share)+'%';bar.append(fill);shareCell.append(bar);}
   const change=displayedChange(org.delta,metric);
   return [label,fmt(value?.amount),overviewValue(value?.count,'count'),shareCell,averageDisplay(value),el('span',change.value,change.direction)];
 }));
 let foot=table.querySelector('tfoot');if(!foot){foot=el('tfoot');table.append(foot);}
 foot.replaceChildren();
 const change=displayedChange(result.summary[metric]?.delta,metric);
 appendTableRow(foot,['Итого',fmt(total?.amount),overviewValue(total?.count,'count'),total?.amount>0?'100,0%':'—',fmt(total?.average,'average'),el('span',change.value,change.direction)]);
 table.querySelectorAll('th').forEach((th,i)=>{
  const key=keys[i],active=key===orgSort;
  const sort=button(headers[i],()=>{
   if(csvJob?.tab==='s1')csvJob.control.abort();
   orgAscending=key===orgSort?!orgAscending:key==='org';orgSort=key;drawDivisions(data,true);
  },'division-sort');
  if(key==='delta')sort.replaceChildren('Изменение',el('span',headers[i].slice('Изменение'.length),'division-change-measure'));
  if(active)th.setAttribute('aria-sort',orgAscending?'ascending':'descending');
  th.replaceChildren(sort);if(active&&restoreFocus)sort.focus({preventScroll:true});
 });
}
async function suggestWeeklyReports(s,period,current){
 const note=$('#summaryWeeklyReports');
 if(!note||s.hasDailyReports!==false&&(s.displayType!=='week'||period.complete))return;
 const noDaily=s.hasDailyReports===false,from=noDaily?null:s.from,to=noDaily?null:s.to;
 try{
  const page=await api.managementReportWindow(s.revision,{report_type:'week',organization:null,from,to},0,1);
  if(!current()||!page.total_rows)return;
  const message=noDaily?(s.data?.source_id?'Для выбранного источника нет дневных отчётов. ':'Дневных отчётов пока нет. ')+
   'Загруженные недельные отчёты доступны в списке.':'В выбранном диапазоне есть недельные отчёты. Анализ рассчитан по дневным отчётам.';
  note.replaceChildren(message+' ',button('Открыть список отчётов',e=>window.unifiedReports.openList(e.currentTarget),'btn'));
  note.hidden=false;
 }catch{/* The stored-report list is supplementary to the daily summary. */}
}
function visibleBlock(id){
 return window.reportPicker?.active?.blocks.find(block=>block.id===id)?.visible??true;
}
const compactChart=window.matchMedia?.('(max-width: 920px)');
function preferredChartMetric(s){
 const metric=window.reportPicker?.active?.chartMetric;
 return metric==='amount'||metric==='count'?metric:s.metric;
}
function clearDivisionChart(){
 window.analizWorkspace?.showChart(null);
 const fallback=$('#divisionNumbersFallback');
 if(fallback){fallback.hidden=true;fallback.replaceChildren();}
}
function showDivisionChart(data){
 const {scope:s,result,organizations}=data;
 if(!visibleBlock('chart'))return;
 if(window.reportPicker?.active){
  const simple=$('#s1').matches(':not([data-full-summary],[data-custom-blocks])');
  if(screen!=='s1'||simple&&(compactChart?.matches||$('#refRoot').hasAttribute('data-filter-sidebar'))){
   clearDivisionChart();
   return;
  }
  if(!window.analizWorkspace?.showChart){
   const host=$('#divisionNumbersFallback');
   host.replaceChildren();
   host.hidden=visibleBlock('table');
   if(!host.hidden){
    host.append(el('p','Диаграмма недоступна. Показаны значения по периодам.'));
    printDivisionChart(host,s,data);
   }
   return;
  }
 }
 window.analizWorkspace?.showChart({result,organizations,metric:preferredChartMetric(s),showNumbers:!visibleBlock('table'),
  baseline:baseRange(s),period:visibleRange(s),format:overviewValue});
}
function summaryRetry(s,ticket){
 const retry=button('Повторить расчёт',async()=>{
  if(retry.disabled||s!==scope||generation!==ticket||!usable(scope)||!checkContext()||$('#s1').getAttribute('aria-busy')==='true')return;
  retry.disabled=true;
  document.getElementById('sheet')?.close?.();
  setBusy('#s1',true);
  try{await refreshSummary(s,ticket);}
  finally{retry.disabled=false;}
 });
 retry.className='button secondary';
 return retry;
}
async function refreshSummary(s,ticket,ready){
 const current=()=>ticket===generation&&scope===s&&matchesContext(displayedContext);
 try{
  const [result,organizations]=ready?[ready.result,ready.organizations]:await window.analysisSummary.read(api,s,visibleBlock('changes'));
  if(!current())return;
  if(!result?.summary?.after||!Array.isArray(result.divisions)||!Array.isArray(organizations))throw Error('Некорректный результат SQL-сводки.');
  const comparable=result.divisions.filter(r=>s.organizations.includes(r.organization)&&completeDivisionSide(r,'before')&&completeDivisionSide(r,'after')).map(r=>r.organization);
  const rows=organizations.map(org=>({...org,observed:observed(org)}));
  const after=result.summary.after,available=observed(after);
  captions(s,['#s1']);shownSummaryRevision=s.revision;summaryData={scope:s,result,organizations:rows,observed:available,comparable};
  summaryCards(available,result,comparable.length,s.organizations.length);notice('#s1',s,comparable,result.summary);if(screen==='s2'&&changeData)notice('#s2',s,changeData.comparable,result.summary);if(visibleBlock('changes'))summaryLeaders(result,s.metric);
  if(s.data?.source_id&&after.available_reports===0){
   $('#s1 .quality-notice').hidden=false;
   $('#s1 .quality-notice span').prepend(el('p','За анализируемый период нет дневных отчётов от выбранного источника.'));
  }
  if(visibleBlock('table'))drawDivisions(summaryData);
  showDivisionChart(summaryData);
  if(!ready){
   const week=++weeklyTicket;
   void suggestWeeklyReports(s,after,()=>week===weeklyTicket&&matchesContext(displayedContext));
  }
 }catch(error){if(current()){captions(s,['#s1']);shownSummaryRevision=null;summaryData=null;writeTable($('#s1 table'),divisionHeaders(s?.metric||'amount'),[]);summaryLeaders(null,s.metric);summaryCards(null,{summary:{}},0,0);$('#s1 .quality-notice').hidden=false;const problem=$('#s1 .quality-notice span');
  problem.textContent='Не удалось рассчитать сводку: '+textError(error);
  problem.append(summaryRetry(s,ticket));}}
 finally{if(ticket===generation&&scope===s&&checkContext()){
  if(!summaryData)clearDivisionChart();
  const csv=$('#s1 .data-card button');
  csv.disabled=!summaryData||csvJob?.tab==='s1';
  if(pairedCsv)pairedCsv.disabled=csv.disabled;
  describeCsv();
  setBusy('#s1',false);
 }}
}
function selectionCaption(s,print=false){
 const excluded=s.excludedGroupKeys?.length||0;
 const names=excluded?s.excludedGroupNames||[]:(s.selectedNames||[]).map((name,i)=>{
  const row=s.nameRows?.[i];
  return row?.name===name?window.analysisSummary.itemLabel(row,true):name;
 });
 const compact=!print&&(names.length>3||names.join(' · ').length>180);
 if(excluded){
  if(compact||names.length!==excluded||names.some(name=>!name))return 'Все работы, кроме исключённых групп ('+excluded+')';
  return 'Все работы, кроме '+(excluded===1?'группы «':'групп «')+names.join('», «')+'»';
 }
 return compact?'Выбрано позиций: '+names.length:names.join(' · ');
}
async function refreshSelectedSummary(s,ticket,ready){
 const root=$('#selectedWorkSummary');
 if(s.allNames!==false&&!s.excludedGroupKeys?.length)return;
 const selection=workSelection(s),names=s.selectedNames||[],excluded=s.excludedGroupKeys?.length||0;
 const caption=$('#selectedWorkSummaryScope'),status=$('#selectedWorkSummaryStatus'),metrics=$('#selectedWorkSummaryMetrics');
 root.hidden=false;
 if(!excluded&&!names.length){
  status.textContent='Отметьте работы или группы в фильтрах.';
  return;
 }
 caption.textContent=selectionCaption(s);
 root.setAttribute('aria-busy','true');
 const request=selectedSummaryAbort||new AbortController();selectedSummaryAbort=request;
 const current=()=>ticket===generation&&scope===s&&matchesContext(displayedContext);
 try{
  if(!ready&&!selectedRead)selectedRead=window.analysisSummary.compare(api,s,selection,false,request.signal);
  const {summary}=ready||await selectedRead;
  if(!current())return;
  if(!summary?.before||!summary?.after)throw Error('Некорректный результат SQL-сводки.');
  const {before,after}=summary;
  const baseline=hasReports(before)?observed(before):null,totals=hasReports(after)?observed(after):null;
  const averageNote=averageComparisonNote(summary);
  selectedSummaryRows=Object.entries(titles).map(([metric,title])=>[
   averageNote?pairedMetricTitle(metric):title,metric==='average'?averageDisplay(totals):overviewValue(totals?.[metric],metric),
   overviewValue(baseline?.[metric],metric),window.analysisSummary.displayedChange(summary[metric]?.delta,metric,overviewValue).label,
  ]);
  metrics.replaceChildren(...selectedSummaryRows.map(([title,value,base,delta])=>{
   const item=el('div');
   const comparison=el('dd',null,'mut selected-work-comparison');
   comparison.append(el('span','Было '+base));
   if(delta!=='—')comparison.append(' ',el('span',delta.replace(/^([▲▼]) /,'$1\u00a0'),'selected-work-delta'));
   item.append(el('dt',title,'mut'),el('dd',value,'num'),comparison);
   return item;
  }));
  const coverage=!hasReports(after)?'За выбранный период нет пригодных отчётов.':
   incomplete(after)||incomplete(before)?'Итоги по доступным данным. Пропуски не считаются нулём.':'';
  status.textContent=[coverage,amountComparisonNote(summary),averageNote].filter(Boolean).join(' ');
  selectedComparison={summary};
 }catch(error){
  if(current())status.textContent='Не удалось рассчитать итоги по выборке. '+textError(error);
 }finally{if(ticket===generation&&selectedSummaryAbort===request){selectedRead=null;selectedSummaryAbort=null;root.setAttribute('aria-busy','false');updatePrintButtons('#s1');}}
}
function summaryRequest(s){
 return {revision:s.revision,reportType:s.type,from:s.from,to:s.to,baseFrom:s.baseFrom,baseTo:s.baseTo,organizations:s.organizations.slice(),metric:s.metric,percent:0,minCount:0,minAmount:0,kind:'all',search:'',sort:'name',page:0};
}
function request(s){return {...summaryRequest(s),percent,minCount,minAmount,kind,search:$('#s2 input[placeholder]')?.value.trim()||'',sort:$('#s2 [data-sort]')?.value||'delta',page};}
function dailyRequest(s,request){
 const {metric,percent,minCount,minAmount,kind,search,sort,page}=request;
 return {scope:window.analysisSummary.dailyPair(s),metric,percent,min_count:minCount,min_amount:minAmount,kind,search,sort,page};
}
function readChanges(s,request,signal){
 return s.data?api.nativeDailyChanges(dailyRequest(s,request),signal):api.referenceChanges(request,signal);
}
function announceChanges(message){
 const status=$('#referenceChangesStatus');
 if(screen==='s2'&&status.textContent!==message)status.textContent=message;
}
function setChangesSearchError(invalid){
 const search=$('#s2 input[placeholder]');
 if(invalid){
  search.setAttribute('aria-invalid','true');
  search.setAttribute('aria-describedby','referenceChangesMessage');
 }else{
  search.removeAttribute('aria-invalid');
  search.removeAttribute('aria-describedby');
 }
}
function renderCounts(counts,result=null){
 for(const [i,key] of ['up','down','new','gone'].entries()){
  const card=all('#s2 .kpi')[i];if(!card)continue;
  const count=counts?.[key],known=Number.isSafeInteger(count)&&count>=0;
  card.querySelector('[data-count]').textContent=known?(key==='up'?'▲ ':key==='down'?'▼ ':'')+count.toLocaleString('ru-RU'):'—';
  if(key==='up'||key==='down')card.children[2].textContent='Работы, прошедшие порог';
  card.setAttribute('aria-pressed',String(kind===key));
  card.setAttribute('aria-label',categories[key]+', '+(known?count:'нет данных')+'. Фильтр таблицы');
 }
 for(const control of all('#s2 [data-change-direction]')){
  const key=control.dataset.changeDirection, aggregate=key==='significant';
  // The cards cover the whole sample. The direction buttons filter the search results.
  const count=aggregate?result?.default_total??(kind==='significant'?result?.total:result?.significant)
   :result?.['searched_'+key]??counts?.[key];
  if(aggregate)control.title='Значимые изменения, новые и исчезнувшие позиции, а также строки с доступным значением без вычислимой разницы. Учитывается поиск.';
  control.textContent=(aggregate?'Все':categories[key])+(Number.isFinite(count)?' · '+count.toLocaleString('ru-RU'):'');
  control.setAttribute('aria-pressed',String(kind===key));
 }
}
let changesAbort=null;
function clearChanges(s,message,{retry=false}={}){
 shownChangesRevision=null;changeData=null;changeRequest=null;
 renderCounts(null);renderChangeLeader(null,s?.metric||'amount','Данные недоступны');changeLabels(s);
 const excluded=$('#s2 .excluded-orgs');if(excluded){excluded.textContent='';excluded.hidden=true;}
 $('#s2 .match-note').hidden=true;$('#s2 .quality-notice').hidden=true;
 window.sqlRowScroll?.reset($('#s2 .table-viewport'));
 writeTable($('#s2 .changes-table'),['Работа','Подразделение','Было','Стало','Изменение','Изменение, %'],[]);
 $('#s2 .table-empty').hidden=!message&&!retry;
 const status=$('#referenceChangesMessage');
 status.replaceChildren();
 if(message)status.append(el('p',message));
 $('#referenceChangesRetry').hidden=!retry;
 $('#s2 .pager-footer').replaceChildren();$('#s2 [data-export-changes]').disabled=true;
 setChangesSearchError(false);announceChanges(message);
}
function renderChangeLeader(leader,metric,empty='Нет сопоставимых данных'){
 const banner=$('#s2 .leaders');
 banner.hidden=!leader;
 banner.style.gridTemplateColumns='1fr';
 all('#s2 .leaders .card').forEach((card,i)=>{
  card.hidden=i!==(metric==='count'?0:1);
  if(card.hidden)return;
  const change=displayedChange(leader?.delta,metric);
  const label=leader?.delta>0?'Наибольший рост':leader?.delta<0?'Наибольшее снижение':'Наибольшее изменение';
  card.querySelector('.leader-name').textContent=label+' · '+titles[metric]+': ';
  card.querySelector('.leader-value').textContent=change.label;
  card.querySelector('.leader-value').className='leader-value num '+change.direction;
  card.children[2].textContent=leader?workLabel(leader.name)+' · '+leader.org:empty;
 });
}
function pageControls(total,captured,count){
 const root=$('#s2 .table-viewport'),footer=$('#s2 .pager-footer');
 root.dataset.sqlScrollHost='reference-changes';
 window.sqlRowScroll.attach(root,{index:captured.page,size:CHANGES_PAGE_SIZE,total,count,footer,label:'Страницы анализа изменений',go:i=>{if(changeRequest!==captured)return false;page=i;return refreshChanges();}});
}
async function refreshChanges({debounceSearch=false,retrying=false}={}){
 if(scopeBlocked||!checkContext())return;
 if(csvJob?.tab==='s2')csvJob.control.abort();
 printAbort?.abort();changesAbort?.abort();clearTimeout(searchTimer);
 const active=document.activeElement;
 const focusAnchor=active?.closest?.('#s2 .kpi, #s2 .pager-footer button');
 const s=scope,ticket=++changesTicket,mine=generation;changeData=null;changeRequest=null;setBusy('#s2',true);
 const current=()=>scope===s&&mine===generation&&ticket===changesTicket&&matchesContext(displayedContext);
 if(!usable(s)){clearChanges(null,'Выберите периоды и подразделения.');setBusy('#s2',false);return;}
 if(shownChangesRevision!==s.revision)clearChanges(s,'',{retry:retrying});
 announceChanges('Загрузка изменений…');
 const captured=request(s),control=new AbortController();changesAbort=control;
 const job={scope:s,key:JSON.stringify(captured),control};changesPending=job;
 const start=()=>job.promise=loadChanges(s,captured,current,focusAnchor,control).finally(()=>{
  if(changesPending===job)changesPending=null;
 });
 if(debounceSearch){
  searchTimer=setTimeout(start,150);
  return;
 }
 return start();
}
async function loadChanges(s,captured,current,focusAnchor,control){
 try{
  if(new TextEncoder().encode(captured.search).length>512){
   clearChanges(s,'Сократите поисковый запрос до 512 байт UTF-8.');
   setChangesSearchError(true);
   return;
  }
  const result=await readChanges(s,captured,control.signal);if(!current())return;
  if(!Array.isArray(result?.rows)||result.rows.length>CHANGES_PAGE_SIZE||!Number.isSafeInteger(result.total)||result.total<0||!Number.isSafeInteger(result.searched)||!Number.isSafeInteger(result.significant)||result.significant<0||result.searched<result.significant||result.searched<result.total||!Array.isArray(result.comparable)||!Object.keys(categories).every(key=>Number.isSafeInteger(result.counts?.[key])&&result.counts[key]>=0))throw Error('Некорректная страница SQL-изменений.');
  captions(s,['#s2']);shownChangesRevision=s.revision;changeData=result;changeRequest=captured;
  const hasSample=result.searched||result.comparable.length||result.leader||Object.values(result.counts).some(n=>n>0);
  renderCounts(hasSample?result.counts:null,hasSample?result:null);
  renderChangeLeader(result.leader,s.metric);notice('#s2',s,result.comparable,summaryData?.result.summary);
  changeLabels(s);
  const changes=result.rows.map(row=>displayedChange(row.delta,s.metric));
  const rows=result.rows.map((row,i)=>[workLabel(row.name),row.org,fmt(row.before,s.metric),fmt(row.after,s.metric),changes[i].value,pct(row.percent)]);writeTable($('#s2 .changes-table'),['Работа','Подразделение','Было','Стало','Изменение','Изменение, %'],rows);for(const [i,tr]of all('#s2 .changes-table tbody tr').entries()){const row=result.rows[i],direction=changes[i].direction;tr.children[4].className='num '+direction;tr.children[5].className='num '+direction;const mobile=el('td',null,'mobile-position'),heading=el('div',null,'position-heading'),metric=el('div',null,'position-metric');mobile.setAttribute('colspan','6');heading.append(el('strong',workLabel(row.name)),el('span',row.org));metric.append(el('span',titles[s.metric]),el('strong',changes[i].value+' · '+pct(row.percent),direction),el('span','Было '+fmt(row.before,s.metric)+' → стало '+fmt(row.after,s.metric),'position-history'));mobile.append(heading,metric);tr.append(mobile);}
  const retry=$('#referenceChangesRetry');
  if(document.activeElement===retry)$('#s2 .changes-heading h2')?.focus();
  retry.hidden=true;
  $('#s2 .table-empty').hidden=Boolean(rows.length);
  const empty=$('#referenceChangesMessage');empty.replaceChildren();
  const noPositions=!rows.length&&!captured.search&&!result.comparable.length&&!result.searched;
  if(!rows.length){
   const filtered=captured.search||!['significant','all'].includes(kind);
   const title=noPositions?'Нет сопоставимых позиций':filtered?'Совпадений нет':kind==='significant'?'Значимых изменений нет':'Нет выполненных работ';
   empty.append(el('strong',title),el('p',noPositions?'Проверьте отчёты за оба периода и выбранные подразделения. Пропуски не считаются нулём.':'Измените запрос, категорию или чувствительность.'));
   if(filtered&&!noPositions)empty.append(button('Сбросить поиск и категорию',()=>{$('#s2 input[placeholder]').value='';kind='significant';page=0;return refreshChanges();}));
   announceChanges(title);
  }else announceChanges('Изменения загружены. Строк на странице: '+rows.length.toLocaleString('ru-RU')+'.');
  const note=$('#s2 .match-note');note.hidden=false;
  let caption=kind==='all'?'Все позиции · '+result.searched.toLocaleString('ru-RU'):kind==='significant'?'Значимые позиции · '+result.significant.toLocaleString('ru-RU'):
   kind==='up'||kind==='down'?categories[kind]+': '+result.total.toLocaleString('ru-RU')+' из '+result.significant.toLocaleString('ru-RU')+' позиций со значимыми изменениями':'Фильтр · '+categories[kind];
  if(kind==='significant'&&result.partial_fallback){
   const available='Доступные значения · '+(result.total-result.significant);
   caption=(result.significant?caption+' · ':'')+available+' · Изменение недоступно';
  }
  note.replaceChildren(el('span',caption));
  if(kind!=='significant'&&!noPositions)note.append(button('Только значимые',()=>{kind='significant';page=0;return refreshChanges();}));
  if(kind!=='all'&&result.searched>result.total)note.append(button('Показать все '+result.searched,()=>{kind='all';page=0;return refreshChanges();}));
  pageControls(result.total,captured,result.rows.length);$('#s2 [data-export-changes]').disabled=result.total===0;
 }catch(error){if(current()){captions(s,['#s2']);clearChanges(s,'Не удалось рассчитать изменения: '+textError(error),{retry:true});}}
 finally{
  if(changesAbort===control){changesAbort=null;checkContext();}
  if(current()){
  setBusy('#s2',false);
  // Chromium drops focus while an ancestor is inert. Restore it only after unlocking.
  if(focusAnchor&&screen==='s2'&&document.activeElement===document.body){
   const target=focusAnchor.isConnected?focusAnchor:$('#s2 input[placeholder]');target?.focus({preventScroll:true});
  }
 }}

}
function openSample(anchor){const data=summaryData,s=scope;if(!data||data.scope!==s)return;const root=resultDialog('Состав сравнения',anchor);document.getElementById('sheet')?.addEventListener('close',()=>{if(scope===s&&anchor?.isConnected)anchor.focus({preventScroll:true});},{once:true});const summary=data.result.summary;root.append(el('p',comparisonStatus(data.comparable.length,s.organizations.length,summary)),el('p','База: '+baseRange(s)+' · Анализ: '+visibleRange(s)));const list=el('ul');for(const org of s.organizations){const row=data.result.divisions.find(value=>value.organization===org);list.append(el('li',org+': '+divisionCoverageText(row)));}root.append(list);
 if(hasReports(summary.before)||hasReports(summary.after)){
  const table=el('table');table.className='sample-values';table.setAttribute('aria-label','Итоги по доступным отчётам');
  writeTable(table,['Показатель','Базовый период','Анализируемый период'],['amount','count'].map(metric=>[titles[metric],fmt(observed(summary.before)?.[metric],metric),fmt(observed(summary.after)?.[metric],metric)]));
  root.append(table);
 }
 root.append(el('p','Наличие отчётов не подтверждает полноту источника. Замечания импорта не означают автоматического исключения.','mut'));if(data.comparable.length&&data.comparable.length<s.organizations.length)root.append(button('Сравнить только подразделения с полными отчётами',()=>{document.getElementById('sheet')?.close();window.referenceFilters.setOrganizations(data.comparable.slice());}));root.append(button('Проверить отчёты',()=>openQuality(anchor)));}
function openQuality(anchor){
 const s=scope,mine=generation,modal=++modalTicket;
 if(!usable(s))return;
 const root=resultDialog('Качество отчётов',anchor);
 if(s.dataLabel)root.append(el('p','Данные · '+s.dataLabel,'mut'));
 const nav=el('div',null,'seg'),content=el('div');
 if(summaryData?.scope===s)root.append(button('← К составу сравнения',()=>openSample(anchor)));
 else root.append(el('p','Состав сравнения будет доступен после расчёта сводки.'),summaryRetry(s,mine));
 root.append(nav,content);
 const current=()=>scope===s&&mine===generation&&modal===modalTicket&&document.getElementById('sheet')?.open!==false;
 for(const [label,from,to]of [['Отчётный период',s.from,s.to],['База сравнения',s.baseFrom,s.baseTo]])nav.append(button(label,()=>draw(from,to)));
 function draw(from,to){
  if(!current())return;
  content.replaceChildren(el('p','Наличие отчёта не подтверждает полноту источника. Замечание импорта само по себе не исключает отчёт.','mut'));
  if(window.unifiedCoverage?.render)void window.unifiedCoverage.render(content,{...s,from,to},current);
  else content.append(el('p','Матрица качества данных недоступна.'));
 }
 draw(s.from,s.to);
}
function sensitivity(anchor){
 const root=resultDialog('Чувствительность анализа',anchor),slider=el('input'),output=el('output',percent+'%');
 const label=el('label','Порог изменения ','change-threshold-range');slider.type='range';slider.min='0';slider.max='200';slider.step='1';slider.value=String(percent);
 label.append(slider,output);root.append(label);slider.addEventListener('input',()=>{output.textContent=slider.value+'%';});
 const fields=[];
 for(const [text,n]of [['Минимум количества',minCount],['Минимум суммы',minAmount]]){
  const field=el('input'),caption=el('label',text+' ');field.type='number';field.min='0';field.step='any';field.required=true;field.value=String(n);
  caption.append(field);root.append(caption);fields.push(field);
 }
 root.append(el('p','Сильное изменение должно достигнуть процентного и абсолютного порогов. Рост числа не означает улучшение эффективности.','mut'));
 window.referenceDesktop.setDialogApply(button('Применить',()=>{
  const invalid=fields.find(field=>!field.value.trim()||!Number.isFinite(Number(field.value))||Number(field.value)<0);
  if(invalid){invalid.focus?.();invalid.reportValidity?.();return;}
  percent=Number(slider.value);[minCount,minAmount]=fields.map(field=>Number(field.value));
  document.getElementById('sheet')?.close();sensitivityCaption();page=0;return refreshChanges();
 }));
}
function sensitivityCaption(){const n=$('#s2 .filter-threshold');if(n)n.textContent='Порог: '+thresholdsFormat.format(percent)+'%';
 const minima=$('#s2 .filter-sensitivity span');
 if(minima)minima.textContent='· Минимум: сумма '+thresholdsFormat.format(minAmount)+', количество '+thresholdsFormat.format(minCount);}
const workspaceToken=()=>window.sharedWorkspace?.state?.workspace_token;
const activePanel=()=>window.referenceDetail?.active;
function restoreOutputFocus(origin){
 if(origin?.isConnected&&!origin.disabled&&(!document.activeElement||document.activeElement===document.body)){
  origin.focus({preventScroll:true});
 }
}
async function saveCsv(anchor,title,s,tab,resultCurrent,write){
 if(csvJob||screen!==tab||!checkContext())return;
 const pane=activePanel(),token=s.workspaceToken??workspaceToken(),mine=generation;
 const current=()=>scope===s&&generation===mine&&screen===tab&&activePanel()===pane&&
  token===workspaceToken()&&matchesContext(displayedContext)&&resultCurrent();
 const hadFocus=document.activeElement===anchor;
 const job={tab,control:new AbortController()};csvJob=job;
 if(tab==='s1'&&pairedCsv)pairedCsv.disabled=true;
 anchor.disabled=true;
 try{
  const destination=await api.chooseCsvPath(title+'-'+s.from+'-'+s.to+'.csv');
  if(!destination||job.control.signal.aborted||!current())return;
  const finish=window.exportHint?.(anchor);
  try{await write(destination,job.control.signal);}finally{finish?.();}
 }catch(error){if(current()&&!job.control.signal.aborted)notify(textError(error));}
 finally{
  if(csvJob===job){
   csvJob=null;
   if(scope===s&&generation===mine)checkContext();
   anchor.disabled=tab==='s1'?!summaryData:!changeData?.total;
   if(tab==='s1'&&pairedCsv){
    pairedCsv.checked=false;
    pairedCsv.disabled=anchor.disabled;
    describeCsv();
   }
   // Focus may return after a revision change. Writing still requires current().
   if(current()||(tab==='s1'&&hadFocus&&screen===tab&&activePanel()===pane&&
       token===workspaceToken()&&!anchor.hidden))restoreOutputFocus(anchor);
  }
 }
}
function exportChanges(anchor){
 const captured=changeRequest,s=scope;
 if(!captured||!changeData?.total)return;
 return saveCsv(anchor,'izmeneniya',s,'s2',()=>captured===changeRequest,
  (path,signal)=>s.data?api.nativeDailyChangesCsv(dailyRequest(s,captured),path,signal):api.referenceChangesCsv(captured,path));
}
function describeCsv(){
 if(!csvExplanation)return;
 csvExplanation.hidden=!summaryData||pairedCsv.parentElement.hidden;
 if(csvExplanation.hidden){csvExplanation.replaceChildren();return;}
 // The CSV footer uses the observed period totals, independent of the table sort.
 const values=summaryData.observed,known=summaryAverage(values),paired=values?.average;
 const both=pairedCsv.checked;
 const row=(label,value,basis)=>{
  const item=el('span',null,'csv-average');
  item.append(el('strong',label+' — '+(Number.isFinite(value)?fmt(value,'average'):'пустая ячейка')),' ',el('span',basis));
  return item;
 };
 const scopeNote=el('span',null,'csv-scope');
 scopeNote.append(el('strong','Только для следующего CSV'),' ',el('span','Сводка не изменится.'));
 const ratio='Известная сумма / всё количество';
 const preview=[scopeNote,' ',row('Среднее в строке «Итого»',both?paired:known,
  both?'По строкам с суммой и количеством':ratio)];
 if(both){
  preview.push(' ',row('Отдельная строка',known,ratio));
  if(Number.isFinite(known)&&Number.isFinite(paired)&&fmt(known)===fmt(paired)){
   scopeNote.append(' ',el('span',known===paired?'Оба значения совпадают.':'После округления значения совпадают.'));
  }
 }
 csvExplanation.replaceChildren(...preview);
}
function exportSummary(){
 const data=summaryData,s=scope,anchor=$('#s1 .data-card button');
 if(!data||data.scope!==s||csvJob)return;
 const organizations=data.csvOrganizations,request=summaryRequest(s);
 // Freeze the preview while the picker is open. saveCsv resets it even on cancel or error.
 const paired=pairedCsv?.checked===true;
 return saveCsv(anchor,paired?'svodka-paired':'svodka',s,'s1',()=>summaryData===data&&data.csvOrganizations===organizations,
  (path,signal)=>{
   if(s.data){
    const query=dailyRequest({...s,organizations},request);
    return paired?api.nativeDailySummaryCsv(query,path,signal,true):api.nativeDailySummaryCsv(query,path,signal);
   }
   return paired?api.referenceSummaryCsv(request,path,true):api.referenceSummaryCsv(request,path);
  });
}
function changeTitle(value=kind){return value==='significant'?'Значимые изменения':value==='all'?'Все изменения':categories[value]||'Изменения';}
function changeLabels(s){
 const note=$('#changesWorkScope');
 if(note){
  note.hidden=!s||(s.allNames!==false&&!s.excludedGroupKeys?.length);
  note.textContent=note.hidden?'':'Здесь учтены все работы выбранных подразделений. Фильтр работ действует в подробной аналитике и в итогах по выборке. Чтобы найти работу в изменениях, используйте поиск над таблицей.';
 }
 const heading=$('#s2 .changes-heading h2'),metric=$('#s2 [data-current-change-metric]');
 if(heading)heading.textContent=changeTitle();
 if(metric){metric.textContent=titles[s?.metric]||'';const context=metric.closest?.('.change-metric-context');if(context)context.hidden=!titles[s?.metric];}
}
function printTable(root,headers,rows,cls){const table=el('table',null,cls);writeTable(table,headers,rows);root.append(table);}
function printContext(root,s,comparable,overview){
 const summary=overview?.summary;
 if(s.dataLabel)root.append(el('p','Данные: '+s.dataLabel+' · Ревизия '+s.revision));
 root.append(el('p','Анализируемый период: '+visibleRange(s)),el('p','Базовый период: '+baseRange(s)),el('p','Область работ: Все работы'),el('p','Выбраны подразделения: '+s.organizations.join(', ')),el('p','Подразделения с полными отчётами: '+comparable.length+' из '+s.organizations.length+(comparable.length?' · '+comparable.join(', '):'')));
 if(comparable.length<s.organizations.length)root.append(el('p',comparisonStatus(comparable.length,s.organizations.length,summary)));
 for(const org of s.organizations){
  const row=overview?.divisions?.find(value=>value.organization===org);
  const hasAllValues=['before','after'].every(side=>completeDivisionSide(row,side)&&
   ['count','amount'].every(metric=>Number.isFinite(row?.[side]?.[metric])));
  if(!hasAllValues)root.append(el('p',org+': '+divisionCoverageText(row)+'.'));
 }
 for(const [label,period]of [['База',overview?.summary?.before],['Анализ',overview?.summary?.after]]){
  if(period)root.append(el('p',label+': пропусков отчётов — '+(Number.isSafeInteger(period.missing)?period.missing:'—')+'.'));
 }
 const history=historicalQuality(overview?.summary?.after);
 if(history)root.append(el('p',history));
 const amountNote=amountComparisonNote(summary);
 if(amountNote)root.append(el('p',amountNote));
 for(const [period,label] of [[summary?.before,'База'],[summary?.after,'Анализ']]){
  const averageNotice=window.analysisSummary.averageNote(period);
  if(averageNotice)root.append(el('p',label+' · '+averageNotice));
 }
 if(summary?.after?.quantity_missing_rows)root.append(el('p','В исходных строках есть суммы без количества.'));
 if(hasReports(summary?.before)||hasReports(summary?.after)){
  root.append(el('h2',canCompare(summary)?'Сравнение по доступным отчётам':'Доступные итоги по периодам'));
  printTable(root,['Показатель','Было','Стало','Изменение','Изменение, %'],['amount','count','average'].map(metric=>[pairedMetricTitle(metric),fmt(observed(summary.before)?.[metric],metric),fmt(observed(summary.after)?.[metric],metric),displayedChange(summary[metric]?.delta,metric).value,pct(summary[metric]?.percent)]),'print-comparison');
 }
 root.append(el('p','Пропуски не считаются нулём. Замечания импорта сами по себе не исключают отчёт. Наличие отчётов не подтверждает полноту источника.'));
}
function printMetrics(root,data){
 root.append(el('h2','Наблюдаемые итоги за анализируемый период'));
 const after=data.result.summary.after,totals=after.available_reports===0?null:observed(after);
 printTable(root,['Показатель','Наблюдаемое значение'],['amount','count','average'].map(metric=>[summaryMetricTitle(metric,totals),metric==='average'?labeledSummaryAverage(totals):overviewValue(totals?.[metric],metric)]),'print-observed');
 const known=summaryAverage(totals);
 if(Number.isFinite(known)&&(Number.isFinite(totals.partial_average_quantity)||!Number.isFinite(totals.average))){
  const summary=data.result.summary,captions=el('p',null,'print-averages');
  captions.append(
   el('span',pairedAverageCaption(totals,observed(summary.before)?.average,summary.average)),
   el('br'),
   el('span',summaryMetricTitle('average',totals)+' — '+fmt(known,'average'))
  );
  root.append(captions);
 }
 const coverage=window.analysisSummary.averageCoverage(totals);
 if(coverage)root.append(el('p',coverage));
}
// Use the same observed rows as the chart. The numeric comparison also
// survives monochrome printing and WebView's disabled background fills.
function printDivisionChart(root,s,data){
 const metric=$('#divisionChart [data-chart-metric]')?.dataset.chartMetric||preferredChartMetric(s);
 const before=new Map(data.result.organization_ranges.before.map(row=>[row.org,row]));
 const value=row=>{
  const observed=row?.available_total??row?.total;
  const n=observed?.[metric];
  const missing=metric==='count'?row?.quantity_missing_rows:row?.amount_missing_rows;
  return Number.isFinite(n)?overviewValue(n,metric)+(!row.complete||missing?' · частично':''):'Нет данных';
 };
 root.append(el('h2','Сравнение подразделений · '+titles[metric]));
 printTable(root,['Подразделение',baseRange(s),visibleRange(s)],data.organizations.map(row=>
  [row.org,value(before.get(row.org)),value(row)]),'print-division-chart');
}
function renderPrintSummary(root,s,data){
 const preset=window.reportPicker?.active;
 root.append(el('h1','Сводка выполненных работ'));
 if(preset)root.append(el('p','Предустановка · '+preset.name));
 printContext(root,s,data.comparable,data.result);
 if(!preset||preset.metrics&&preset.printMetrics)printMetrics(root,data);
 for(const block of preset?.blocks||[{id:'table',visible:true,print:true}]){
  if(!block.visible||!block.print)continue;
  if(block.id==='table'){
   printTable(root,divisionHeaders(s.metric),[...all('#s1 table tbody tr'),...all('#s1 table tfoot tr')].map(row=>[...row.children].map(cell=>cell.textContent)),'print-organizations');
  }else if(block.id==='chart')printDivisionChart(root,s,data);
  else if(block.id==='changes'){
   root.append(el('h2','Изменения по работам · '+(leaderDirection==='up'?'рост':'снижение')));
   for(const line of all('#s1 .leader-list > *')){
    const text=Array.from(line.children,part=>part.textContent).join(' · ')||line.textContent;
    root.append(el('p',text,'print-work-title'));
   }
  }
 }
 if(!$('#selectedWorkSummary').hidden){
  root.append(el('h2',$('#selectedWorkSummaryTitle').textContent));
  const caption=selectionCaption(s,true),status=$('#selectedWorkSummaryStatus').textContent;
  if(caption)root.append(el('p',caption));
  if(selectedSummaryRows)printTable(root,['Показатель','Было','Стало','Изменение'],
   selectedSummaryRows.map(([title,value,base,delta])=>[title,base,value,delta]),'print-comparison');
  if(status)root.append(el('p',status));
 }
}
function startPrintChanges(root,s,data,captured,overview){
 const comparable=data.comparable;
 root.append(el('h1',changeTitle(captured.kind)),el('p','Показатель: '+titles[captured.metric]));
 printContext(root,s,comparable,overview);
 if(comparable.length<s.organizations.length&&data.total)root.append(el('p','Изменения в таблице рассчитываются по доступным отчётам, если данные есть за оба интервала.'));
 root.append(el('p','Фильтр: '+changeTitle(captured.kind)+(captured.search?' · Поиск: '+captured.search:'')+' · Сортировка: '+({delta:'по величине изменения',percent:'по изменению, %',name:'по названию'}[captured.sort]||captured.sort)),el('p','Порог: '+captured.percent+'% · Количество: '+captured.minCount+' · Сумма: '+captured.minAmount));
 const totalLine=el('p'),table=el('table',null,'print-changes');
 let rowCount=0;
 const body=writeTable(table,['Работа','Подразделение','Было','Стало','Изменение','Изменение, %'],[]);
 root.append(totalLine,table);
 return {
  append(batch){
   if(!Array.isArray(batch)||batch.length===0||batch.length>128||rowCount+batch.length>data.total)throw Error('Не удалось подтвердить полноту строк печати. Повторите расчёт.');
   for(const row of batch){
    appendTableRow(body,[workLabel(row.name),row.org,fmt(row.before,s.metric),fmt(row.after,s.metric),displayedChange(row.delta,s.metric).value,pct(row.percent)]);
   }
   rowCount+=batch.length;
  },
  finish(printedSample){
   if(rowCount!==data.total||JSON.stringify(printedSample)!==JSON.stringify(comparable))throw Error('Не удалось подтвердить полноту строк печати. Повторите расчёт.');
   totalLine.textContent='Строк: '+rowCount+' · Все строки по текущим фильтрам.';
   if(!rowCount)root.append(el('p',data.comparable.length?'Нет изменений по текущим фильтрам.':'Нет сопоставимых позиций.'));
  }
 };
}
function attachPrint(root){
 root.id='referencePrintDocument';
 root.append(el('p','Дата подготовки: '+new Date().toLocaleDateString('ru-RU')));
 document.body.append(root);
 document.body.dataset.referencePrint='document';
}
function detachPrint(root){
 if(!root)return;
 root.remove();
 if(!$('#referencePrintDocument'))delete document.body.dataset.referencePrint;
}
function printReady(s,tab,data,captured){
 return usable(s)&&matchesContext(displayedContext)&&data&&(tab==='s1'?data.scope===s&&!selectedSummaryAbort:captured)&&
  $('#'+tab)?.getAttribute('aria-busy')!=='true'&&(s.workspaceToken??workspaceToken())===workspaceToken();
}
// A WebView2 print accelerator can bypass keydown. beforeprint is synchronous:
// never present the visible SQL page as a complete report or start a second print.
let nativePrint=null;
function prepareNativePrint(){
 if(document.body.dataset.referencePrint||$('#referencePrintDocument'))return;
 if(window.unifiedUI?.consumeTablePrint?.()||$('#printReport')?.hidden===false)return;
 const s=scope,tab=screen,data=tab==='s1'?summaryData:changeData,captured=changeRequest;
 const root=el('section');
 if(window.referenceDesktop?.canPrintReport?.()===false||!printReady(s,tab,data,captured)){
  root.append(el('h1','Отчёт ещё не готов'),el('p','Закройте окно печати, откройте нужный отчёт и дождитесь расчёта.'));
 }else if(tab==='s1'){
  renderPrintSummary(root,s,data);
 }else if(data.rows.length!==data.total||summaryData?.scope!==s){
  root.append(el('h1','Для печати нужно загрузить полный отчёт'),
   el('p','Строк по фильтрам: '+data.total+'. Закройте это окно и нажмите «Печать / PDF» в отчёте. Приложение загрузит все строки.'));
 }else{
  const table=startPrintChanges(root,s,data,captured,summaryData.result);
  if(data.rows.length)table.append(data.rows);
  table.finish(data.comparable);
 }
 attachPrint(root);
 nativePrint=root;
}
function finishNativePrint(){
 detachPrint(nativePrint);
 nativePrint=null;
}
let printing=false,printAbort=null;
function printShortcut(button){
 return printScreen(button,true);
}
async function printScreen(anchor,shortcut=false){
 if(printing||nativePrint||anchor.disabled||anchor.hidden)return;
 const origin=shortcut?document.activeElement:anchor;
 const s=scope,mine=generation,tab=screen,data=tab==='s1'?summaryData:changeData,captured=changeRequest,ticket=changesTicket;
 if(!printReady(s,tab,data,captured)){notify('Дождитесь загрузки данных.');return;}
 const token=s.workspaceToken??workspaceToken(),pane=activePanel();
 const current=()=>scope===s&&generation===mine&&screen===tab&&token===workspaceToken()&&matchesContext(displayedContext)&&pane===activePanel()&&
  (tab==='s1'?summaryData===data:changeData===data&&changeRequest===captured&&changesTicket===ticket);
 printing=true;if(tab==='s2')printAbort=new AbortController();anchor.disabled=true;let root;
 try{
  if(shortcut){
   // Finish dispatching the keyboard event before opening a blocking native dialog.
   await new Promise(resolve=>setTimeout(resolve,0));
   if(!current()||!window.referenceDesktop.canPrintReport())return;
  }
  root=el('section');
  if(tab==='s1'){
   renderPrintSummary(root,s,data);
  }else{
   const overview=summaryData?.scope===s?summaryData.result:await window.analysisSummary.compare(api,s,null,false,printAbort.signal);
   if(!current())return;
   const table=startPrintChanges(root,s,data,captured,overview);
   const print=s.data?api.nativeDailyChangesPrint:api.referenceChangesPrint;
   const printedSample=await print(s.data?dailyRequest(s,captured):captured,batch=>{
    if(current())table.append(batch);
   },printAbort.signal);
   if(!current())return;
   table.finish(printedSample);
  }
  if(!current())return;
  attachPrint(root);
  window.print();
 }catch(error){if(current())notify('Не удалось подготовить печать: '+textError(error));}
 finally{
  detachPrint(root);printing=false;printAbort=null;
  anchor.disabled=false;
  if(current())restoreOutputFocus(origin);
 }
}
function init(){if(initialized)return;initialized=true;
 if(window.reportPicker&&compactChart){
  const repaint=()=>{
   if(screen==='s1'&&!scopeBlocked&&summaryData&&summaryData.scope===scope)showDivisionChart(summaryData);
  };
  compactChart.addEventListener('change',repaint);
  const resize=new MutationObserver(repaint);
  resize.observe($('#s1'),{attributes:true,attributeFilter:['data-full-summary']});
  resize.observe($('#refRoot'),{attributes:true,attributeFilter:['data-filter-sidebar']});
 }
 window.addEventListener?.('beforeprint',prepareNativePrint);
 window.addEventListener?.('afterprint',finishNativePrint);
 for(const root of ['#s1','#s2']){const quality=$(root+' .quality-notice button');if(quality){quality.textContent='Проверить отчёты';quality.addEventListener('click',e=>openQuality(e.target));}for(const n of all(root+' button')){if(n.textContent.includes('Печать'))n.addEventListener('click',()=>printScreen(n));}}
 $('#summaryImport')?.addEventListener('click',event=>window.unifiedReports?.openImport?window.unifiedReports.openImport(event.currentTarget):window.referenceDesktop.openPanel('upload',event.target));
 const summaryExport=$('#s1 .data-card button');
 if(summaryExport){
  summaryExport.addEventListener('click',exportSummary);summaryExport.disabled=true;
  const label=el('label');
  label.hidden=true;
  pairedCsv=el('input');pairedCsv.type='checkbox';pairedCsv.id='summaryPairedCsv';
  pairedCsv.checked=false;pairedCsv.disabled=true;
  label.append(pairedCsv,' Добавить второй расчёт среднего');
  csvExplanation=el('p');csvExplanation.id='summaryCsvExplanation';csvExplanation.hidden=true;
  csvExplanation.setAttribute('aria-live','polite');
  csvExplanation.setAttribute('aria-atomic','true');
  for(const control of [summaryExport,pairedCsv])control.setAttribute('aria-describedby',csvExplanation.id);
  pairedCsv.addEventListener('change',()=>{
   describeCsv();
   if(pairedCsv.checked&&!csvExplanation.hidden)csvExplanation.scrollIntoView({block:'nearest',inline:'nearest',behavior:'instant'});
  });
  summaryExport.parentElement.append(label,csvExplanation);
 }
 for(const control of all('#s1 [data-leader-direction]'))control.addEventListener('click',()=>{
  leaderDirection=control.dataset.leaderDirection;summaryLeaders(summaryData?.result,scope?.metric||'amount');
 });
 const open=$('#referenceAllChanges');open?.addEventListener('click',()=>{
  kind='all';page=0;$('#s2 input[placeholder]').value='';
  return window.referenceDesktop.navigate('s2');
 });
 for(const [i,key]of ['up','down','new','gone'].entries())all('#s2 .kpi')[i]?.addEventListener('click',()=>{kind=kind===key?'significant':key;page=0;return refreshChanges();});
 for(const control of all('#s2 [data-change-direction]'))control.addEventListener('click',()=>{
  kind=control.dataset.changeDirection;page=0;return refreshChanges();
 });
 const retry=$('#referenceChangesRetry');
 retry.addEventListener('click',()=>{if(!retry.hidden&&retry.getAttribute('aria-disabled')!=='true')return refreshChanges({retrying:true});});
 $('#s2 input[placeholder]')?.addEventListener('input',()=>{page=0;refreshChanges({debounceSearch:true});});$('#s2 [data-sort]')?.addEventListener('change',()=>{page=0;return refreshChanges();});
 $('#s2 .filter-threshold')?.addEventListener('click',e=>sensitivity(e.target));$('#s2 [data-export-changes]')?.addEventListener('click',e=>exportChanges(e.target));
 for(const n of all('#s2 button'))if(n.textContent==='Как читать результаты?')n.addEventListener('click',()=>{const root=resultDialog('Как читать результаты?',n);root.append(el('p','Сравниваются одинаковые подразделения с пригодными отчётами за оба выбранных интервала. Одна позиция — работа в одном подразделении. Пропуски не считаются нулём. Замечание импорта само по себе не исключает отчёт; проверьте его источник.'),el('p','Карточки категорий фильтруют таблицу. Поиск и сортировка действуют на таблицу; карточки и крупнейшее изменение относятся ко всей сопоставимой выборке. Процент при нулевой базе не рассчитывается.'));});
 changeLabels(null);sensitivityCaption();captions(null);summaryCards(null,{summary:{}},0,0);clearChanges(null,'Выберите периоды и подразделения.');
}
// Retain only the successful result that is still displayed. The amount
// and count leaders are both returned by the same comparison. An explicit
// refresh with unchanged metric is a real read, even at the same revision.
let displayedContext=null,selectedComparison=null,selectedRead=null,changesPending=null,weeklyTicket=0;
function contextFor(value){
 const ui=window.unifiedUI;
 return {snapshot:ui?.snapshot,revision:ui?.revision,generation:ui?.generation,token:workspaceToken(),
  key:JSON.stringify({...value,metric:null})};
}
function matchesContext(context){
 return context&&context.snapshot===window.unifiedUI?.snapshot&&
  context.revision===window.unifiedUI?.revision&&context.generation===window.unifiedUI?.generation&&context.token===workspaceToken();
}
// A replacement can arrive before the owner starts its next refresh.
// Release only the current generation. A late operation must never unlock a newer one.
function checkContext(){
 if(!usable(scope)||matchesContext(displayedContext))return true;
 failScopeChange('Данные изменились. Обновите выборку.');
 return false;
}
function canReuse(value,next){
 return scope&&(!summaryData||summaryData.scope===scope)&&!scopeBlocked&&
  scope.metric!==value.metric&&matchesContext(displayedContext)&&
  displayedContext.key===next.key&&(!value.workspaceToken||value.workspaceToken===next.token);
}
function invalidateScope(value,reuse=false){
 selectedComparison=null;changesPending=null;displayedContext=null;
 printAbort?.abort();changesAbort?.abort();
 csvJob?.control.abort();
 const weekNote=$('#summaryWeeklyReports');if(weekNote&&!reuse){weekNote.hidden=true;weekNote.replaceChildren();}
 if(!reuse){weeklyTicket++;selectedSummaryAbort?.abort();selectedSummaryAbort=null;selectedRead=null;}
 selectedSummaryRows=null;
 $('#selectedWorkSummary').hidden=true;
 $('#selectedWorkSummary').setAttribute('aria-busy','false');
 $('#selectedWorkSummaryScope').textContent=$('#selectedWorkSummaryStatus').textContent='';
 $('#selectedWorkSummaryMetrics').replaceChildren();
 if(modalHeading?.isConnected&&document.getElementById('sheet')?.open)document.getElementById('sheet').close();
 modalHeading=null;generation++;changesTicket++;modalTicket++;clearTimeout(searchTimer);
 scope=value?{...value,organizations:value.organizations.slice()}:null;summaryData=null;changeData=null;changeRequest=null;page=0;
 const summaryCsv=$('#s1 .data-card button'),changesCsv=$('#s2 [data-export-changes]');
 for(const button of [summaryCsv,changesCsv])button.disabled=true;
 const showOutputs=Boolean(usable(scope));
 summaryCsv.hidden=!showOutputs||!visibleBlock('table');
 if(pairedCsv){
  pairedCsv.checked=false;pairedCsv.disabled=true;
  pairedCsv.parentElement.hidden=summaryCsv.hidden;
  describeCsv();
 }
 if(changesCsv.parentElement?.matches?.('.table-footer > div'))changesCsv.parentElement.hidden=!showOutputs;
 for(const print of all('[data-print-report]')){
  print.hidden=!showOutputs;
  print.setAttribute('aria-keyshortcuts','Control+P');
 }
}
function clearSummary(s,loading){
 clearDivisionChart();
 const empty=$('#summaryEmpty');if(empty)empty.hidden=true;
 shownSummaryRevision=null;captions(s,['#s1']);summaryCards(null,loading?null:{summary:{}},0,0);
 $('#s1 .quality-notice').hidden=true;writeTable($('#s1 table'),divisionHeaders(s?.metric||'amount'),[]);summaryLeaders(null,s?.metric||'amount');
}
function beginScopeChange(revision,forceClear=false){
 invalidateScope(null);scopeBlocked=true;
 if(forceClear||shownSummaryRevision===null||shownSummaryRevision!==revision)clearSummary(null,true);
 if(forceClear||shownChangesRevision===null||shownChangesRevision!==revision){captions(null,['#s2']);clearChanges(null,'');}
 setBusy('#s1',true);setBusy('#s2',true);
}
function failScopeChange(message){
 invalidateScope(null);scopeBlocked=true;
 clearSummary(null,false);captions(null,['#s2']);clearChanges(null,message);
 $('#s1 .quality-notice').hidden=false;$('#s1 .quality-notice span').textContent=message;
 setBusy('#s1',false);setBusy('#s2',false);
}
function refresh(value){
 const next=value?contextFor(value):null;
 const reuse=value&&canReuse(value,next);
 const ready=reuse?summaryData:null,selected=reuse?selectedComparison:null;
 scopeBlocked=false;invalidateScope(value,reuse);
 displayedContext=next;
 const available=usable(scope);
 if(!available||shownSummaryRevision!==scope.revision)clearSummary(available?scope:null,available);
 if(!available||shownChangesRevision!==scope.revision){
  captions(available?scope:null,['#s2']);clearChanges(available?scope:null,available?'':'Выберите периоды и подразделения.');
 }
 const empty=$('#summaryEmpty'),snapshot=window.unifiedUI?.snapshot;
 const emptyDatabase=Boolean(snapshot&&snapshot.reports===0&&(!scope||snapshot.revision===scope.revision));
 if(empty)empty.hidden=!emptyDatabase;
 setBusy('#s1',available&&!emptyDatabase);setBusy('#s2',available&&screen==='s2');
 if(!available)return Promise.resolve();
 const tasks=emptyDatabase?[]:[refreshSummary(scope,generation,ready),refreshSelectedSummary(scope,generation,selected)];if(screen==='s2')tasks.push(refreshChanges());return Promise.all(tasks);
}
function setScreen(id){
 const returning=screen==='s2'&&id==='s1';
 if(screen!==id){
  printAbort?.abort();
  csvJob?.control.abort();
  if(screen==='s2'){
   changesAbort?.abort();changesTicket++;clearTimeout(searchTimer);
   if(!scopeBlocked)setBusy('#s2',false);
  }
 }
 screen=id==='s2'?'s2':'s1';$('#s1').hidden=screen!=='s1';$('#s2').hidden=screen!=='s2';
 if(!checkContext())return Promise.resolve();
 if(returning&&!scopeBlocked&&summaryData&&summaryData.scope===scope)showDivisionChart(summaryData);
 if(screen!=='s2'){$('#referenceChangesStatus').textContent='';return Promise.resolve();}
 if(usable(scope)&&matchesContext(displayedContext)){
  const key=JSON.stringify(request(scope));
  if(changeData&&changeRequest&&JSON.stringify(changeRequest)===key)return Promise.resolve();
  if(changesPending?.scope===scope&&changesPending.key===key&&!changesPending.control.signal.aborted)return changesPending.promise;
 }
 return refreshChanges();
}
function setDivisionSort(key,ascending){
 orgSort=key;orgAscending=ascending;leaderDirection='up';
}
function resetSelection(){kind='significant';page=0;percent=30;minCount=5;minAmount=1000;clearTimeout(searchTimer);$('#s2 input[placeholder]').value='';$('#s2 [data-sort]').value='delta';sensitivityCaption();}
window.referenceResults=Object.freeze({init,refresh,setScreen,setDivisionSort,get divisionSort(){return {sort:orgSort,ascending:orgAscending};},resetSelection,beginScopeChange,failScopeChange,printShortcut,
 get chartMetric(){
  const metric=$('#divisionChart [data-chart-metric]')?.dataset.chartMetric;
  if(metric&&metric!==scope?.metric)return metric;
  return window.reportPicker?.active?.chartMetric==='auto'?'auto':metric||window.reportPicker?.active?.chartMetric||'auto';
 },
 get hasSelectionChanges(){
  return kind!=='significant'||page!==0||percent!==30||minCount!==5||minAmount!==1000||
   Boolean($('#s2 input[placeholder]')?.value)||($('#s2 [data-sort]')?.value||'delta')!=='delta';
 }
});
})();
