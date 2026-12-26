/* Shared presentation and in-flight reads for the shell and the detailed overview. */
(function () {
  'use strict';
  const titles = Object.freeze({amount:'Сумма', count:'Количество', average:'Сумма / количество'});
  let current = null;
  function periodSpan(api,{source,displayType,from,to},base){
    return api.nativePeriodSpan({source,displayType,range:{from,to},...(base?{base:{from:base.from,to:base.to}}:{})});
  }
  function dailyPair({revision,data,organizations,from,to,baseFrom=from,baseTo=to}){
    return {revision,data,organizations,base:{from:baseFrom,to:baseTo},current:{from,to}};
  }
  function compare(api,scope,selectedNames,includeWorkLeaders,signal){
    const {revision,type,data,from,to,baseFrom,baseTo,organizations}=scope;
    if(data)return api.nativeDailyAnalysisCompare({request:dailyPair(scope),selectedNames,includeWorkLeaders},signal);
    return api.nativeAnalysisCompare(revision,type,baseFrom,baseTo,from,to,organizations,null,selectedNames,includeWorkLeaders,signal);
  }
  async function dailyTrend(api,{revision,data,organizations,from,to},grouping,target,selectedNames,signal){
    const result=await api.nativeDailyAnalysisTrends({
      request:{revision,data,organizations,range:{from,to},grouping,target},selectedNames
    },signal);
    if(result?.kind!==target.kind)throw Error('SQLite вернул несовместимый вид динамики.');
    return target.kind==='total'?result.timeline:result.timelines;
  }
  function dailyWindow(api,scope,{selectedNames,organization=null,pageIndex=0,limit=50},signal){
    return api.nativeDailyAnalysisCompareWindow({request:dailyPair(scope),selectedNames,organization,pageIndex,limit},signal);
  }
  async function organizationRanges(api,scope,selectedNames,signal){
    const result=await compare(api,scope,selectedNames,false,signal);
    const ranges=result.organization_ranges;
    if(!Array.isArray(ranges?.before)||!Array.isArray(ranges?.after))
      throw Error('SQLite не вернул итоги по выбранным подразделениям.');
    return ranges;
  }
  function outputContext(scope){
    return [
      ['Данные',scope.dataLabel??'Общий итог'],
      ['Ревизия',String(scope.revision)],
      ['Подразделения',scope.organizations.join(', ')]
    ];
  }
  function tableOutput(scope,options,current,metadata=[]){
    if(!scope.data)return options;
    if(!current)return scope.data.source_id?{...options,csvContext:{unavailable:true}}:options;
    const workspace = scope.workspaceToken ?? window.sharedWorkspace?.state?.workspace_token;
    return {...options,csvContext:{
      ...(options.csvContext?.visible&&options.csvContext?.export?options.csvContext:{}),
      pageCurrent:()=>current()&&workspace===window.sharedWorkspace?.state?.workspace_token,
      metadata:[...outputContext(scope),...metadata]
    }};
  }
  function read(api, scope, includeWorkLeaders=false) {
    const {revision,type,source,displayType,from,to,baseFrom,baseTo,organizations} = scope;
    // Both summaries query all works, so group changes can reuse an in-flight read.
    const key = JSON.stringify([scope.workspaceToken??window.sharedWorkspace?.state?.workspace_token, revision, scope.presetTicket, scope.data, source, type, displayType,
      from, to, baseFrom, baseTo, organizations]);
    const snapshot=window.unifiedUI?.snapshot, generation=window.unifiedUI?.generation;
    const same=current?.key===key&&current.api===api&&current.snapshot===snapshot&&current.generation===generation;
    if (same && (!includeWorkLeaders || current.includeWorkLeaders)) return current.result;
    if (!same) {
      current?.control.abort();
      current = {key, api, snapshot, generation, control:new AbortController(), pending:0};
    }
    const read = current, signal = read.control.signal;
    read.pending++;
    const result = compare(api,scope,null,includeWorkLeaders,signal)
      .then(result=>[result,result.organization_ranges.after])
      .finally(() => { if (--read.pending === 0 && current === read) current = null; });
    read.result = result;
    read.includeWorkLeaders = includeWorkLeaders;
    return result;
  }
  function displayedChange(delta,metric,format){
   if(!Number.isFinite(delta))return {value:'—',label:'—',direction:'neutral'};
   const value=format(Math.abs(delta),metric);
   if(Math.abs(delta)<1e-9)return {value,label:'Без изменений',direction:'neutral'};
   if(!/[1-9]/.test(value))return {value,label:'≈ без изменений',direction:'neutral'};
   const signed=(delta>0?'+':'−')+value;
   return {value:signed,label:(delta>0?'▲ ':'▼ ')+signed,direction:delta>0?'up':'down'};
  }
  function workLabel(name) { const text = String(name).trimEnd(); return text.replace(/,$/, '').trimEnd() || text; }
  function itemLabel(row, exactName=false) {
    return (exactName ? row.name : workLabel(row.name)) + (row.kind === 'group' ? ' (группа)' : '');
  }
  function topLevelWorkRows(rows) {
    const keys = new Set(rows.map(row => row.key));
    return rows.filter(row => !row.ancestor_keys?.some(key => keys.has(key)));
  }
  function workSelectionText({selected,total}) {
    const works = total % 10 === 1 && total % 100 !== 11 ? 'работы' : 'работ';
    return 'Выбрано ' + selected + ' из ' + total + ' ' + works;
  }
  function workSelection(scope) {
    if (scope.excludedGroupKeys?.length) return {excludeGroups:[...scope.excludedGroupKeys]};
    return scope.allNames ? [] : [...(scope.selectedNames || [])];
  }
  function timelinePeriods(points,granularity,scope) {
    const type=granularity==='period'?scope.displayType:granularity;
    return points.map(({interval})=>{
      if(!interval?.start||!interval.actualStart||!interval.end)throw Error('Не получены границы точки графика.');
      return {...interval,type};
    });
  }
  function observed(item) {
    return item?.available_total ?? item?.total ?? null;
  }
  function hasReports(item) {
    return item?.complete === true || item?.available_reports > 0;
  }
  function sameDataContext(previous, next) {
    return Boolean(previous && next && previous.revision === next.revision &&
      previous.workspaceToken === next.workspaceToken && previous.source === next.source &&
      (previous.data?.source_id ?? null) === (next.data?.source_id ?? null));
  }
  function summaryAverage(values) {
    return values?.summary_average ?? (values?.partial_average_quantity==null ? values?.average??null : null);
  }
  function incomplete(item) {
    return item?.complete === false || item?.quantity_missing_rows === true || item?.missing > 0 || (Number.isFinite(observed(item)?.count) && item?.total?.amount == null);
  }
  function averageCoverage(total) {
    const paired=total?.partial_average_quantity,known=total?.count;
    if(!Number.isFinite(paired)||!Number.isFinite(known)||paired<=0||known<=0)return '';
    const format=new Intl.NumberFormat('ru-RU',{maximumFractionDigits:8});
    return 'Количество в сопоставимых строках: '+format.format(paired)+' из '+format.format(known)+'.';
  }
  function averageNote(period) {
    const total = observed(period);
    if (Number.isFinite(total?.partial_average_quantity)) {
      const quantity = new Intl.NumberFormat('ru-RU', {maximumFractionDigits: 8}).format(total.partial_average_quantity);
      const coverage = Number.isSafeInteger(period?.priced_rows) && Number.isSafeInteger(period?.report_rows)
        ? ' Покрытие суммы: ' + period.priced_rows + ' из ' + period.report_rows + ' строк.'
        : '';
      return (period?.quantity_missing_rows?'Частичное среднее рассчитано по строкам с указанными суммой и количеством. Количество в расчёте: ':'Частичное среднее рассчитано по строкам с указанной суммой. Количество в расчёте: ') + quantity + '.' + coverage;
    }
    if (period?.amount_missing_rows && Number.isFinite(total?.count)) {
      return 'Для частичного среднего нужны строки с указанной суммой и положительным суммарным количеством.';
    }
    return '';
  }
  window.analysisSummary = Object.freeze({titles,read,compare,periodSpan,dailyPair,dailyTrend,dailyWindow,organizationRanges,outputContext,tableOutput,
    timelinePeriods,displayedChange,workLabel,itemLabel,topLevelWorkRows,workSelectionText,workSelection,observed,hasReports,sameDataContext,summaryAverage,incomplete,averageNote,averageCoverage});
})();
