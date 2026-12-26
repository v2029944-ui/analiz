/* Synthetic native responses for the prepared desktop UI in Chromium. */
(() => {
 'use strict';
 const orgs=['Север','Юг','Запад','Восток'];
 const names=[
  {key:'work:a',name:'Альфа',kind:'work'},
  {key:'group:g',name:'Содержание',kind:'group'},
  {key:'work:b',name:'Бета',kind:'work'},
  {key:'work:c',name:'Гамма',kind:'work'},
 ];
 const values=(amount,count=2)=>({amount,count,average:amount===null||!count?null:amount/count});
 const date=iso=>new Date(iso+'T00:00:00Z');
 const iso=d=>d.toISOString().slice(0,10);
 const works=selection=>Array.isArray(selection)&&selection.length?names.filter(row=>selection.includes(row.name)):names;
 // A-58: the group has an unpriced row, a confirmed zero and a report gap.
 function printPeriods(from,to,organizations,selected){
  const points=[];
  for(let day=date(from);day<=date(to);day.setUTCDate(day.getUTCDate()+1)){
   const start=iso(day),n=day.getUTCDate();
   const group=[
    [orgs[0],10,n===4?24000:20000],[orgs[0],4,null],
    ...(n===3?[]:[[orgs[1],5,n===1?15000:0]])
   ];
   const work=[[orgs[2],2,800+(n-1)*400],[orgs[3],4,2000+(n-1)*400]];
   const rows=selected.flatMap(entry=>entry.kind==='group'?group:work)
    .filter(([org])=>organizations.includes(org));
   const priced=rows.filter(([, ,amount])=>amount!==null);
   const count=rows.reduce((sum,[,qty])=>sum+qty,0);
   const paired=priced.reduce((sum,[,qty])=>sum+qty,0);
   const amount=priced.reduce((sum,[, ,value])=>sum+value,0);
   const missing=Number(n===3&&organizations.includes(orgs[1]));
   const partial=priced.length!==rows.length;
   const available=missing<organizations.length;
   const actual=values(available?amount:null,available?count:null);
   actual.average=paired>0?amount/paired:null;
   if(partial)actual.partial_average_quantity=paired;
   points.push({start,first_start:start,last_start:start,periods:1,missing,report_rows:rows.length,priced_rows:priced.length,
    total:missing?values(null,null):values(partial?null:amount,count),
    available_total:actual});
  }
  return points;
 }
 function periods(from,to,grouping,organizations,selected){
  return samples(from,to,grouping,organizations,selected).map(
   p=>window.calendarFixture.seriesPoint(p,'day',grouping,organizations.length,from,to));
 }
 function samples(from,to,grouping,organizations,selected){
  if(window.fixture?.printScenario)return printPeriods(from,to,organizations,selected);
  const buckets=new Map();
  for(let day=date(from);day<=date(to);day.setUTCDate(day.getUTCDate()+1)){
   const current=iso(day);
   const monday=new Date(day);monday.setUTCDate(monday.getUTCDate()-(day.getUTCDay()+6)%7);
   const label=grouping==='month'?current.slice(0,7):grouping==='week'?iso(monday):current;
   let bucket=buckets.get(label);
   if(!bucket){bucket={start:label,first_start:current,last_start:current,periods:0,missing:0,amount:0,count:0};buckets.set(label,bucket);}
   bucket.last_start=current;bucket.periods++;
   if(current==='2024-01-03'){bucket.missing+=organizations.length;continue;}
   for(const organization of organizations)for(const work of selected){
    bucket.amount+=(current.startsWith('2024-01')?3:12)+3*names.indexOf(work)+orgs.indexOf(organization)+day.getUTCDate();
    bucket.count+=2;
   }
  }
  return [...buckets.values()].map(({amount,count,...bucket})=>{
   const available=bucket.missing<bucket.periods*organizations.length;
   return {...bucket,total:bucket.missing?values(null,null):values(amount,count),
    available_total:available?values(amount,count):values(null,null)};
  });
 }
 function coverage(from,to,organizations,selected){
  const points=periods(from,to,null,organizations,selected);
  const missing=points.reduce((sum,p)=>sum+p.missing,0);
  const count=points.reduce((sum,p)=>sum+(p.available_total.count||0),0);
  const amount=points.reduce((sum,p)=>sum+(p.available_total.amount||0),0);
  const available_reports=points.length*organizations.length-missing;
  const total=available_reports?values(amount,count):values(null,null);
  const partial=window.fixture?.printScenario&&points.some(p=>p.available_total.partial_average_quantity!=null);
  if(partial&&available_reports){
   const paired=points.reduce((sum,p)=>sum+(p.available_total.partial_average_quantity??p.available_total.count??0),0);
   total.average=paired>0?amount/paired:null;
   total.partial_average_quantity=paired;
  }
  return window.calendarFixture.metrics({complete:!missing,missing,periods:points.length,organizations:organizations.length,available_reports,
   report_rows:available_reports*selected.length,priced_rows:available_reports*selected.length,
   total:missing?values(null,null):partial?values(null,count):total,available_total:total},organizations.length);
 }
 function differences(base,current){
  return Object.fromEntries(['amount','count','average'].map(metric=>{
   const x=base.available_total[metric],y=current.available_total[metric];
   const delta=x===null||y===null?null:y-x;
   return [metric,[delta,x&&delta!==null?delta/Math.abs(x)*100:null]];
  }));
 }
 function comparison(ranges,organizations,selected){
  const before=coverage(ranges.beforeFrom,ranges.beforeTo,organizations,selected);
  const after=coverage(ranges.from,ranges.to,organizations,selected);
  const byMetric=Object.fromEntries(['amount','count','average'].map(metric=>{
   const base=before.available_total[metric],current=after.available_total[metric];
   const delta=base===null||current===null?null:current-base;
   return [metric,{base,current,delta,percent:base&&delta!==null?delta/Math.abs(base)*100:null}];
  }));
  return {before,after,...byMetric};
 }
 function scope(revision=window.fixture.revision,from='2024-02-01',to='2024-02-04',work=names){
  return {revision,source:'daily',type:'day',displayType:'day',overviewMode:'range',metric:'amount',
   from,to,baseFrom:'2024-01-01',baseTo:'2024-01-04',displayFrom:from,displayTo:to,
   organizations:orgs.slice(0,3),allNames:false,selectedKeys:work.map(x=>x.key),selectedNames:work.map(x=>x.name),nameRows:work};
 }
 const fixture=window.fixture={scope,names,revision:7,workspace:'fixture-1',holds:[],delays:[],calls:[],cancellations:[],fail:null,printed:[]};
 window.print=()=>fixture.printed.push([...document.querySelectorAll('#printReport tr')].map(tr=>tr.innerText));
 const list=all=>({rows:all,total_rows:all.length,next:null,work_counts:{selected:all.length,total:names.length}});
 window.__TAURI__={
  core:{Channel:class{constructor(onmessage){this.onmessage=onmessage;}},async invoke(command,args={}){
   fixture.calls.push({command,from:args.from,revision:args.revision,keys:args.keys,names:args.selectedNames,
    organizations:args.organizations,workspace:args.workspaceToken});
   switch(command){
    case 'native_period_span':return window.calendarFixture.nativePeriodSpan(args.request);
    case 'native_filter_periods':return window.calendarFixture.nativeFilterPeriods(args.request);
    case 'native_dynamics_grid':return window.calendarFixture.nativeDynamicsGrid(args.request);
    case 'shared_workspace_sync':
    case 'shared_workspace_status':return {mode:'personal',pending:false,available:true,workspace_token:fixture.workspace};
    case 'native_read_revision':return fixture.revision;
    case 'native_settings_bootstrap':return {revision:fixture.revision,org_names:orgs,reports:30,groups:1,preset_scope:'a'.repeat(64)};
    case 'native_analysis_index_page':return {processed:0,done:true,next:null};
    case 'native_analysis_index_type':return 0;
    case 'unified_period_options':return {rows:[],min:'2024-01-01',max:'2024-03-10',total_rows:70,next:null};
    case 'unified_name_options':return list(args.selectedKeys?names.filter(x=>args.selectedKeys.includes(x.key)):names);
    case 'native_analysis_range':return coverage(args.from,args.to,args.organizations||orgs,works(args.selectedNames));
    case 'native_analysis_compare': {
     const organizations=args.organizations||orgs,selected=works(args.selectedNames);
     const before=organizations.map(org=>({org,...coverage(args.beforeFrom,args.beforeTo,[org],selected)}));
     const after=organizations.map((org,i)=>{
      const row={org,...coverage(args.from,args.to,[org],selected)};
      return {...row,differences:differences(before[i],row)};
     });
     return {organization_ranges:{before,after},summary:comparison(args,organizations,selected),divisions:organizations.map(organization=>{
      const row=comparison(args,[organization],selected);
      return {...row,organization,before:row.before.total,after:row.after.total};
     }),amount_leaders:{up:[],down:[]},count_leaders:{up:[],down:[]},top_amount:[],top_count:[],top_average:[]};
    }
    case 'native_analysis_organizations':return (args.organizations||orgs).map(org=>({org,...coverage(args.from,args.to,[org],works(args.selectedNames))}));
    case 'native_analysis_ranking':return {complete:true,rows:[],total_rows:0};
    case 'unified_organization_work_window': {
     const {request,baseOrg}=args,{from,to}=request.query,selected=works(request.selectedNames);
     const byOrg=work=>{
      const rows=request.organizations.map(org=>({org,...coverage(from,to,[org],work)}));
      const base=rows.find(row=>row.org===baseOrg),total=rows.reduce((sum,row)=>sum+row.available_total.amount,0);
      return rows.map(row=>({...row,differences:differences(base,row),
       amount_share:total>0&&row.available_total.amount!==null?row.available_total.amount/total*100:null}));
     };
     const {interval}=window.calendarFixture.seriesPoint({start:from,last_start:to},'day','period');
     return {interval,...list(selected.map(entry=>({entry,rows:byOrg([entry])}))),organizations:byOrg(selected)};
    }
    case 'unified_comparison_window': {
     const {request,before}=args;
     const ranges={...request.query,beforeFrom:before.from,beforeTo:before.to};
     return list(works(request.selectedNames).map(work=>{
      const totals=comparison(ranges,request.organizations,[work]);
      if(fixture.printScenario&&work.kind==='group'){
       totals.average.delta=totals.average.percent=null;
      }
      return {...work,...totals,observed_before:totals.before.available_total,observed_after:totals.after.available_total};
     }));
    }
    case 'native_composition_page':return {rows:[],total_rows:0,reconciled:true};
    case 'native_analysis_timeline': {
     const {from,to,grouping,organizations,selectedNames}=args;
     return {granularity:grouping==='day'||!grouping?'period':grouping,
      points:periods(from,to,grouping,organizations,works(selectedNames)),zero_buckets_with_nonzero_works:[]};
    }
    case 'native_analysis_work_timelines': {
     const {from,to,grouping,keys,control,organizations}=args;
     control?.onmessage?.('fixture-cancel-'+from);
     if(fixture.delays.includes(from))await new Promise(resolve=>fixture.holds.push({from,resolve}));
     if(fixture.fail===from)throw Error('Источник временно недоступен');
     return keys.map(key=>({key,granularity:grouping==='day'||!grouping?'period':grouping,
      points:periods(from,to,grouping,organizations,names.filter(row=>row.key===key))}));
    }
    case 'native_analysis_organization_trends': {
     const {from,to,grouping,organizations}=args;
     return {granularity:grouping==='day'||!grouping?'period':grouping,
      series:organizations.map(organization=>({organization,points:periods(from,to,grouping,[organization],works(args.selectedNames))}))};
    }
    default:return null;
   }
  }},
  dialog:{open:async()=>null,save:async()=>null},
  event:{emit:async name=>fixture.cancellations.push(name)},app:{getVersion:async()=>'1.13.12'}
 };
})();
