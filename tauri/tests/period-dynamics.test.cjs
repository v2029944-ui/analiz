'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const path = require('node:path');
const sources = ['native-period-selection', 'analysis-summary', 'period-dynamics'];
const copy = value => JSON.parse(JSON.stringify(value));
const orgs = ['Север','Юг','Запад'];
const items = [
 {key:'work:a',name:'Альфа',kind:'work'},
 {key:'group:g',name:'Группа',kind:'group'},
 {key:'group:child',name:'Подгруппа',kind:'group',ancestor_keys:['group:g']},
 {key:'work:b',name:'Бета',kind:'work'},
 {key:'work:c',name:'Гамма',kind:'work'}
];

function fixture(api = {}) {
 const {metrics,nativeDynamicsGrid}=require('../../tests/fixtures/calendar-transport.js');
 api.nativeDynamicsGrid??=nativeDynamicsGrid;
 require('./analytics-responses.cjs').timelineFixtures(api);
 const compare=api.nativeAnalysisCompare;
 if(compare)api.nativeAnalysisCompare=async(...args)=>{
  const result=await compare(...args);
  for(const side of ['before','after']){
   if(result.summary)result.summary[side]=metrics(result.summary[side],orgs.length);
   if(result.organization_ranges)result.organization_ranges[side]=result.organization_ranges[side].map(row=>metrics(row));
  }
  return result;
 };
 const periodEnd = (start, step) => {
  const d = new Date(start+'T00:00:00Z');
  if (step === 'week') d.setUTCDate(d.getUTCDate()+6);
  if (step === 'month') d.setUTCMonth(d.getUTCMonth()+1,0);
  return d.toISOString().slice(0,10);
 };
 const window = {
  unifiedOriginal:{periodEnd,itemLabel:({name})=>name},
  unifiedUI:{api,request:({from,to,selectedNames,selectedKeys})=>({from,to,selectedNames,selectedKeys})},
  sharedWorkspace:{state:{workspace_token:'personal-fixture'}}
 };
 const context = vm.createContext({window});
 for(const name of sources)vm.runInContext(fs.readFileSync(path.join(__dirname,'..',name+'.js'),'utf8'),context);
 return window.periodDynamics;
}
function scope(rows=[items[0]],extra={}) {
 return {source:'daily',type:'day',displayType:'day',revision:7,organizations:orgs,
  allNames:false,nameRows:rows,selectedNames:rows.map(row=>row.name),selectedKeys:rows.map(row=>row.key),...extra};
}
function pair(bFrom,bTo,aFrom,aTo) {
 return {before:{from:bFrom,to:bTo},after:{from:aFrom,to:aTo}};
}
function capture(feature,ranges,fields={},selected=scope()){
 return feature.capture(selected,ranges,{kind:'works',step:'day',metric:'amount',composition:'selected',...fields});
}
const defaultRanges=pair('2024-01-01','2024-01-04','2024-02-01','2024-02-05');
const values=(amount,count=2,average=amount===null?null:amount/count)=>({amount,count,average});
const bucket=(start,{amount=12,count=2,missing=0,periods=1,available=values(amount,count),end=start,label=start}={})=>({
 start:label,first_start:start,last_start:end,missing,periods,total:values(amount,count),available_total:available
});
function workApi(lookup,amounts=[]) {
 const calls=[];
 const api={
  async nativeWorkTimelines(revision,type,from,to,organizations,keys,grouping,selection,signal){
   calls.push({revision,type,from,to,organizations,keys,grouping,selection,signal});
   return keys.map(key=>({key,granularity:grouping==='day'||!grouping?'period':grouping,points:lookup(from,to,key)}));
  },
  async nativeAnalysisCompare(){
   const summary=(amount,missing)=>({available_reports:8,complete:!missing,missing,total:values(amount),available_total:values(amount)});
   return {summary:{before:summary(-24,1),after:summary(33,0),amount:{delta:57,percent:237.5}}};
  },
  async unifiedComparisonWindow({selectedKeys}){
   return {rows:selectedKeys.map((key,i)=>({key,observed_before:values(amounts[i]??-8),observed_after:values(11),
    amount:{delta:19,percent:237.5},average:{delta:null,percent:null}}))};
  }
 };
 return {api,calls};
}

test('dynamics identifies which shared selection to edit before requesting the calendar',async()=>{
 let calls=0;
 const feature=fixture({nativeDynamicsGrid(){calls++;throw Error('Unexpected grid read');}});
 const byOrg={kind:'organizations',composition:'selected'};
 for(const [s,settings,field,reason,action] of [
  [scope([],{allNames:true}),{},'works',/выбраны все работы/,/хотя бы одну работу или группу.*две линии/],
  [scope([]),{},'works',/Не выбрано ни одной работы/,/отметьте хотя бы одну работу или группу/],
  [scope([],{allNames:true}),byOrg,'works',/выбраны все работы/,/по отмеченным работам/],
  [scope([],{allNames:true,excludedGroupKeys:['group:g']}),{},'works',/исключения/,/хотя бы одну работу или группу/],
  [scope(undefined,{organizations:[]}),{},'orgs',/подразделения/,/хотя бы одно подразделение.*Применить/],
  [scope(undefined,{nameRows:[]}),{},'works',/больше нет в списке/,/заново отметьте/],
  [scope([items[0],{...items[1],name:items[0].name}]),{},'works',/совпадают названия/,/по одной позиции/]
 ]){
  await assert.rejects(capture(feature,defaultRanges,settings,s),error=>{
   assert.equal(error.field,field);
   assert.match(error.message,reason);assert.match(error.steps,action);
   return true;
  });
 }
 assert.equal(calls,0);
});

test('organization lines accept all works or exclusions without changing the applied filter',async()=>{
 const feature=fixture(),s=scope([],{allNames:true,excludedGroupKeys:['group:g']});
 const before=copy(s);
 const selected=await capture(feature,defaultRanges,{kind:'organizations',composition:'selected'},s);
 assert.deepEqual(copy(selected.selection),{excludeGroups:['group:g']});
 const all=await capture(feature,defaultRanges,{kind:'organizations',composition:'all'},s);
 assert.deepEqual(copy(all.selection),[]);
 assert.deepEqual(copy(all.objects.map(o=>o.key)),orgs);
 assert.deepEqual(copy(s),before);
});

test('independent pairs keep missing first and middle dates, observed zero and position outside the shorter side',async()=>{
 const after=[1,2,3,4,5].map(day=>bucket('2024-02-0'+day,{amount:day*11}));
 const {api,calls}=workApi(from=>from==='2024-01-01'?[
  bucket('2024-01-01',{amount:null,missing:3,available:values(null,null)}),
  bucket('2024-01-02',{amount:0,count:0,available:values(0,0,null)}),
  bucket('2024-01-03',{amount:null,missing:3,available:values(null,null)}),
  bucket('2024-01-04',{amount:null,missing:1,available:{...values(6,5,3),partial_average_quantity:2}})
 ]:after);
 const feature=fixture(api),model=await feature.load(await capture(feature,defaultRanges),new AbortController().signal);
 assert.deepEqual(calls.map(call=>call.from),['2024-01-01','2024-02-01']);
 assert.deepEqual(copy(model.points.map(p=>[p.label,p.objects[0].before.value,p.objects[0].before.status,p.objects[0].after.value])),[
  ['День 1',null,'missing',11],['День 2',0,'complete',22],['День 3',null,'missing',33],
  ['День 4',6,'partial',44],['День 5',null,'outside',55]
 ]);
 assert.equal(model.points[3].objects[0].before.actualStart,'2024-01-04');
 assert.deepEqual(copy(model.summaries[0].change),[57,237.5,'']);
 assert.equal(model.summaries[0].before.value,-24);
});

test('four object pairs use stable keys and a selected ancestor absorbs its descendant',async()=>{
 const ranges=pair('2024-01-02','2024-01-02','2024-02-02','2024-02-02');
 const {api,calls}=workApi(from=>[bucket(from)]);
 const feature=fixture(api);
 const model=await feature.load(await capture(feature,ranges,{},scope(items)),new AbortController().signal);
 assert.equal(model.snapshot.descendants,1);
 for(const call of calls) {
  assert.deepEqual(copy(call.keys),['work:a','group:g','work:b','work:c']);
  assert.deepEqual(copy(call.selection),['Альфа','Группа','Бета','Гамма']);
  assert.deepEqual(copy(call.organizations),orgs);
 }
 assert.equal(model.points[0].objects.length*2,8);
 assert.deepEqual(copy(model.points[0].objects.map(object=>object.label)),['Альфа','Группа (группа)','Бета','Гамма']);
});

test('one marked group is used in both separate department pairs and totals keep zero and negative bases',async()=>{
 const calls=[];
 const ranges=pair('2024-01-02','2024-01-02','2024-02-02','2024-02-02');
 const feature=fixture({
  async nativeOrganizationTrends(revision,type,from,to,selected,name,grouping,selection){
   calls.push({from,selected,selection});
   return {granularity:'period',series:selected.map((organization,i)=>({organization,points:[bucket(from,{amount:i+1})]}))};
  },
  async nativeAnalysisCompare(revision,type,beforeFrom,beforeTo,from,to,selected,name,selection){
   calls.push({from,selected,selection});
   assert.deepEqual([beforeFrom,beforeTo,from,to],['2024-01-02','2024-01-02','2024-02-02','2024-02-02']);
   const rows=data=>selected.map((org,i)=>({org,complete:true,missing:0,total:values(data[i])}));
   const before=rows([0,-10,5]),after=rows([20,5,2]);
   after.forEach((row,i)=>{row.differences={amount:[[20,null],[15,150],[-3,-60]][i]};});
   return {organization_ranges:{before,after}};
  }
 });
 const model=await feature.load(await capture(feature,ranges,{kind:'organizations'},scope([items[1]])),new AbortController().signal);
 assert.equal(calls.length,3);
 for(const call of calls){
  assert.deepEqual(copy(call.selected),orgs);
  assert.deepEqual(copy(call.selection),['Группа']);
 }
 assert.deepEqual(copy(model.summaries.map(row=>row.change)),[[20,null,'База равна нулю'],[15,150,''],[-3,-60,'']]);
 assert.equal(model.points[0].objects[2].after.value,3);
});

test('weeks use calendar Mondays and actual edge dates; months and leap days keep their own lengths',async()=>{
 const feature=fixture();
 const weekly=await capture(feature,pair('2023-12-29','2024-01-04','2024-02-28','2024-03-05'),{step:'week'});
 assert.deepEqual(copy(weekly.ranges.before.grid),[
  {start:'2023-12-25',actualStart:'2023-12-29',end:'2023-12-31',days:3,partial:true},
  {start:'2024-01-01',actualStart:'2024-01-01',end:'2024-01-04',days:4,partial:true}
 ]);
 assert.equal(weekly.ranges.after.grid[0].days,5);
 const months=await capture(feature,pair('2024-01-01','2024-01-31','2024-02-01','2024-02-29'),{step:'month'});
 assert.equal(months.ranges.before.grid[0].days,31);
 assert.equal(months.ranges.after.grid[0].days,29);
 const days=await capture(feature,pair('2023-02-27','2023-03-01','2024-02-27','2024-03-01'));
 assert.equal(days.ranges.after.grid[2].start,'2024-02-29');
});

test('weekly and monthly imports have one point per full stored report; long weekly requests stay bounded',async()=>{
 const {api,calls}=workApi((from,to)=>{
  const points=[];
  for(let d=new Date(from+'T00:00Z');d.toISOString().slice(0,10)<=to;d.setUTCDate(d.getUTCDate()+7)){
   points.push(bucket(d.toISOString().slice(0,10)));
  }
  return points;
 });
 const feature=fixture(api), weekly=scope([items[0]],{source:'imported',type:'week',displayType:'week'});
 const model=await feature.load(await capture(feature,pair('2020-01-01','2022-05-04','2024-02-01','2024-02-08'),{},weekly),new AbortController().signal);
 assert.equal(model.snapshot.step,'week');
 assert.equal(model.points[0].objects[0].before.end,'2020-01-07');
 assert.deepEqual(calls.map(call=>[call.from,call.to,call.grouping]),[
  ['2020-01-01','2022-04-13',null],['2024-02-01','2024-02-08',null],['2022-04-20','2022-05-04',null]
 ]);
 const monthly=scope([items[0]],{source:'imported',type:'month',displayType:'month'});
 const monthRead=workApi(from=>[bucket(from)]);
 const monthFeature=fixture(monthRead.api);
 const monthSnapshot=await capture(monthFeature,pair('2024-01-01','2024-01-01','2024-02-01','2024-02-01'),{},monthly);
 const monthModel=await monthFeature.load(monthSnapshot,new AbortController().signal);
 assert.equal(monthModel.snapshot.step,'month');
 assert.equal(monthModel.points.length,1);
 assert.equal(monthModel.points[0].objects[0].after.end,'2024-02-29');
 assert.deepEqual(monthRead.calls.map(call=>[call.type,call.from,call.to,call.grouping]),[
  ['month','2024-01-01','2024-01-01',null],['month','2024-02-01','2024-02-01',null]
 ]);
});

test('unknown amounts and native paired averages stay distinct; a failed or cancelled side never yields a model',async()=>{
 const ranges=pair('2024-01-01','2024-01-01','2024-02-01','2024-02-01');
 const paired={...values(40,100,10),partial_average_quantity:4};
 const {api}=workApi(from=>[bucket(from,{amount:null,count:100,available:from.endsWith('02-01')?paired:values(null,100,null)})]);
 const feature=fixture(api);
 const model=await feature.load(await capture(feature,ranges,{metric:'average'}),new AbortController().signal);
 assert.equal(model.points[0].objects[0].before.status,'unknown');
 assert.equal(model.points[0].objects[0].after.value,10);
 assert.equal(model.points[0].objects[0].after.status,'partial');
 const count=await feature.load(await capture(feature,ranges,{metric:'count'}),new AbortController().signal);
 assert.equal(count.points[0].objects[0].before.value,100);
 assert.equal(count.points[0].objects[0].before.status,'complete');
 assert.equal(count.points[0].objects[0].after.status,'complete');
 const shifted=workApi(from=>[bucket(from==='2024-01-01'?'2024-01-02':from)]);
 const wrong=fixture(shifted.api);
 await assert.rejects(wrong.load(await capture(wrong,ranges),new AbortController().signal),/Границы точки/);
 const control=new AbortController();
 control.abort();
 await assert.rejects(feature.load(await capture(feature,ranges),control.signal),{name:'AbortError'});
 api.nativeWorkTimelines=async()=>{throw Error('Источник временно недоступен');};
 await assert.rejects(feature.load(await capture(feature,ranges),new AbortController().signal),/Источник временно недоступен/);
});

test('available quantities remain partial when the strict quantity is unknown',async()=>{
 const ranges=pair('2024-01-02','2024-01-02','2024-02-02','2024-02-02');
 const {api}=workApi(from=>[{...bucket(from,{amount:35,count:null,available:values(35,5,7)}),complete:true,quantity_missing_rows:true}]);
 const feature=fixture(api);
 const model=await feature.load(await capture(feature,ranges,{metric:'count'}),new AbortController().signal);
 const point=model.points[0].objects[0].before;
 assert.equal(point.value,5);
 assert.equal(point.status,'partial');
});

test('average coverage follows the paired quantity even when the amount is complete',async()=>{
 const ranges=pair('2024-01-02','2024-01-02','2024-02-02','2024-02-02');
 const paired={...values(150,5,20),partial_average_quantity:5};
 const {api}=workApi(from=>[{...bucket(from,{amount:150,count:null,available:paired}),complete:true}]);
 const period={available_reports:1,complete:true,missing:0,quantity_missing_rows:true,total:values(150,null,null),available_total:paired};
 api.nativeAnalysisCompare=async()=>({summary:{before:period,after:period,average:{delta:0,percent:0}}});
 const feature=fixture(api);
 for(const [metric,expected] of [['average','partial'],['count','partial'],['amount','complete']]){
  const model=await feature.load(await capture(feature,ranges,{metric}),new AbortController().signal);
  assert.equal(model.points[0].objects[0].before.status,expected);
  assert.equal(model.summaries[0].before.status,expected);
 }
});
