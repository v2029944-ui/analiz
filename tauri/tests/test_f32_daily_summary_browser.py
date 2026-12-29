"""Exercise the daily F-32 shell using the prepared renderer and a synthetic IPC transport."""

import csv
import os
import shutil
import subprocess
import tempfile
from contextlib import closing
from mimetypes import guess_type
from pathlib import Path
from urllib.parse import urlsplit

import preview_k20
from playwright.sync_api import expect, sync_playwright
from shared_period_controls import choose_data, common_period, select_standard_report

ROOT = Path(__file__).resolve().parents[2]
DESKTOP = "\n".join(
    (ROOT / "tests/fixtures" / file).read_text(encoding="utf-8")
    for file in (
        "calendar-transport.js",
        "report-calendar.js",
        "period-dynamics-desktop.js",
    )
)
A_NAME = "Первый источник — диспетчерское управление и эксплуатация сооружений"
B_NAME = "Второй источник — районная производственная служба и подрядные работы"
RENAMED = "Переименованный постоянный источник второй производственной службы"

IPC = r"""
const next = window.__TAURI__.core.invoke.bind(window.__TAURI__.core);
const year = String(new Date().getFullYear());
const first = year+'-01-05', second = year+'-01-12';
const f = window.dailyFixture = {year, revision:7, calls:[], a:'A', b:'B', held:null, holdA:false,heldTrend:null,holdTrendA:false,
  saves:[], prints:[], picker:null, holdPicker:false, cancelPicker:false};
window.__TAURI__.dialog.save=async options=>{
  f.saves.push(options);
  if(f.holdPicker){f.holdPicker=false;return new Promise(resolve=>{f.picker=resolve;});}
  return f.cancelPicker?null:'/synthetic/output.csv';
};
window.print=()=>{
  const section=document.querySelector('#referencePrintDocument')||document.querySelector('#printReport');
  f.prints.push({title:section.querySelector('h1').textContent,text:section.innerText});
};
const personal = mode==='personal'||mode==='personal-parts';
const status = {
 mode:personal?'personal':'shared', folder:personal?null:'/synthetic/shared',
 workspace_token:'daily-workspace', generation:personal?null:12, pending:false, available:true,
 report_parts:mode==='parts', daily_source_filters:mode==='parts'||mode==='personal-parts',
 personal_excel:mode==='personal-parts'
};
const sources=()=>[{id:'a',name:f.a},{id:'b',name:f.b}].filter(s=>s.id!==f.removed);
const report=(amount,org)=>window.calendarFixture.metrics({
 org, complete:false, periods:7, missing:amount===null?7:6,
 available_reports:amount===null?0:1,
 total:{count:null,amount:null,average:null},
 available_total:{count:amount===null?null:amount===60?2:1,amount,average:amount,
  ...(amount===60?{partial_average_quantity:1,summary_average:30}:{})},
 amount_missing_rows:amount===60,priced_rows:1,report_rows:amount===60?2:1
});
const value=(id,range)=>{
 if(mode==='empty'||!range)return null;
 if(range.from<=second&&range.to>=second)return f.missingB&&id==='b'?null:id==='a'?130:id==='b'?(f.zeroB?0:60):190;
 if(range.from<=first&&range.to>=first)return id==='a'?100:id==='b'?40:140;
 return null;
};
const point=(start,amount)=>({start,days:1,available_reports:amount===null?0:1,missing:amount===null?1:0,
 complete:amount!==null,total:report(amount).available_total,available_total:report(amount).available_total});
const work={key:'work:Синтетическая работа',name:'Синтетическая работа',kind:'work',org:'Север'};
const addDay=(stamp,n)=>new Date(Date.parse(stamp)+n*86400000).toISOString().slice(0,10);
function series(req){
 const {range,grouping,data}=req,points=[];
 let start=range.from;
 if(grouping==='week')start=addDay(start,-((new Date(start).getUTCDay()+6)%7));
 if(grouping==='month')start=start.slice(0,7)+'-01';
 while(start<=range.to){
  const next=grouping==='month'?addDay(start,32).slice(0,7)+'-01':addDay(start,grouping==='week'?7:1);
  const first_start=start<range.from?range.from:start,last_start=addDay(next,-1)>range.to?range.to:addDay(next,-1);
  const amount=value(data.source_id,{from:first_start,to:last_start});
  const periods=1+(Date.parse(last_start)-Date.parse(first_start))/86400000;
  points.push(window.calendarFixture.seriesPoint(
   {...point(start,amount),first_start,last_start,periods,missing:periods-(amount===null?0:1)},'day',grouping));
  start=next;
 }
 return {points,granularity:grouping==='day'?'period':grouping,buckets_with_reports:points.filter(p=>p.available_reports).map(p=>p.start),
  zero_buckets_with_nonzero_works:[]};
}
const measure=(base,current)=>({base,current,delta:base==null||current==null?null:current-base,
 percent:base==null||current==null?null:100*(current-base)/base});
window.__TAURI__.core.invoke=async (name,args={})=>{
 f.calls.push({name,args});
 if(name==='shared_workspace_status'||name==='shared_workspace_sync')return {...status};
 if(name==='native_filter_periods'&&f.delayPeriods){
  f.delayPeriods=false;
  f.applyPending=document.querySelector('[data-apply-filters]').disabled;
  await new Promise(done=>setTimeout(done,350));
 }
 if(name==='native_read_revision')return f.revision;
 if(name==='native_settings_bootstrap')return {revision:f.revision,org_names:['Север'],reports:mode==='empty'?1:3,groups:0,preset_scope:'f'.repeat(64)};
 if(name==='native_parts_import_sources')return sources();
 if(name==='native_daily_bounds'){
  const {revision,data}=args.request;
  return {revision,data,sources:sources(),first_day:first,last_day:second};
 }
 if(name==='native_daily_filter_context'){
  const {scope}=args.request;
  return {revision:scope.revision,data:scope.data,sources:sources(),first_day:first,last_day:second,days:[]};
 }
 if(name==='native_report_year'){
  const {data,year:requested}=args.request;
  const amount=value(data.source_id,{from:requested+'-01-01',to:requested+'-12-31'});
  if(amount===null)return reportCalendar(requested);
  const entry=point(second,amount);
  return reportCalendar(requested,{
   annual:point(requested+'-01-01',amount),known_quality:true,
   months:{'01':{status:'warn',loaded:1,reports:1,sources:['day'],point:{...entry,start:requested+'-01-01',complete:false}}},
   days:{'01-12':{status:'complete',point:entry}}
  });
 }
 if(name==='native_daily_analysis_compare'){
  const req=args.request;
  if(f.k20 && req.current.from===f.k20 && req.current.to===f.k20){
   const base={count:2,amount:16,average:8};
   const current={count:4,amount:20,average:10,partial_average_quantity:2,summary_average:5};
   const period={org:'Север',complete:true,periods:1,missing:0,available_reports:1,priced_rows:1,amount_share:100};
   const before=calendarFixture.metrics({...period,total:base,available_total:base,report_rows:1});
   const after=calendarFixture.metrics({...period,total:{count:4,amount:null,average:null},
    available_total:current,report_rows:2,amount_missing_rows:true});
   const change={amount:measure(16,20),count:measure(2,4),average:measure(8,10)};
   return {summary:{before,after,...change},organization_ranges:{before:[before],after:[after]},
    divisions:[{organization:'Север',before:base,after:after.total,...change}],
    amount_leaders:{up:[],down:[]},count_leaders:{up:[],down:[]}};
  }
  if(req.data.source_id==='a'&&f.holdA){
   f.holdA=false;
   await new Promise(resolve=>{f.held=resolve;});
  }
  const before=report(value(req.data.source_id,req.base),'Север'),after=report(value(req.data.source_id,req.current),'Север');
  after.differences=Object.fromEntries(['amount','count','average'].map(key=>{
   const change=measure(before.available_total[key],after.available_total[key]);
   return [key,key==='average'&&req.data.source_id==='b'?[null,null]:[change.delta,change.percent]];
  }));
  return {summary:{before,after,amount:measure(before.available_total.amount,after.available_total.amount),
   count:measure(before.available_total.count,after.available_total.count),average:req.data.source_id==='b'?{delta:null,percent:null}:measure(before.available_total.average,after.available_total.average)},
   divisions:[],organization_ranges:{before:[before],after:[after]},
   amount_leaders:{up:[],down:[]},count_leaders:{up:[],down:[]}};
 }
 if(name==='native_daily_analysis_compare_window'){
  const {data,base,current}=args.request,a=value(data.source_id,base),b=value(data.source_id,current);
  const rows=a==null&&b==null?[]:[{...work,amount:measure(a,b),count:measure(1,1),
   average:data.source_id==='b'?{delta:null,percent:null}:measure(a,b),
   observed_before:report(a).available_total,observed_after:report(b).available_total}];
  return {rows,total_rows:rows.length};
 }
 if(name==='native_composition_page'||name==='native_daily_structure'){
  const daily=name==='native_daily_structure',req=args.request,id=daily?req.data.source_id:args.dailyData?.source_id;
  if(id==='a'&&f.holdStructure){
   f.holdStructure=false;
   await new Promise(resolve=>{f.heldStructure=resolve;});
  }
  const prior=id==='b'&&f.unknownStructureBase?null:value(id,daily?req.base:args.before);
  const total=value(id,daily?req.current:req.query);
  if(args.mode==='contributions'){
   const rows=total===null||prior===null?[]:[{...work,...measure(prior,total),base:prior,current:total,contribution:100}];
   return {rows,total_rows:rows.length,baseComplete:prior!=null,currentComplete:total!=null};
  }
  const rows=total===null?[]:[{...work,base:prior,current:total,share:100,cumulative:100}];
  return {rows,total,currentAvailable:total!==null,currentComplete:total!==null,
   baseAvailable:prior!==null,baseComplete:prior!==null,sharesValid:true};
 }
 if(name==='unified_pattern_page'&&args.mode==='usual'){
  const id=args.dailyData?.source_id, {query}=args.request;
  if(id==='a'&&f.holdDeviations){
   f.holdDeviations=false;
   await new Promise(resolve=>{f.heldDeviations=resolve;});
  }
  const total=value(id,query), base=id==='a'?50:id==='b'?100:150;
  const amount=measure(base,total);
  amount.status=total===null?'insufficient':Math.abs(amount.percent)<query.percent?'normal':amount.delta>0?'high':'low';
  const count={...measure(1,total===null?null:1),status:amount.status};
  const row={...work,amount,count,average:amount};
  const rows=[{...row,key:null,name:'Итого по выбранным работам'},row];
  const days=1+(Date.parse(query.to)-Date.parse(query.from))/86400000;
  return {rows,total_rows:rows.length,used:id==='b'?2:4,expected:args.windowSize,
   current_complete:total!==null&&id!=='b',current_amount_incomplete:id==='a',
   baseline_from:addDay(query.from,-args.windowSize*days),baseline_to:addDay(query.from,-1)};
 }
 if(name==='unified_pattern_page'&&args.mode==='regularity'){
  const id=args.dailyData?.source_id, {query}=args.request,{baseline}=args.options;
  if(id==='a'&&f.holdFrequency){
   f.holdFrequency=false;
   await new Promise(resolve=>{f.heldFrequency=resolve;});
  }
  const days=[[first,id!=='a'],[second,id!=='b'],[addDay(second,1),id!=='b']];
  const covered=days.filter(([day])=>day!==addDay(second,1)||id!=='b');
  const selected=period=>covered.filter(([day])=>period.from<=day&&day<=period.to);
  const historical=baseline??{from:addDay(query.from,-args.windowSize),to:addDay(query.from,-1)};
  const current=selected(query), prior=selected(historical);
  const hits=current.filter(([,active])=>active).length, previousHits=prior.filter(([,active])=>active).length;
  const expected=1+(Date.parse(query.to)-Date.parse(query.from))/86400000;
  const row={...work,name:'Работа с длинным названием для монтажа оборудования и проверки единиц, м',hits,previousHits,
   frequency:current.length?100*hits/current.length:null,previousFrequency:prior.length?100*previousHits/prior.length:null,
   first:first,last:second,trailing:current.length?0:null,statuses:[current.length?'occasional':'unknown']};
  return {rows:[row],total_rows:1,used:current.length,expected,previous_used:prior.length,
   current_complete:current.length===expected,baseline_from:historical.from,baseline_to:historical.to};
 }
 if(name==='native_daily_analysis_trends'){
  const req=args.request,t=series(req),kind=req.target.kind;
  if(req.data.source_id==='a'&&f.holdTrendA){
   f.holdTrendA=false;
   await new Promise(resolve=>{f.heldTrend=resolve;});
  }
  if(kind==='total')return {kind,timeline:t};
  if(kind==='works')return {kind,timelines:req.target.keys.map(key=>({...t,key,name:work.name}))};
  return {kind,timelines:{...t,series:req.organizations.map(organization=>({organization,points:t.points}))}};
 }
 if(['native_daily_summary_csv','native_daily_changes_csv','unified_changes_csv','reference_detail_csv','reference_trend_csv'].includes(name))return;
 if(name==='native_daily_changes'||name==='reference_changes_print'&&args.dailyRequest){
  const {scope,metric}=args.dailyRequest??args.request,a=value(scope.data.source_id,scope.base),b=value(scope.data.source_id,scope.current);
  const rows=a==null||b==null?[]:[{name:work.name,org:work.org,before:a,after:b,delta:b-a,percent:100*(b-a)/a}];
  if(name==='reference_changes_print'){
   args.batches.onmessage({kind:'ready',control:'print-batch'});
   if(rows.length)args.batches.onmessage({kind:'rows',offset:0,rows});
   args.batches.onmessage({kind:'done'});
   return rows.length?[work.org]:[];
  }
  return {rows,total:rows.length,searched:rows.length,significant:rows.length,leader:null,comparable:rows.length?[work.org]:[],
   counts:{up:rows.length,down:0,new:0,gone:0}};
 }
 if(name==='unified_changes_page'&&args.dailyData){
  const id=args.dailyData.source_id,a=value(id,{from:first,to:first}),b=value(id,{from:second,to:second});
  const rows=a==null||b==null?[]:[{...work,baseStart:first,currentStart:second,status:'growth',count:measure(1,1),amount:measure(a,b)}];
  return {rows,total_rows:rows.length,summary:{grown:rows.length,fallen:0,new:0,gone:0,rows:rows.length,
   totals:{rows:rows.length,missing_pairs:rows.length?0:1}},missing_examples:[]};
 }
 if(name==='unified_period_options'){
  if(args.reportType==='week')return {total_rows:1,rows:[{start:first,end:year+'-01-11'}],min:first,max:first};
  const last=mode==='empty'?null:second;
  return {total_rows:last?2:0,rows:[],min:last?first:null,max:last};
 }
 if(name==='native_analysis_compare'&&mode!=='parts'){
  const before=report(null,'Север'),after=report(value(null,{from:args.from,to:args.to}),'Север');
  return {summary:{before,after},organization_ranges:{before:[before],after:[after]},divisions:[],amount_leaders:{up:[],down:[]},count_leaders:{up:[],down:[]}};
 }
 if(name==='native_analysis_organizations'&&mode!=='parts')return [report(value(null,{from:args.from,to:args.to}),'Север')];
 if(name==='unified_report_summary')return {reports:f.savedDetailFixture?3:2,rows:f.savedDetailFixture?3:2,
  amount:89000,latest:second};
 if(name==='unified_report_window'){
  const legacy=[
   {id:'weekly-9000',report_type:'week',start:second,end:year+'-01-18',amount:9000},
   {id:'monthly-80000',report_type:'month',start:year+'-01-01',end:year+'-01-31',amount:80000}
  ];
  const rows=legacy.filter(row=>!args.filter.report_type||row.report_type===args.filter.report_type)
   .map(row=>({...row,rows:1,count:1,warnings:0,organizations:['Север']}));
  if(f.savedDetailFixture)rows.unshift({id:'composed-detail',report_type:'day',start:first,end:first,
   rows:1,amount:0,count:1,warnings:0,organizations:['Север']});
  return {total_rows:rows.length,rows};
 }
 if(name==='unified_report_rows_window'&&f.savedDetailFixture){
  const amounts={'weekly-9000':9000,'monthly-80000':80000,'composed-detail':0};
  const result={total_rows:1,rows:[{work:'Синтетическая работа',organization:'Север',count:1,amount:amounts[args.id]}]};
  if(args.id==='composed-detail')result.source_breakdown=[
   {source_id:'a',name:f.a,present:true,organizations:1,rows:1,rows_without_amount:0,known_amount:0},
   {source_id:'b',name:f.b,present:false,organizations:0,rows:0,rows_without_amount:0,known_amount:null}
  ];
  return result;
 }
 return next(name,args);
};
"""


def _open_page(browser, web, mode):
    page = browser.new_page(viewport={"width": 710, "height": 900})
    page.set_default_timeout(6500)

    def serve(route):
        name = urlsplit(route.request.url).path.lstrip("/") or "index.html"
        file = (web / name).resolve()
        if web in file.parents and file.is_file():
            route.fulfill(
                path=file,
                content_type=guess_type(file)[0] or "application/octet-stream",
            )
        else:
            route.abort()

    page.route("https://desktop.local.test/**", serve)
    page.add_init_script(DESKTOP + "\n" + f"{{const mode={mode!r};" + IPC + "}\n")
    page.goto("https://desktop.local.test/")
    select_standard_report(page)
    return page


def _pick(page, name):
    page.evaluate("referenceFilters.openFilters()")
    control = page.locator("#referenceData")
    control.focus()
    control.press("Enter")
    option = page.get_by_role("button", name=name, exact=True)
    expect(option).to_be_visible()
    assert option.evaluate("button=>button.scrollWidth<=button.clientWidth+1")
    option.focus()
    option.press("Enter")
    expect(control).to_have_text(name)
    assert control.evaluate("button=>button.scrollWidth<=button.clientWidth+1")
    page.locator("[data-apply-filters]").click()


def _check_source_preset(page):
    _pick(page, "B")
    value = page.locator("#s1 .metric-value").first
    expect(value).to_have_text("60,00")
    page.locator("#reportToggle").click()
    page.locator("#reportCreate").click()
    page.locator("#editName").fill("Последний день")
    page.locator("#editPeriod").select_option("lastDay")
    page.locator("#editSave").click()
    expect(page.locator("#reportSelectedName")).to_have_text("Последний день")
    preset = page.evaluate("reportPicker.active.id")
    page.reload()
    assert page.evaluate("window.appReady") is True
    page.evaluate("dailyFixture.b='Новое имя';unifiedUI.refreshWorkspace()")
    assert page.evaluate("referenceFilters.scope") is None
    page.locator(f'[data-preset-id="{preset}"]').click()
    expect(value).to_have_text("60,00")
    assert page.evaluate("""() => {
        const {from,to,data,dataLabel}=referenceFilters.scope;
        return from===to && from.endsWith('-01-12') &&
            data.source_id==='b' && dataLabel==='Новое имя';
    }""")
    page.evaluate("""async () => {
        dailyFixture.removed='b';
        dailyFixture.revision++;
        dailyFixture.calls.length=0;
        await unifiedUI.refreshWorkspace();
    }""")
    expect(page.locator("#s1 .quality-notice")).to_contain_text("источник")
    expect(page.locator("#s1 .data-card .card-heading button")).to_be_disabled()
    assert page.evaluate("referenceFilters.scope") is None
    assert page.evaluate("""!dailyFixture.calls.some(c=>
        c.name==='native_daily_analysis_compare' || /import_(preview|apply)|watch/.test(c.name))""")
    page.evaluate("dailyFixture.removed=null;dailyFixture.revision++;unifiedUI.refreshWorkspace()")
    expect(value).to_have_text("60,00")
    assert page.evaluate("referenceFilters.scope.data.source_id") == "b"


def _check_saved_reports(page):
    page.evaluate(
        "([a,b])=>{dailyFixture.a=a;dailyFixture.b=b;return unifiedUI.refreshWorkspace()}",
        [A_NAME, B_NAME],
    )
    page.evaluate("referenceDesktop.openPanel('storage')")
    page.locator('input[name="appearanceThemeChoice"][value="dark"]').check()
    page.get_by_role("button", name="Сводка", exact=True).first.click()
    metric = page.locator("#s1 .metric-value").first
    expect(metric).to_have_text("190,00")
    expect(page.locator("#s1 tfoot")).to_contain_text("190,00")
    expect(page.locator("#summaryWeeklyReports")).to_contain_text(
        "В выбранном диапазоне есть недельные отчёты"
    )
    page.evaluate("dailyFixture.savedDetailFixture = true")
    page.locator("#summaryWeeklyReports").get_by_role(
        "button", name="Открыть список отчётов"
    ).click()
    expect(page.locator("#unifiedSavedReports")).to_be_visible()
    expect(page.locator("#unifiedUploadList")).to_have_attribute("aria-pressed", "true")
    details = page.locator("#unifiedReportRows")
    records = page.locator("#reports .report-record")
    day = page.evaluate("dailyFixture.year + '-01-05'")
    records.and_(page.locator(f'[data-start="{day}"]')).get_by_role(
        "button", name="Открыть", exact=True
    ).click()
    expect(details.get_by_role("heading", name="Источники отчёта")).to_be_visible()
    expect(details.get_by_role("listitem").filter(has_text=A_NAME)).to_contain_text(
        "Сумма: 0,00"
    )
    expect(details.get_by_role("listitem").filter(has_text=B_NAME)).to_have_text(
        B_NAME + " — Часть отсутствует"
    )
    page.locator("#backBtn").click()
    for amount in ("9 000,00", "80 000,00"):
        records.filter(has_text=amount).get_by_role(
            "button", name="Открыть", exact=True
        ).click()
        expect(details.get_by_text("Синтетическая работа", exact=True)).to_be_visible()
        expect(details.locator("tbody tr")).to_contain_text(amount)
        expect(details.get_by_role("heading", name="Источники отчёта")).to_have_count(0)
        page.locator("#backBtn").click()
    page.evaluate("dailyFixture.savedDetailFixture = false")
    page.evaluate("referenceDesktop.navigate('s1')")
    expect(metric).to_be_visible()
    expect(metric).to_have_text("190,00")
    return metric


def _check_late_summary_and_trend(page, metric):
    assert page.locator("#referenceSource, #unifiedSource").count() == 0
    page.locator('#chartPanel button[data-chart="table"]').click()
    page.evaluate("dailyFixture.holdA=true;dailyFixture.holdTrendA=true")
    _pick(page, A_NAME)
    page.wait_for_function("dailyFixture.held !== null")
    page.wait_for_function("dailyFixture.heldTrend !== null")
    expect(metric).not_to_have_text("190,00")
    _pick(page, B_NAME)
    expect(metric).to_have_text("60,00")
    expect(page.locator("#s1 tfoot")).to_contain_text("60,00")
    expect(page.locator("#dataTable")).to_contain_text("60,00")
    page.evaluate("dailyFixture.held();dailyFixture.heldTrend()")
    expect(metric).to_have_text("60,00")
    expect(page.locator("#dataTable")).not_to_contain_text("130,00")
    table = page.locator("#dataTable")
    expect(
        table.get_by_role("button", name="Скачать CSV страницы", exact=False).first
    ).to_be_visible()
    export_page = table.locator(".table-export:visible").first
    export_all = table.get_by_role("button", name="Скачать CSV", exact=True).first
    expect(export_all).to_be_visible()
    page_box, all_box = export_page.bounding_box(), export_all.bounding_box()
    assert abs(page_box["y"] - all_box["y"]) <= 0.5
    assert abs(page_box["height"] - all_box["height"]) <= 0.5
    assert all_box["x"] - page_box["x"] - page_box["width"] >= 6
    export_all.click()
    page.wait_for_function("dailyFixture.calls.some(c=>c.name==='reference_trend_csv')")
    chart = page.evaluate(
        "dailyFixture.calls.findLast(c=>c.name==='reference_trend_csv').args"
    )
    assert (
        chart["dailyData"] == {"source_id": "b"} and chart["options"]["matchChart"]
    ), chart
    assert page.evaluate("""
          () => {const q=dailyFixture.calls.filter(c=>c.name==='native_daily_analysis_compare');
            const a=q.findLast(c=>c.args.request.data.source_id==='a').args.request;
            const b=q.findLast(c=>c.args.request.data.source_id==='b').args.request;
            return a.revision===b.revision && JSON.stringify(a.base)===JSON.stringify(b.base) &&
              JSON.stringify(a.current)===JSON.stringify(b.current);}
        """)


def _check_summary_print_date(page):
    page.emulate_media(media="print")
    try:
        page.evaluate("window.dispatchEvent(new Event('beforeprint'))")
        report = page.locator("#referencePrintDocument")
        expect(report.locator(".print-organizations")).to_contain_text("Итого")
        date = report.locator("p").filter(has_text="Дата подготовки:")
        expect(date).to_have_count(1)
        expect(date).to_be_visible()
        expect(date).to_have_css("break-before", "avoid")
    finally:
        page.evaluate("window.dispatchEvent(new Event('afterprint'))")
        page.emulate_media(media="screen")


def _check_k20_pdf(page, directory):
    # This suite substitutes IPC, not the print layout or the generated PDF.
    if not shutil.which("pdftotext"):
        raise RuntimeError("K20 PDF verification requires pdftotext")
    page.evaluate("""async suffix => {
        const day = dailyFixture.k20 = dailyFixture.year + suffix;
        await referenceFilters.setMetric('amount');
        await referenceFilters.openImportedPeriod({kind:'day', from:day, to:day});
    }""", preview_k20.DAYS[2][4:])
    path = directory / "k20.pdf"
    preview_k20.check_view(page, "Север", pdf=path)
    raw = subprocess.check_output(
        ["pdftotext", "-enc", "UTF-8", "-layout", str(path), "-"],
        text=True,
        encoding="utf-8",
    )
    text = " ".join(raw.split())
    assert "Сводка выполненных работ" in text and "Скачать CSV" not in text, raw
    assert preview_k20.PAIRED_TEXT in text and preview_k20.KNOWN_TEXT in text, raw
    assert "8,00 10,00 +2,00 +25,0%" in text, raw
    # Require a distinct division and footer line, even across page breaks.
    rows = [
        " ".join(line.split()) for line in raw.splitlines() if "100,0%" in line.split()
    ]
    assert len(rows) == 2 and rows[0].startswith("Север ") and rows[1].startswith("Итого "), rows
    assert all(row.endswith("20,00 4 100,0% 10,00 +4,00") for row in rows), rows
    print("Renderer K20 PDF: 8 -> 10 (+25%), known 5, division and footer 10")


def _check_k20_csv_choice(page):
    # The synthetic picker lets the renderer finish two saves. File contents
    # are checked separately by the installed client's real Rust writer.
    button = page.locator("#s1 .data-card .card-heading button")
    choice = page.locator("#summaryPairedCsv")
    label = page.locator("#s1 label:has(#summaryPairedCsv)")
    page.set_viewport_size({"width": 720, "height": 640})
    label.evaluate("el => el.scrollIntoView({block:'end', behavior:'instant'})")
    label.click()
    expect(choice).to_be_checked()
    preview_k20.check_csv_preview(page, both=True)
    expect(choice).to_be_focused()
    expect(choice).to_be_in_viewport(ratio=1)
    expect(page.locator("#summaryCsvExplanation")).to_be_in_viewport(ratio=1)
    rows = page.locator("#summaryCsvExplanation .csv-average").evaluate_all(
        "items => items.map(item => item.getBoundingClientRect().toJSON())"
    )
    assert len(rows) == 2 and rows[0]["right"] < rows[1]["left"], rows
    label.click()
    expect(choice).not_to_be_checked()
    preview_k20.check_csv_preview(page, both=False)
    assert not page.evaluate("dailyFixture.saves.length")
    page.set_viewport_size({"width": 1320, "height": 900})
    button.press("Tab")
    expect(choice).to_be_focused()
    choice.press("Space")
    expect(choice).to_be_checked()
    choice.press("Shift+Tab")
    for count in (1, 2):
        expect(button).to_be_focused()
        page.keyboard.press("Enter")
        page.wait_for_function(
            "n => dailyFixture.calls.filter(c => c.name === 'native_daily_summary_csv').length >= n",
            arg=count,
        )
        expect(button).to_be_enabled()
        expect(button).to_be_focused()
        expect(choice).not_to_be_checked()
        preview_k20.check_csv_preview(page, both=False)
    choices = page.evaluate("""() => dailyFixture.calls
        .filter(c => c.name === 'native_daily_summary_csv')
        .map(({args}) => [args.pairedAverages ?? null, args.request.scope.current.from])""")
    day = page.evaluate("dailyFixture.k20")
    assert choices == [[True, day], [None, day]], choices


def _check_summary_exports(page, metric):
    page.evaluate(
        "name=>{dailyFixture.b=name;return unifiedUI.refreshWorkspace()}", RENAMED
    )
    expect(metric).to_have_text("60,00")
    expect(page.locator("#referenceData")).to_have_text(RENAMED)
    summary_csv = page.locator("#s1 .data-card button").filter(has_text="CSV")
    summary_csv.click()
    page.wait_for_function(
        "dailyFixture.calls.some(c=>c.name==='native_daily_summary_csv')"
    )
    active_tab = page.locator('#sharedHeader .main-nav button[aria-current="page"]')
    for _ in range(2):
        printed_count = page.evaluate("dailyFixture.prints.length")
        active_tab.press("Control+p")
        page.wait_for_function(
            "n => dailyFixture.prints.length === n + 1", arg=printed_count
        )
        expect(active_tab).to_be_focused()
    page.wait_for_function("dailyFixture.prints.at(-1)?.text.includes('60,00')")
    assert RENAMED in page.evaluate("dailyFixture.prints.at(-1).text")
    _check_summary_print_date(page)
    choice = page.locator("#summaryPairedCsv")
    preview_k20.check_csv_preview(page, both=False, known="30,00")
    summary_csv.focus()
    summary_csv.press("Tab")
    expect(choice).to_be_focused()
    choice.press("Space")
    preview_k20.check_csv_preview(page, both=True, known="30,00", paired="60,00")
    choice.press("Shift+Tab")
    expect(summary_csv).to_be_focused()
    page.evaluate("dailyFixture.holdPicker=true")
    summary_csv.press("Enter")
    page.wait_for_function("dailyFixture.picker!==null")
    expect(choice).to_be_disabled()
    expect(choice).to_be_checked()
    preview_k20.check_csv_preview(page, both=True, known="30,00", paired="60,00")
    page.evaluate("dailyFixture.revision++; unifiedUI.refreshWorkspace()")
    page.wait_for_function(
        "referenceFilters.scope.revision===8 && document.querySelector('#s1 .metric-value').textContent==='60,00'"
    )
    page.evaluate("dailyFixture.picker('/synthetic/stale.csv')")
    expect(summary_csv).to_be_enabled()
    expect(summary_csv).to_be_focused()
    expect(choice).not_to_be_checked()
    preview_k20.check_csv_preview(page, both=False, known="30,00")
    assert (
        page.evaluate(
            "dailyFixture.calls.filter(c=>c.name==='native_daily_summary_csv').length"
        )
        == 1
    )
    saves = page.evaluate("dailyFixture.saves.length")
    page.evaluate("dailyFixture.cancelPicker=true")
    choice.check()
    preview_k20.check_csv_preview(page, both=True, known="30,00", paired="60,00")
    summary_csv.click()
    page.wait_for_function("n=>dailyFixture.saves.length===n+1", arg=saves)
    expect(summary_csv).to_be_enabled()
    expect(summary_csv).to_be_focused()
    expect(choice).not_to_be_checked()
    preview_k20.check_csv_preview(page, both=False, known="30,00")
    assert (
        page.evaluate(
            "dailyFixture.calls.filter(c=>c.name==='native_daily_summary_csv').length"
        )
        == 1
    )
    page.evaluate("dailyFixture.cancelPicker=false")
    return active_tab


def _check_change_exports(page, active_tab):
    page.get_by_role("button", name="Анализ изменений", exact=True).first.click()
    expect(page.locator("#s2 .changes-table")).to_contain_text("60,00")
    page.locator("#s2 [data-sort]").select_option("percent")
    expect(page.locator("#s2 .changes-table")).to_contain_text("60,00")
    page.locator("#s2 [data-export-changes]").click()
    page.wait_for_function(
        "dailyFixture.calls.some(c=>c.name==='native_daily_changes_csv')"
    )
    page.get_by_role("button", name="Печать / PDF", exact=True).click()
    page.wait_for_function(
        "dailyFixture.calls.some(c=>c.name==='reference_changes_print')"
    )
    page.wait_for_function(
        "dailyFixture.prints.at(-1)?.text.includes('Синтетическая работа')"
    )
    expect(page.locator("#s2 [data-print-report]")).to_be_focused()
    printed_count = page.evaluate("dailyFixture.prints.length")
    active_tab.press("Control+p")
    page.wait_for_function(
        "n => dailyFixture.prints.length === n + 1", arg=printed_count
    )
    expect(active_tab).to_be_focused()
    assert RENAMED in page.evaluate("dailyFixture.prints.at(-1).text")
    page.locator("#referenceAdjacentHistory").click()
    expect(page.locator("#changesResults")).to_contain_text("60,00")
    page.locator("#changesResults button").filter(has_text="Скачать CSV").click()
    page.wait_for_function("dailyFixture.calls.some(c=>c.name==='unified_changes_csv')")
    page.locator("#changesResults").get_by_role(
        "button", name="Печать страницы"
    ).click()
    assert RENAMED in page.evaluate("dailyFixture.prints.at(-1).text")
    assert "60,00" in page.evaluate("dailyFixture.prints.at(-1).text")
    page.evaluate("""() => {
          const calls=dailyFixture.calls;
          const get=name=>calls.findLast(c=>c.name===name).args;
          const read=get('native_daily_changes').request;
          const changes=get('native_daily_changes_csv');
          const printed=get('reference_changes_print').dailyRequest;
          const adjacent=get('unified_changes_csv'), adjacentRead=get('unified_changes_page');
          if(JSON.stringify(read)!==JSON.stringify(changes.request)||
             JSON.stringify(read)!==JSON.stringify(printed)||
             changes.request.sort!=='percent'||changes.request.scope.data.source_id!=='b'||
             JSON.stringify(adjacent.request)!==JSON.stringify(adjacentRead.request)||
             JSON.stringify(adjacent.options)!==JSON.stringify(adjacentRead.options)||
             adjacent.dailyData.source_id!=='b')throw Error('CSV/print scopes diverged from displayed requests');
        }""")


def _check_period_comparison(page):
    page.get_by_role("button", name="Сводка", exact=True).first.click()
    page.locator('#analyticsTabs [data-section="comparison"]').click()
    page.locator('#refComparisonModes button[data-value="periods"]').click()
    expect(page.locator("#comparisonTable")).to_contain_text("60,00")
    average = page.locator(
        "#referenceComparisonTotals tr", has_text="Сумма / количество"
    )
    expect(average.locator("td").last).to_have_text("—")
    with page.expect_download() as comparison_csv:
        page.locator("#comparisonTable").get_by_role(
            "button", name="Скачать CSV страницы"
        ).first.click()
    with Path(comparison_csv.value.path()).open(
        encoding="utf-8-sig", newline=""
    ) as exported:
        comparison_rows = list(csv.reader(exported, delimiter=";"))
    assert ["Данные", RENAMED] in comparison_rows and [
        "Ревизия",
        "8",
    ] in comparison_rows
    assert any(row[:1] == ["Базовый период"] for row in comparison_rows)
    assert any(row[:1] == ["Анализируемый период"] for row in comparison_rows)
    assert any("60" in row for row in comparison_rows) and not any(
        "9000" in row for row in comparison_rows
    )


def _check_dynamics_print(page):
    page.get_by_role("button", name="Динамика периодов", exact=True).click()
    page.get_by_role("group", name="Линии", exact=True).get_by_role(
        "button", name="Подразделения"
    ).click()
    page.get_by_role("group", name="Шаг динамики").get_by_role(
        "button", name="Неделя"
    ).click()
    expect(page.locator(".period-dynamics-totals")).to_contain_text("60,00")
    page.get_by_role("button", name="Печать итогов", exact=True).click()
    page.get_by_role("button", name="Таблица точек", exact=True).click()
    page.get_by_role("button", name="Печать страницы", exact=True).click()
    printed = page.evaluate("dailyFixture.prints.slice(-2)")
    assert [doc["title"] for doc in printed] == [
        "Итоги двух интервалов",
        "Точки динамики периодов",
    ]
    for doc in printed:
        assert RENAMED in doc["text"] and "Ревизия 8" in doc["text"]
        assert (
            "Базовый период" in doc["text"]
            and "Анализируемый период" in doc["text"]
            and "Север" in doc["text"]
        )
        assert "60,00" in doc["text"] and "9000" not in doc["text"]


def _check_dynamics_csv(page):
    with page.expect_download() as pending:
        page.locator(".period-dynamics-actions button").click()
    with Path(pending.value.path()).open(encoding="utf-8-sig", newline="") as exported:
        rows = list(csv.reader(exported, delimiter=";"))
    assert ["Данные", RENAMED] in rows and ["Ревизия", "8"] in rows
    assert any("60" in row for row in rows) and not any("9000" in row for row in rows)
    assert page.evaluate("""
          () => {
            const calls=dailyFixture.calls;
            const main=calls.findLast(c=>c.name==='native_daily_changes').args.request.scope;
            const adjacent=calls.findLast(c=>c.name==='unified_changes_page'&&c.args.dailyData).args;
            const trend=calls.filter(c=>c.name==='native_daily_analysis_trends'&&c.args.request.target.kind==='organizations').slice(-2);
            return main.data.source_id==='b'&&adjacent.dailyData.source_id==='b'&&
              main.revision===adjacent.request.revision&&trend.length===2&&trend.every(c=>
                c.args.request.data.source_id==='b'&&c.args.request.revision===main.revision&&
                String(c.args.request.organizations)===String(main.organizations));
          }
        """)


def _check_missing_and_zero_reports(page, metric):
    page.evaluate("dailyFixture.missingB=true;unifiedUI.refreshWorkspace()")
    expect(metric).to_have_text("—")
    expect(page.locator("#s1 .quality-notice")).to_contain_text(
        "нет дневных отчётов от выбранного источника"
    )
    expect(page.locator(".period-dynamics-totals")).to_contain_text("Нет отчёта")
    expect(page.locator(".period-dynamics-totals")).not_to_contain_text("60,00")
    page.evaluate(
        "dailyFixture.missingB=false;dailyFixture.zeroB=true;unifiedUI.refreshWorkspace()"
    )
    expect(metric).to_have_text("0,00")
    expect(page.locator(".period-dynamics-totals")).to_contain_text("0,00")
    page.get_by_role("button", name="Печать итогов", exact=True).click()
    assert "0,00" in page.evaluate("dailyFixture.prints.at(-1).text")
    page.evaluate("dailyFixture.zeroB=false")


def _check_scoped_calendar(page, metric):
    page.evaluate("referenceDesktop.openPanel('storage')")
    page.locator('input[name="appearanceThemeChoice"][value="light"]').check()
    page.evaluate("referenceDesktop.navigate('s1')")
    page.set_viewport_size({"width": 540, "height": 900})
    _pick(page, A_NAME)
    expect(metric).to_have_text("130,00")
    page.evaluate("referenceFilters.openFilters()")
    page.locator("[data-period-selection]").select_option("month:range")
    page.locator("[data-apply-filters]").click()
    expect(metric).to_have_text("130,00")
    assert page.evaluate(
        "referenceFilters.scope.type==='day' && referenceFilters.scope.displayType==='month'"
    )
    page.evaluate("referenceDesktop.openPanel('upload')")
    page.locator("#unifiedUploadCalendar").click()
    expect(page.locator(".calendar-year-status")).to_contain_text("130,00")
    expect(page.locator(".calendar-year-status")).to_contain_text(A_NAME)
    page.locator("#unifiedUploadList").click()
    expect(page.locator("#reports")).to_contain_text("9 000,00")
    assert page.evaluate(
        "dailyFixture.calls.some(c=>c.name==='native_report_year'&&c.args.request.data.source_id==='a')"
    )


def _check_shorter_chart_result(page):
    """A shorter, empty result should not clamp the viewport above the switch."""
    page.set_viewport_size({"width": 720, "height": 980})
    year = page.evaluate("dailyFixture.year")
    common_period(page, "День", f"{year}-01-06", f"{year}-01-12", base=f"{year}-01-05")
    page.locator('#analyticsTabs [data-section="chartPanel"]').click()
    page.locator('#chartPanel [data-reference-line]').click()
    options = page.locator("#chartBreakdownLabel")
    options.locator('button[value="organizations"]').click()
    expect(page.locator("#chartsContainer svg").first).to_be_visible()
    works = options.locator('button[value="works"]')
    works.evaluate("n=>n.scrollIntoView({block:'center',behavior:'instant'})")
    before = works.bounding_box()
    works.click()
    expect(page.locator('#chartPanel [data-detail-empty]')).to_be_visible()
    expect(works).to_be_focused()
    after = works.bounding_box()
    assert abs(before["y"] - after["y"]) <= 1, (before, after)


def _check_daily_summary(page):
    metric = _check_saved_reports(page)
    _check_late_summary_and_trend(page, metric)
    active_tab = _check_summary_exports(page, metric)
    _check_change_exports(page, active_tab)
    _check_period_comparison(page)
    _check_dynamics_print(page)
    _check_dynamics_csv(page)
    _check_missing_and_zero_reports(page, metric)
    _check_scoped_calendar(page, metric)


def _check_structure_detail(page, panel, first, second):
    panel.get_by_role("button", name="Скачать CSV", exact=True).first.click()
    page.wait_for_function(
        "dailyFixture.calls.some(c=>c.name==='reference_detail_csv'&&c.args.payload.section==='structure')"
    )
    exported = page.evaluate(
        "dailyFixture.calls.findLast(c=>c.name==='reference_detail_csv').args.payload"
    )
    assert (
        exported["dailyData"] == {"source_id": "b"}
        and exported["section"] == "structure"
    ), exported
    request = page.evaluate(
        'dailyFixture.calls.findLast(c=>c.name==="native_daily_structure").args.request'
    )
    assert request["data"] == {"source_id": "b"} and request["revision"] == 7, request
    assert request["base"] == {"from": first, "to": first}, request
    assert request["current"] == {"from": second, "to": second}, request
    panel.get_by_role("button", name="Синтетическая работа", exact=True).click()
    expect(page.locator("#analyticsDetailContent")).to_contain_text("Динамика за")
    trend = page.evaluate(
        'dailyFixture.calls.findLast(c=>c.name==="native_daily_analysis_trends").args.request'
    )
    assert trend["data"] == {"source_id": "b"} and trend["range"] == {
        "from": first,
        "to": second,
    }, trend
    page.locator("#closeAnalyticsDetails").click()


def _check_missing_structure(page, panel):
    _pick(page, "Общий итог")
    page.evaluate("dailyFixture.unknownStructureBase=true")
    _pick(page, B_NAME)
    expect(panel).to_contain_text("Итог: 60,00")
    expect(panel).to_contain_text("За базовый период нет доступных значений.")
    expect(panel.get_by_role("columnheader", name="Значение раньше")).to_have_count(0)
    page.evaluate(
        "name=>{dailyFixture.b=name;return unifiedUI.refreshWorkspace()}", RENAMED
    )
    expect(page.locator("#referenceData")).to_have_text(RENAMED)
    expect(panel).to_contain_text("Итог: 60,00")
    _pick(page, "Общий итог")
    page.evaluate("dailyFixture.missingB=true")
    _pick(page, RENAMED)
    expect(page.locator('[data-detail-empty="structurePanel"]')).to_be_visible()
    expect(panel).not_to_contain_text("Итог: 0,00")
    expect(panel).not_to_contain_text("Итог: 190,00")
    _pick(page, "Общий итог")
    expect(panel).to_contain_text("Итог: 190,00")


def _check_structure(page):
    page.set_viewport_size({"width": 1200, "height": 920})
    page.evaluate(
        "([a,b])=>{dailyFixture.a=a;dailyFixture.b=b;return unifiedUI.refreshWorkspace()}",
        [A_NAME, B_NAME],
    )
    page.locator('#analyticsTabs [data-section="structurePanel"]').click()
    first, second = page.evaluate(
        "[dailyFixture.year+'-01-05',dailyFixture.year+'-01-12']"
    )
    common_period(page, "День", second, base=first)
    page.locator('#structureScopeButtons [data-value="all"]').click()
    page.locator('#structureMetricButtons [data-value="amount"]').click()
    panel = page.locator("#structureResults")
    expect(panel).to_contain_text("Итог: 190,00")
    _pick(page, A_NAME)
    expect(panel).to_contain_text("Итог: 130,00")
    expect(panel.get_by_role("button", name="Скачать CSV", exact=True)).to_be_visible()
    _pick(page, "Общий итог")
    expect(panel).to_contain_text("Итог: 190,00")
    page.evaluate("dailyFixture.holdStructure=true")
    _pick(page, A_NAME)
    page.wait_for_function('typeof dailyFixture.heldStructure === "function"')
    expect(panel).not_to_contain_text("190,00")
    _pick(page, B_NAME)
    expect(panel).to_contain_text("Итог: 60,00")
    page.evaluate("dailyFixture.heldStructure()")
    expect(panel).to_contain_text("Итог: 60,00")
    expect(panel).not_to_contain_text("130,00")
    _check_structure_detail(page, panel, first, second)
    _check_missing_structure(page, panel)
    return first, second


def _check_deviation_scope(page, amount_table, second):
    request = page.evaluate(
        'dailyFixture.calls.findLast(c=>c.name==="unified_pattern_page").args'
    )
    assert (
        request["dailyData"] == {"source_id": "b"}
        and request["request"]["revision"] == 7
    ), request
    assert (
        request["request"]["query"]["from"]
        == request["request"]["query"]["to"]
        == second
    ), request
    assert request["options"]["range_window"] and not request["options"].get(
        "baseline"
    ), request
    amount_table.get_by_role("button", name="Синтетическая работа", exact=True).click()
    expect(page.locator("#analyticsDetailContent")).to_contain_text("Динамика за")
    trend = page.evaluate(
        'dailyFixture.calls.findLast(c=>c.name==="native_daily_analysis_trends").args.request'
    )
    assert trend["data"] == {"source_id": "b"} and trend["range"]["to"] == second, trend
    assert trend["range"]["from"].endswith("-01-08"), trend
    page.locator("#closeAnalyticsDetails").click()


def _check_deviations(page, second):
    page.evaluate("dailyFixture.missingB=false")
    page.locator('#analyticsTabs [data-section="usualPanel"]').click()
    result = page.locator("#usualResults")
    coverage = page.locator("#usualCoverage")
    amount_table = result.locator(".metric-table").filter(
        has=page.get_by_role("heading", name="Сумма", exact=True)
    )
    current = (
        amount_table.get_by_role("row", name="Итого по выбранным работам", exact=False)
        .locator("td")
        .nth(2)
    )
    expect(current).to_have_text("190,00")
    _pick(page, A_NAME)
    expect(current).to_have_text("130,00")
    expect(coverage).to_contain_text("4 из 4")
    expect(coverage).to_contain_text("В некоторых строках сумма не указана")
    expect(amount_table).to_contain_text("Необычно выше")
    _pick(page, "Общий итог")
    expect(current).to_have_text("190,00")
    page.evaluate("dailyFixture.holdDeviations=true")
    _pick(page, A_NAME)
    page.wait_for_function('typeof dailyFixture.heldDeviations === "function"')
    expect(result).not_to_contain_text("190,00")
    expect(coverage).not_to_contain_text("4 из 4")
    _pick(page, RENAMED)
    expect(current).to_have_text("60,00")
    expect(coverage).to_contain_text("2 из 4")
    expect(coverage).to_contain_text("Анализируемый интервал неполон")
    expect(coverage).not_to_contain_text("В некоторых строках сумма не указана")
    expect(amount_table).to_contain_text("Необычно ниже")
    page.evaluate("dailyFixture.heldDeviations()")
    expect(current).to_have_text("60,00")
    _check_deviation_scope(page, amount_table, second)
    page.locator("#usualPercent").fill("50")
    expect(amount_table).to_contain_text("Обычный уровень")
    page.locator("#usualMetrics").get_by_role(
        "checkbox", name="Сумма", exact=True
    ).uncheck()
    expect(amount_table).to_have_count(0)
    page.locator("#usualMetrics").get_by_role(
        "checkbox", name="Сумма", exact=True
    ).check()
    expect(current).to_have_text("60,00")
    result.get_by_role("button", name="Скачать CSV", exact=True).first.click()
    page.wait_for_function(
        "dailyFixture.calls.some(c=>c.name==='reference_detail_csv'&&c.args.payload.section==='usual')"
    )
    exported = page.evaluate(
        "dailyFixture.calls.findLast(c=>c.name==='reference_detail_csv').args.payload"
    )
    assert (
        exported["dailyData"] == {"source_id": "b"} and exported["section"] == "usual"
    ), exported
    expect(
        result.get_by_role("button", name="Печать текущей страницы", exact=True)
    ).to_have_count(0)
    _pick(page, "Общий итог")
    page.evaluate("dailyFixture.missingB=true")
    _pick(page, RENAMED)
    expect(current).to_have_text("—")
    expect(amount_table).to_contain_text("Недостаточно данных")
    _pick(page, "Общий итог")
    expect(current).to_have_text("190,00")


def _check_frequency_export(page, frequency, coverage, first, second):
    request = page.evaluate(
        'dailyFixture.calls.findLast(c=>c.name==="unified_pattern_page"&&c.args.mode==="regularity").args'
    )
    assert (
        request["dailyData"] == {"source_id": "b"}
        and request["request"]["revision"] == 7
    ), request
    assert request["options"]["baseline"] == {"from": first, "to": first}, request
    assert (
        request["request"]["query"]["from"]
        == request["request"]["query"]["to"]
        == second
    ), request
    expect(coverage).to_contain_text("Строка с неизвестной суммой")
    frequency.get_by_role("button", name="Скачать CSV", exact=True).first.click()
    page.wait_for_function(
        "dailyFixture.calls.some(c=>c.name==='reference_detail_csv'&&c.args.payload.section==='regularity')"
    )
    exported = page.evaluate(
        "dailyFixture.calls.findLast(c=>c.name==='reference_detail_csv').args.payload"
    )
    assert (
        exported["dailyData"] == {"source_id": "b"}
        and exported["section"] == "regularity"
    ), exported
    expect(
        frequency.get_by_role("button", name="Печать текущей страницы", exact=True)
    ).to_have_count(0)


def _check_frequency(page, first, second):
    page.locator('#analyticsTabs [data-section="regularityPanel"]').click()
    common_period(page, "День", second, base=first)
    frequency = page.locator("#regularityResults")
    coverage = page.locator("#regularityCoverage")
    row = frequency.locator("tbody tr")
    expect(row.locator("td").nth(2)).to_have_text("100,0%")
    expect(row.locator("td").nth(4)).to_have_text("100,0%")
    _pick(page, A_NAME)
    expect(row.locator("td").nth(2)).to_have_text("100,0%")
    expect(row.locator("td").nth(4)).to_have_text("0,0%")
    _pick(page, "Общий итог")
    expect(row.locator("td").nth(4)).to_have_text("100,0%")
    page.evaluate("dailyFixture.holdFrequency=true")
    _pick(page, A_NAME)
    page.wait_for_function('typeof dailyFixture.heldFrequency === "function"')
    expect(frequency).not_to_contain_text("100,0%")
    expect(coverage).not_to_contain_text("Периодов с отчётами:")
    _pick(page, RENAMED)
    expect(row.locator("td").nth(1)).to_have_text("0")
    expect(row.locator("td").nth(2)).to_have_text("0,0%")
    expect(row.locator("td").nth(4)).to_have_text("100,0%")
    page.evaluate("dailyFixture.heldFrequency()")
    expect(row.locator("td").nth(2)).to_have_text("0,0%")
    _check_frequency_export(page, frequency, coverage, first, second)
    row.get_by_role(
        "button",
        name="Работа с длинным названием для монтажа оборудования и проверки единиц, м",
        exact=True,
    ).click()
    expect(page.locator("#analyticsDetailContent")).to_contain_text("Динамика за")
    trend = page.evaluate(
        'dailyFixture.calls.findLast(c=>c.name==="native_daily_analysis_trends").args.request'
    )
    assert trend["data"] == {"source_id": "b"} and trend["range"] == {
        "from": first,
        "to": second,
    }, trend
    page.locator("#closeAnalyticsDetails").click()
    following = page.evaluate("dailyFixture.year+'-01-13'")
    common_period(page, "День", following, base=first)
    expect(row.locator("td").nth(1)).to_have_text("—")
    expect(row.locator("td").nth(2)).to_have_text("—")
    expect(coverage).to_contain_text("Периодов с отчётами: 0 из 1")
    expect(coverage).to_contain_text("Анализируемый интервал неполон")
    _pick(page, "Общий итог")
    expect(row.locator("td").nth(2)).to_have_text("100,0%")


def _check_pending_source(page):
    amount = page.locator("#s1 .metric-value").first
    expect(amount).to_have_text("190,00")
    choose_data(page, "Общий итог")
    page.evaluate("dailyFixture.delayPeriods=true")
    choose_data(page, "A")
    assert page.evaluate("dailyFixture.applyPending")
    expect(amount).to_have_text("130,00")
    choose_data(page, "A")
    choose_data(page, "B", keyboard=False)
    expect(amount).to_have_text("60,00")


def _check_personal_sources(page):
    expect(page.locator("#referenceData")).to_be_enabled()
    expect(page.locator("#referenceData")).to_have_text("Общий итог")
    expect(page.locator("#s1 .metric-value").first).to_have_text("190,00")
    _pick(page, "A")
    expect(page.locator("#s1 .metric-value").first).to_have_text("130,00")
    _pick(page, "B")
    expect(page.locator("#s1 .metric-value").first).to_have_text("60,00")
    request = page.evaluate(
        'dailyFixture.calls.findLast(c=>c.name==="native_daily_bounds").args'
    )
    assert request["request"]["data"] == {"source_id": "b"}, request
    assert request["workspaceToken"] == "daily-workspace", request


def _check_personal_analytics(page):
    page.locator('#analyticsTabs [data-section="structurePanel"]').click()
    expect(page.locator("#structureResults")).to_contain_text("Итог: 190,00")
    assert page.evaluate(
        "!dailyFixture.calls.some(c=>c.name==='native_daily_structure')"
    )
    page.locator('#analyticsTabs [data-section="usualPanel"]').click()
    expect(page.locator("#usualResults")).to_contain_text("190,00")
    assert page.evaluate(
        "dailyFixture.calls.some(c=>c.name==='unified_pattern_page'&&!c.args.dailyData)"
    )
    page.locator('#analyticsTabs [data-section="regularityPanel"]').click()
    expect(
        page.locator("#regularityResults tbody tr").locator("td").nth(2)
    ).to_have_text("100,0%")
    assert page.evaluate(
        "dailyFixture.calls.some(c=>c.name==='unified_pattern_page'&&c.args.mode==='regularity'&&!c.args.dailyData)"
    )


def _check_empty_reports(page):
    note = page.locator("#summaryWeeklyReports")
    expect(note).to_contain_text("Дневных отчётов пока нет")
    note.get_by_role("button", name="Открыть список отчётов").click()
    expect(page.locator("#unifiedSavedReports")).to_be_visible()
    expect(page.locator("#reports")).to_contain_text("9 000,00")
    expect(page.locator("#reports")).to_contain_text("80 000,00")
    page.get_by_role("button", name="Сводка", exact=True).first.click()
    expect(page.locator("#s1 .metric-value").first).to_be_visible()
    expect(page.locator("#s1 .metric-value").first).to_have_text("—")
    assert page.evaluate(
        "referenceFilters.scope.type==='day' && referenceFilters.scope.source==='daily'"
    )
    page.locator("#refImport").click()
    expect(page.locator("#unifiedUploadImport")).to_have_attribute(
        "aria-pressed", "true"
    )
    page.locator("#uploadSourceFile").click()
    expect(page.locator("#excelFile")).to_be_attached()
    page.locator("#uploadSourceFolder").click()
    expect(page.locator("#sourceFolderRefresh")).to_be_visible()


def _check_single_source(page, mode):
    expect(page.locator("#referenceData")).to_be_disabled()
    expect(page.locator("#referenceData")).to_have_text("Общий итог")
    expect(page.locator("#s1 .metric-value").first).to_have_text(
        "—" if mode == "empty" else "190,00"
    )
    assert page.evaluate(
        "!dailyFixture.calls.some(c=>c.name.startsWith('native_daily_')||c.name==='native_parts_import_sources')"
    )
    if mode == "personal":
        _check_personal_analytics(page)
    if mode == "empty":
        _check_empty_reports(page)


def run():
    with tempfile.TemporaryDirectory() as prepared, sync_playwright() as playwright:
        web = Path(prepared).resolve()
        subprocess.run(
            [
                "node",
                "-e",
                'require("./tauri/prepare.cjs").prepare({output:process.argv[1]})',
                prepared,
            ],
            cwd=ROOT,
            check=True,
        )
        browser = playwright.chromium.launch(
            executable_path=os.environ.get("ANALIZ_QA_BROWSER")
            or shutil.which("chromium")
        )
        with closing(_open_page(browser, web, "parts")) as page:
            _check_source_preset(page)

        with closing(_open_page(browser, web, "parts")) as page:
            _check_pending_source(page)

        with closing(_open_page(browser, web, "parts")) as page:
            _check_shorter_chart_result(page)

        with closing(_open_page(browser, web, "parts")) as page:
            _check_daily_summary(page)

        with closing(_open_page(browser, web, "personal-parts")) as page:
            _check_k20_pdf(page, web)
            _check_k20_csv_choice(page)

        with closing(_open_page(browser, web, "parts")) as page:
            first, second = _check_structure(page)
            _check_deviations(page, second)
            _check_frequency(page, first, second)

        with closing(_open_page(browser, web, "personal-parts")) as page:
            _check_personal_sources(page)

        for mode in ("personal", "legacy", "empty"):
            with closing(_open_page(browser, web, mode)) as page:
                _check_single_source(page, mode)
        print(
            "Chromium passed: 190/130/60, saved source details with zero and missing part, "
            "stale summary and chart A, paired comparison and partial average, "
            "native CSV/print request parity, stale and cancelled saves, two dynamics print actions and CSV, "
            "missing reports, adjacent changes, separate 9000, scoped calendar, personal v6, and both legacy modes, "
            "source-specific composition, deviations and frequency, late A, missing B, unknown baseline, and work history."
        )


if __name__ == "__main__":
    run()
