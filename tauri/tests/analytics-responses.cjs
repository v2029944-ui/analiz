'use strict';
// Populate the native reply fields for small UI fixtures. Explicit SQL replies
// (including null for an incomparable measure) always take precedence.
const values = row => row?.available_total ?? row?.total ?? {};
function measure(base, current) {
  if (![base,current].every(Number.isFinite)) return null;
  const delta = current-base;
  return {base,current,delta,percent:base===0?null:delta/Math.abs(base)*100};
}

function comparisonReply(result) {
  const summary = result?.summary;
  if (!summary?.before || !summary.after) return result;
  const base = values(summary.before), current = values(summary.after);
  const ratio = row => row.count>0 && Number.isFinite(row.amount) ? row.amount/row.count : null;
  const enrich = side => ({...side,available_total:{summary_average:ratio(values(side)),...values(side)}});
  return {...result,summary:{
    count:measure(base.count,current.count), amount:measure(base.amount,current.amount),
    average:measure(base.average,current.average), summary_average:measure(ratio(base),ratio(current)),
    ...summary,before:enrich(summary.before),after:enrich(summary.after),
  }};
}

function departmentRows(rows, baseOrg) {
  const total = rows.reduce((sum,row)=>sum+(values(row).amount??0),0);
  const base = values(rows.find(row=>row.org===baseOrg));
  return rows.map(row=>{
    const current = values(row);
    const differences = Object.fromEntries(['amount','count','average'].map(metric=>{
      const change = measure(base[metric],current[metric]);
      return [metric,[change?.delta??null,change?.percent??null]];
    }));
    return {differences,amount_share:total>0&&current.amount!=null?current.amount/total*100:null,...row};
  });
}

// Keep the existing per-date sample declarations and package them into the
// combined dashboard response. The application sees only one native call.
async function dashboardFixture(methods, invoke, args) {
  const result = await invoke(...args);
  if (!result || result.organization_ranges) return result;
  const [revision,kind,lo,hi,from,to,orgs,name,selection,,signal] = args;
  const rows = (a,b) => methods.nativeAnalysisOrganizations?.(revision,kind,a,b,orgs,name,selection,signal) ?? [];
  return {...result,organization_ranges:{before:await rows(lo,hi),after:await rows(from,to)}};
}

function timelineFixtures(methods) {
  const {seriesPoint}=require('../../tests/fixtures/calendar-transport.js');
  for(const name of ['nativeWorkTimeline','nativeWorkTimelines','nativeAnalysisTimeline','nativeOrganizationTrends']){
    const original=methods[name];
    if(!original)continue;
    methods[name]=async(...args)=>{
      const result=await original(...args);
      const [,type,from,to,orgs]=args;
      const enrich=(series,unit=series?.granularity,n=orgs.length)=>series?.points?
        {...series,points:series.points.map(p=>seriesPoint(p,type,unit,n,from,to))}:series;
      if(Array.isArray(result))return result.map(s=>enrich(s));
      if(result?.series)return {...result,series:result.series.map(s=>enrich(s,result.granularity,1))};
      return enrich(result);
    };
  }
}

function comparisonFixtures(methods) {
  timelineFixtures(methods);
  for(const name of ['nativeAnalysisCompare','nativeDailyAnalysisCompare']){
    const invoke = methods[name];
    if(invoke) methods[name] = async (...args)=>comparisonReply(name==='nativeAnalysisCompare'
      ?await dashboardFixture(methods,invoke,args):await invoke(...args));
  }
}

module.exports = {timelineFixtures,comparisonFixtures,departmentRows,dashboardFixture};
