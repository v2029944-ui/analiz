// Extend the shared period helpers for partial intervals and calendar years.
(function(){
 const original={periodEnd,periodTitle,periodScale,periodUnit,plotPeriodLabel,displayPeriod,shiftPeriod};
 periodEnd=(start,type)=>type==='year'?start.slice(0,4)+'-12-31':original.periodEnd(start,type);
 periodTitle=type=>type==='year'?'Год':original.periodTitle(type);
 periodScale=type=>type==='year'?'годы':original.periodScale(type);
 periodUnit=(type,count)=>type==='year'?ruPlural(count,'год','года','лет'):original.periodUnit(type,count);
 function partialLabel(period,compact){
   const label=day=>compact?displayDay(day).slice(0,5):displayDay(day);
   return label(period.actualStart)+(period.end===period.actualStart?'':(compact?'–':' — ')+label(period.end));
 }
 plotPeriodLabel=period=>period.partial?partialLabel(period,true):period.type==='year'?period.start.slice(0,4):original.plotPeriodLabel(period);
 displayPeriod=period=>period.partial?partialLabel(period,false):period.type==='year'?period.start.slice(0,4):original.displayPeriod(period);
 shiftPeriod=(type,start,steps)=>type==='year'?String(Number(start.slice(0,4))+steps).padStart(4,'0')+'-01-01':original.shiftPeriod(type,start,steps);
})();

notice=(message,error)=>window.showDesktopNotice(message,error);

window.unifiedOriginal=Object.freeze({state,$,el:elem,notice,fmt:formatMetric,fmtNumber,averageQuantityReason,chartNiceScale,chartTickLabel,drawChart:(periods,orgs,metric,root,options)=>drawChart(periods,orgs,metric,root,{...options,missingWorkAsZero:false}),drawDepartments:drawDepartmentMultiChart,makeTable,tableCsvButton,metricUnit,visibleWorkColors,visibleDepartmentColors,initTheme,initChartTooltip,redrawCharts,renderMultiFilter,periodEnd,shiftPeriod,displayDay,displayPeriod,metricTitle,departmentChartTitle,chartRenders});
