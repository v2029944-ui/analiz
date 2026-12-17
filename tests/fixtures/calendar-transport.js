// Independent browser fixture for the Rust calendar IPC. These reference
// calculations retain the previous desktop behavior for UI regression tests.
(function(){
'use strict';
const date=value=>new Date(value+'T00:00:00Z');
const iso=d=>d.getUTCFullYear()<1||d.getUTCFullYear()>9999?null:d.toISOString().slice(0,10);
const dayMs=86400000;
const shiftDays=(value,n)=>value&&iso(new Date(+date(value)+n*dayMs));
const duration=(start,end)=>1+Math.round((date(end)-date(start))/dayMs);
const endOf=(stamp,step)=>{
 if(step==='week')return shiftDays(stamp,6);
 if(step!=='month'&&step!=='year')return stamp;
 const d=date(stamp);
 if(step==='month')d.setUTCMonth(d.getUTCMonth()+1,0);
 else d.setUTCMonth(11,31);
 return iso(d);
};
function fullGrid(range,source,step){
 const {from,to}=range;
 if(!from||!to||iso(date(from))!==from||iso(date(to))!==to||from>to||
    duration(from,to)>3661){
  throw Error('Укажите корректные границы двух интервалов (до десяти лет).');
 }
 const calendar=source==='daily';
 const dayOfWeek=date(from).getUTCDay();
 let start=calendar&&step==='week'?shiftDays(from,-((dayOfWeek+6)%7)):
  calendar&&step==='month'?from.slice(0,7)+'-01':from;
 if(!calendar&&(step==='week'&&(duration(from,to)-1)%7!==0||
    step==='month'&&(!from.endsWith('-01')||!to.endsWith('-01')))){
  throw Error('Границы импортированного интервала должны соответствовать одному типу отчёта.');
 }
 const points=[];
 while(start&&start<=to){
  const calendarEnd=endOf(start,step);
  if(!calendarEnd)throw Error('Интервал выходит за границы календаря.');
  const actualStart=calendar&&from>start?from:start;
  const end=calendar&&to<calendarEnd?to:calendarEnd;
  points.push({start,actualStart,end,days:duration(actualStart,end),
   partial:actualStart!==start||end!==calendarEnd});
  start=shiftDays(calendarEnd,1);
 }
 return points;
}
async function nativeDynamicsGrid({source,step,before,after}){
 const a=fullGrid(before,source,step),b=fullGrid(after,source,step);
 const sum=points=>points.reduce((n,p)=>n+p.days,0);
 return {before:a,after:b,beforeDays:sum(a),afterDays:sum(b),chunkSize:source==='daily'&&step==='day'?366:120};
}
async function nativeFilterPeriods({kind,rule,custom,customEnd,current:{from,to},bounds}){
 const C={day:shiftDays,dateOf:date,valid:s=>s&&iso(date(s))===s,dateAt(y,m,d=1){
  const value=new Date(0);value.setUTCFullYear(y,m,d);return iso(value);
 },period(value,unit){
  const start=unit==='month'?value.slice(0,7)+'-01':unit==='year'?value.slice(0,4)+'-01-01':
   unit==='week'?shiftDays(value,-((date(value).getUTCDay()+6)%7)):value;
  return [start,start&&endOf(start,unit)];
 }};
 const size=duration;
 function previousYear(value){
 const d=C.dateOf(value),y=d.getUTCFullYear()-1,m=d.getUTCMonth();
 return C.dateAt(y,m,Math.min(d.getUTCDate(),C.dateOf(C.dateAt(y,m+1,0)).getUTCDate()));
}
function filterPeriod(value,unit=kind){return C.period(value,unit);}
 function baseRange(){
 const n=size(from,to);
 if(rule==='units'){
  if(!custom){const previous=adjacent(-1);return [previous?.from,previous?.to];}
  if(kind==='month'||kind==='year'){
   const end=(Number(to.slice(0,4))-Number(from.slice(0,4)))*12+Number(to.slice(5,7))-Number(from.slice(5,7));
   return [custom,C.dateAt(Number(custom.slice(0,4)),Number(custom.slice(5,7))+end,0)];
  }
  return [custom,C.day(custom,n-1)];
 }
 if(rule==='custom'&&custom&&customEnd)return [custom,customEnd];
 if(rule==='year'){
  const end=previousYear(to);
  return [previousYear(from),kind==='month'?C.period(end,'month')[1]:end];
 }
 if(rule==='prevWeek'||rule==='prevMonth'){
  const unit=rule==='prevWeek'?'week':'month';
  return filterPeriod(C.day(filterPeriod(from,unit)[0],-1),unit);
 }
 const lo=rule==='custom'?custom:C.day(from,-n);
 return [lo,C.day(lo,n-1)];
}
 const [a,b]=baseRange(),days=size(from,to),baseDays=size(a,b);
 if(!C.valid(a)||!C.valid(b)||a>b)throw Error('Период за пределами поддерживаемого календаря.');
 if(days>3661||baseDays>3661)throw Error('Диапазон анализа не должен превышать десяти лет.');
 const months=(Number(to.slice(0,4))-Number(from.slice(0,4)))*12+Number(to.slice(5,7))-Number(from.slice(5,7))+1;
 function adjacent(direction){
  let lo,hi;
 if(kind==='month'||kind==='year'){
  const a=C.dateOf(from),b=C.dateOf(to);
  const delta=direction*((b.getUTCFullYear()-a.getUTCFullYear())*12+b.getUTCMonth()-a.getUTCMonth()+1);
  lo=C.dateAt(a.getUTCFullYear(),a.getUTCMonth()+delta);hi=C.dateAt(b.getUTCFullYear(),b.getUTCMonth()+delta);
 }else{const delta=direction*size(from,to);lo=C.day(from,delta);hi=C.day(to,delta);}
  if(!lo||!hi)return null;
  const start=filterPeriod(lo)[0],end=filterPeriod(hi)[1];
  if(bounds&&(start<filterPeriod(bounds.from)[0]||end>filterPeriod(bounds.to)[1]))return null;
  return {from:start,to:end};
 }
 return {base:{from:a,to:b},days,baseDays,months,previous:adjacent(-1),next:adjacent(1)};
}
// Fill the test transport from the source rows used in the existing fixtures.
function metrics(row,orgs=1){
 if(!row||row.metric_status)return row;
 const expected=(row.periods??1)*orgs;
 const missing=row.available_reports===0||row.missing>=expected;
 const observed=row.available_total??row.total;
 const status=key=>missing?'missing':!Number.isFinite(observed?.[key])?'unknown':
  row.complete===false||row.missing>0||row.total?.[key]===null||
  key==='average'&&observed?.partial_average_quantity!=null?'partial':'complete';
 return {...row,metric_status:{count:status('count'),amount:status('amount'),average:status('average')}};
}
function seriesPoint(row,type,grouping,orgs=1,from,to){
 if(!row?.start||row.interval)return row;
 const start=row.start.length===7?row.start+'-01':row.start;
 const unit=grouping&&grouping!=='period'?grouping:type;
 const stop=endOf(start,unit);
 const actualStart=row.first_start||(type==='day'&&from>start?from:start);
 const end=row.last_start?endOf(row.last_start,type):type==='day'&&to<stop?to:stop;
 const interval={start,actualStart,end,days:duration(actualStart,end),partial:actualStart!==start||end!==stop};
 return {...metrics(row,orgs),interval};
}
function coverageFixture(methods){
 const read=methods.nativeQualityMatrixPage;
 methods.nativeQualityMatrixPage=async(rev,kind,from,to,orgs,data,index=0)=>{
  const page_size=kind==='day'?31:12;
  const all=fullGrid({from,to},'imported',kind);
  const page=all.slice(index*page_size,(index+1)*page_size);
  const result=await read(rev,kind,page[0].start,page.at(-1).start,orgs,...(data?[data]:[]));
  return {page_index:index,page_size,total_periods:all.length,...result};
 };
}
async function nativePeriodSpan({source,displayType:kind,range:{from,to},base}){
 const daily=source==='daily',last=value=>daily?value:endOf(value,kind);
 const whole=kind==='week'?date(from).getUTCDay()===1&&date(to).getUTCDay()===0:
  kind==='month'?from.endsWith('-01')&&endOf(to,kind)===to:
  kind==='year'?from.endsWith('-01-01')&&to.endsWith('-12-31'):true;
 return {days:duration(from,last(to)),baseDays:base?duration(base.from,last(base.to)):null,
  historyGrouping:daily?(whole?kind:'day'):null,changeMethod:to<=endOf(from,kind)?'previous':'range'};
}
const api={nativePeriodSpan,nativeFilterPeriods,nativeDynamicsGrid,metrics,seriesPoint,coverageFixture};
if(typeof module!=='undefined')module.exports=api;
else window.calendarFixture=api;
})();
