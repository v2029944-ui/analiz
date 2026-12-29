'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const mount=require('./reports-fixture.cjs');
const calendar=require('../../tests/fixtures/report-calendar.js');
const flush=()=>new Promise(resolve=>setImmediate(resolve));
function clock(){
 let now=0,id=0;
 const tasks=new Map();
 return {
  setTimeout(fn,ms){tasks.set(++id,{fn,due:now+ms});return id;},
  clearTimeout(key){tasks.delete(key);},
  async tick(ms){
   now+=ms;
   for(const [key,job]of [...tasks])if(tasks.has(key)&&job.due<=now){
    tasks.delete(key);job.fn();
   }
   await flush();
  }
 };
}
const issue={kind:'invalid',reason:'тест',report_id:'row1',organization:'Парк'};
const page={issues:[issue],total:1,counts:{invalid:1}};
const report={id:'r1',start:'2024-01-01',end:'2024-01-01',report_type:'day',rows:1,amount:2,warnings:0,organizations:1};
const press=input=>input.fire('keydown',{key:'Enter'});
const inputValue=(input,value)=>{input.value=value;return input.fire('input');};

for(const id of ['qualitySearch','qualityReportSource'])test(id+' coalesces typing, IME and paste, Enter and clear are immediate',async()=>{
 const time=clock(),calls=[],field=id==='qualitySearch'?'search':'source';
 const {nodes:n}=mount({unifiedQualityPage:async(rev,f,offset)=>{calls.push([f[field],offset]);return page;}},time);
 await n.unifiedUploadQuality.click();calls.length=0;
 for(const char of 'ремонт'){await inputValue(n[id],n[id].value+char);await time.tick(18);}
 await time.tick(160);assert.deepEqual(calls,[]);
 await time.tick(70);assert.deepEqual(calls,[['ремонт',0]]);
 await n[id].fire('compositionstart');
 await inputValue(n[id],'ра');await press(n[id]);await time.tick(300);assert.equal(calls.length,1);
 n[id].value='работа';await n[id].fire('compositionend');await n[id].fire('input');
 await time.tick(250);assert.deepEqual(calls.at(-1),['работа',0]);
 await inputValue(n[id],'вставка');await press(n[id]);await press(n[id]);await flush();
 assert.deepEqual(calls.at(-1),['вставка',0]);await time.tick(300);assert.equal(calls.length,3);
 await inputValue(n[id],'');assert.deepEqual(calls.at(-1),[null,0]);
 await time.tick(300);assert.equal(calls.length,4);
});

test('typing revokes a prior page and a pending CSV destination immediately, switching tabs cancels the scheduled read',async()=>{
 const time=clock(),reads=[],writes=[];
 let resolve;
 const {nodes:n,window,view}=mount({
  unifiedQualityPage:async(rev,f,offset)=>{reads.push([f.search,offset]);return {...page,total:51};},
  chooseCsvPath:()=>new Promise(done=>resolve=done),unifiedQualityCsv:async()=>writes.push(true)
 },time);
 await n.unifiedUploadQuality.click();await n.qualityTable.scrollWindow.go(1);
 const pager=n.qualityTable.scrollWindow,exporting=n.qualityExportCsv.click();await flush();
 await inputValue(n.qualitySearch,'изменено');
 assert.equal(pager.go(0),false);
 resolve('test.csv');await exporting;assert.deepEqual(writes,[]);
 await n.unifiedUploadImport.click();await time.tick(500);
 assert.deepEqual(reads,[[null,0],[null,50]]);
 await n.unifiedUploadQuality.click();assert.deepEqual(reads.at(-1),['изменено',0]);
 await inputValue(n.qualitySearch,'ещё');await view('groups');await time.tick(300);assert.equal(reads.length,3);
 await view('upload');assert.deepEqual(reads.at(-1),['ещё',0]);
 window.referenceDesktop={openPanel:key=>void Promise.resolve().then(()=>view(key))};
 await window.unifiedReports.openImport();assert.equal(n.unifiedUploadImport.attrs['aria-pressed'],'true');
});

test('period continuation never hides a ready page, retry is possible on failure and old data cannot replace new conditions',async()=>{
 const calls=[],time=clock(),late=[];
 const {nodes:n}=mount({unifiedQualityPage:async(_rev,f,offset,limit)=>{
  calls.push([f.search,f.periods_after,offset,limit]);
  if(f.periods_after)return new Promise((resolve,reject)=>late.push({resolve,reject}));
  return {...page,total:f.search?2:51,periods:{'day:2024-01':2147483647,'day:2024-02':536870911},next_period:'day:2024-02'};
 }},time);
 await n.unifiedUploadQuality.click();await time.tick(250);
 assert.equal(n.qualityTable.children.length,1);assert.equal(n.qualityTable.scrollWindow.total,51);
 assert.match(n.qualityPeriodHint.textContent,/Загрузка/);
 assert.deepEqual(calls,[[null,'',0,50],[null,'day:2024-02',0,50]]);
 late.shift().reject(Error('temporarily unavailable'));await flush();
 assert.match(n.qualityPeriodHint.textContent,/Не удалось/);
 assert.equal(n.qualityTable.scrollWindow.total,51);
 const retry=n.qualityPeriodHint.parentElement.children.find(el=>el.textContent==='Повторить загрузку периодов');
 assert.equal(retry.hidden,false);await retry.click();
 const old=late.shift();
 await inputValue(n.qualitySearch,'ремонт');await time.tick(250);
 late.shift().resolve({periods:{'day:2024-03':1}});await flush();
 assert.equal(n.qualityPeriod.children.length,62);assert.equal(n.qualityTable.scrollWindow.total,2);
 old.resolve({periods:{'day:1999-01':1}});await flush();
 assert.equal(n.qualityPeriod.children.at(-1).value,'day:2024-03-01');
 assert.equal(n.qualityPeriodHint.textContent,'');
 assert.equal(n.qualityPeriod.children.length,62);assert.equal(n.qualityTable.scrollWindow.total,2);
});

test('workbook quality serializes scans and executes only the latest valid input after a slow preview',async()=>{
 let finish;
 const reads=[],time=clock(),{nodes:n}=mount({
  chooseWideXlsx:async()=>'/example.xlsx',
  nativePreviewQualityPage:async q=>{
   reads.push(q.filter.search);
   return reads.length===1?new Promise(done=>finish=done):page;
  }
 },time);
 await n.excelFile.click();n.importWeek.value='2024-01-01';await n.inspectFile.click();
 n.qualitySource.value='pending';const opened=n.unifiedUploadQuality.click();await flush();
 await inputValue(n.qualitySearch,'замена');await time.tick(250);
 await inputValue(n.qualitySearch,'ремонт');await time.tick(250);
 assert.deepEqual(reads,[null]);finish({...page,total:17});await opened;await flush();
 assert.deepEqual(reads,[null,'ремонт']);assert.equal(n.qualityTable.scrollWindow.total,1);
});

test('warm tabs and parallel opens avoid duplicate reads and retain details, explicit refresh still reloads',async()=>{
 const reads=[],pending=[],{window,nodes:n,snapshot,view}=mount({
  nativeReportYear:async({year})=>{reads.push('year');return calendar(year);},
  unifiedQualityPage:async()=>{reads.push('quality');return page;},
  managementReportWindow:async()=>{reads.push('list');return new Promise(done=>pending.push(done));},
  managementReportSummary:async()=>{reads.push('summary');return {reports:1};},
  managementReportRowsWindow:async()=>({total_rows:0,rows:[]})
 });
 const first=n.unifiedUploadList.click(),second=n.unifiedUploadList.click();
 assert.deepEqual(reads,['list','summary']);
 pending.shift()({rows:[report],total_rows:1});await Promise.all([first,second]);
 const viewport=n.reports.children[0],open=viewport.querySelectorAll('button').find(b=>b.textContent==='Открыть');
 viewport.scrollLeft=23;viewport.scrollTop=17;window.scrollX=0;window.scrollY=96;
 window.scrollTo=(_x,y)=>window.scrollY=y;
 await open.click();viewport.scrollLeft=viewport.scrollTop=0;
 await n.unifiedUploadList.click();assert.equal(n.unifiedReportRows.hidden,false);
 assert.equal(n.unifiedSavedReports.hidden,true);
 assert.ok(window.unifiedReports.closeReportRows());assert.equal(open.focused,true);
 assert.deepEqual([viewport.scrollTop,viewport.scrollLeft,window.scrollY],[17,23,96]);
 await n.unifiedUploadCalendar.click();const month=n.reportCalendar.children[0];await month.click();
 await n.unifiedUploadCalendar.click();assert.equal(month.attrs['aria-expanded'],'true');
 await n.unifiedUploadQuality.click();
 const issueLink=n.qualityTable.querySelectorAll('button').find(b=>b.className==='quality-issue-link');
 await issueLink.click();await n.unifiedUploadQuality.click();assert.equal(n.qualityIssueDetail.hidden,false);
 await n.qualityIssueDetail.querySelectorAll('button').find(b=>b.textContent==='К контролю качества').click();
 assert.equal(issueLink.focused,true);
 await view('groups');await view('upload');
 assert.equal(n.unifiedUploadQuality.attrs['aria-pressed'],'true');
 assert.deepEqual(reads,['list','summary','year','quality']);
 await window.unifiedReports.refresh();assert.equal(reads.length,5);
 snapshot();await flush();assert.equal(reads.length,6);
});

test('the scoped calendar month shortcut opens the saved list once and passes the actual opener',async()=>{
 const calls=[],{window,nodes:n}=mount({
  managementReportWindow:async()=>{calls.push('list');return {rows:[report],total_rows:1};}
 });
 window.sharedWorkspace={state:{daily_source_filters:true,available:true,workspace_token:'one'}};
 window.referenceDesktop={openPanel:(panel,opener)=>calls.push([panel,opener])};
 window.unifiedReports.refreshCalendarScope({revision:1,workspaceToken:'one',data:{source_id:'А'},organizations:['A']});
 await n.unifiedUploadCalendar.click();await n.reportCalendar.children[0].click();
 const link=n.calendarDetails.querySelectorAll('button').find(b=>b.textContent==='Открыть список сохранённых отчётов');
 assert.ok(link);await link.fire('click',{currentTarget:link});
 assert.deepEqual(calls,[['upload',link],'list']);
 assert.equal(n.unifiedSavedReports.hidden,false);
 assert.ok(n.reports.querySelectorAll('button').some(b=>b.textContent==='Открыть'));
});

test('calendar uses exact scope, coalesces identical pending reads and refreshes hidden selection only on return',async()=>{
 const reads=[],resolvers=[],time=clock();
 const {window,nodes:n,view}=mount({nativeReportYear:({year,data,organizations})=>new Promise(done=>{
  reads.push([year,data.source_id,organizations]);resolvers.push(()=>done(calendar(year)));
 })},time);
 window.sharedWorkspace={state:{daily_source_filters:true,available:true,workspace_token:'one'}};
 const api=window.unifiedReports,scope={revision:1,workspaceToken:'one',data:{source_id:null},organizations:['A']};
 api.refreshCalendarScope(scope);
 const first=n.unifiedUploadCalendar.click();api.refreshCalendarScope({...scope,metric:'amount'});
 assert.equal(reads.length,1);resolvers.shift()();await first;
 assert.equal(n.reportCalendar.children.length,12);assert.equal(n.reportCalendar.attrs['aria-busy'],'false');
 api.refreshCalendarScope({...scope,organizations:['A'],metric:'count'});await n.unifiedUploadCalendar.click();
 assert.equal(reads.length,1);
 await view('groups');api.refreshCalendarScope({...scope,organizations:['B']});assert.equal(reads.length,1);
 const back=view('upload');await flush();assert.deepEqual(reads.at(-1)[2],['B']);
 resolvers.shift()();await back;
 window.sharedWorkspace.state.workspace_token='two';
 api.refreshCalendarScope({...scope,workspaceToken:'two',data:{source_id:'Б'}});
 assert.equal(reads.length,3);assert.equal(reads.at(-1)[1],'Б');resolvers.shift()();await flush();
 await n.calendarNext.click();await flush();
 assert.equal(reads.length,4);assert.equal(reads.at(-1)[0],reads[0][0]+1);
 resolvers.shift()();await flush();
});

test('calendar warms neighbours serially, joins an unfinished read and evicts years outside the window',async()=>{
 const time=clock(),calls=[];
 let complete;
 const {nodes:n}=mount({nativeReportYear:async({year})=>{
  calls.push(year);
  if(calls.length===2)await new Promise(done=>complete=done);
  return calendar(year);
 }},time);
 await n.unifiedUploadCalendar.click();
 const initial=calls[0],grid=n.reportCalendar,first=grid.children[0];
 await n.calendarNext.fire('pointerenter');await time.tick(80);
 assert.deepEqual(calls,[initial,initial+1]);
 assert.equal(grid.inert,false);assert.equal(grid.children[0],first);
 await n.calendarNext.click();await time.tick(400);
 assert.equal(grid.inert,true);assert.equal(grid.children[0],first);
 assert.equal(calls.length,2);
 complete();await flush();
 assert.equal(grid.children[0].dataset.month,(initial+1)+'-01');
 assert.equal(grid.inert,false);
 await time.tick(400);
 assert.deepEqual(calls,[initial,initial+1,initial+2]);
 await n.calendarPrev.click();
 assert.equal(grid.children[0].dataset.month,initial+'-01');
 assert.equal(calls.length,3);
 await time.tick(400);
 assert.deepEqual(calls,[initial,initial+1,initial+2,initial-1]);
 await n.calendarNext.click();await n.calendarNext.click();await flush();
 assert.deepEqual(calls,[initial,initial+1,initial+2,initial-1,initial+2]);
});

test('fast calendar arrows retain only the matching year and ignore late replies, even after going back',async()=>{
 const time=clock(),pending=[];
 let initial;
 const {nodes:n}=mount({nativeReportYear:({year},signal)=>{
  if(!initial){initial=year;return Promise.resolve(calendar(year));}
  return new Promise(done=>pending.push({year,signal,finish:()=>done(calendar(year))}));
 }},time);
 await n.unifiedUploadCalendar.click();
 const grid=n.reportCalendar;
 await n.calendarNext.click();await n.calendarNext.click();
 assert.deepEqual(pending.map(p=>p.year),[initial+1,initial+2]);
 assert.equal(pending[0].signal.aborted,true);
 assert.equal(grid.children[0].dataset.month,initial+'-01');
 assert.equal(n.calendarRange.textContent,initial+' год');
 pending[1].finish();await flush();pending[0].finish();await flush();
 assert.equal(grid.children[11].dataset.month,(initial+2)+'-12');
 assert.equal(n.calendarRange.textContent,(initial+2)+' год');
 await n.calendarPrev.click();assert.equal(pending.length,3);
 await n.calendarNext.click();
 assert.ok(pending[2].signal.aborted);pending[2].finish();await flush();
 assert.equal(grid.children[0].dataset.month,(initial+2)+'-01');
 assert.equal(grid.attrs['aria-busy'],'false');
});

test('calendar never carries a warmed result across a new snapshot, user filter or workspace',async()=>{
 const time=clock(),calls=[];
 const {nodes:n,window,snapshot}=mount({nativeReportYear:async({year,data,organizations})=>{
  calls.push([year,data.source_id,organizations[0]]);
  return calendar(year);
 }},time);
 const api=window.unifiedReports;
 const w={available:true,mode:'personal',workspace_token:'one',daily_source_filters:true};
 window.sharedWorkspace={state:w};
 const scope={revision:1,workspaceToken:'one',data:{source_id:'a'},dataLabel:'A',organizations:['A']};
 api.refreshCalendarScope(scope);await n.unifiedUploadCalendar.click();
 const first=calls[0][0];await time.tick(400);
 assert.deepEqual(calls.map(r=>r[0]),[first,first-1,first+1]);
 api.refreshCalendarScope({...scope,metric:'count'});
 await n.calendarNext.click();
 assert.equal(calls.length,3);
 snapshot();await flush();await n.calendarPrev.click();await flush();
 assert.deepEqual(calls.slice(-2),[[first+1,'a','A'],[first,'a','A']]);
 await time.tick(400);
 api.refreshCalendarScope({...scope,organizations:['B']});
 assert.equal(n.reportCalendar.children.length,0);
 await flush();await n.calendarPrev.click();await flush();
 assert.deepEqual(calls.slice(-2),[[first,'a','B'],[first-1,'a','B']]);
 await time.tick(400);
 api.refreshCalendarScope({...scope,data:{source_id:'b'},organizations:['B']});
 await flush();await n.calendarNext.click();await flush();
 assert.deepEqual(calls.slice(-2),[[first-1,'b','B'],[first,'b','B']]);
 await time.tick(400);const count=calls.length;
 w.workspace_token='two';
 api.refreshCalendarScope({...scope,workspaceToken:'two',data:{source_id:'b'},organizations:['B']});
 await flush();await n.calendarNext.click();await flush();
 assert.equal(calls.length,count+2);
});

for(const change of ['workspace','snapshot'])test('a pending calendar change clears the old year when losing its '+change,async()=>{
 const time=clock(),calls=[];
 let finish;
 const {nodes:n,window,snapshot}=mount({nativeReportYear:async({year})=>{
  calls.push(year);
  if(calls.length===2)await new Promise(done=>finish=done);
  return calendar(year);
 }},time);
 window.sharedWorkspace={state:{available:true,mode:'shared',workspace_token:'a',generation:10}};
 await n.unifiedUploadCalendar.click();await n.calendarNext.click();await time.tick(230);
 const grid=n.reportCalendar,status=n.calendarRange.parentElement.children.at(-1);
 assert.equal(grid.inert,true);assert.equal(grid.children.length,12);
 assert.equal(grid.dataset.loadingYear,String(calls[0]+1));
 assert.doesNotMatch(status.textContent,/Загружаем/);
 if(change==='workspace')window.sharedWorkspace.state.workspace_token='b';
 else{window.unifiedUI.revision=null;snapshot(null);}
 finish();await flush();
 assert.equal(grid.children.length,0);assert.equal(grid.inert,false);
 assert.equal(grid.attrs['aria-busy'],'false');assert.equal(grid.dataset.loadingYear,undefined);
 assert.doesNotMatch(status.textContent,/Загружаем|Дневные/);
 window.unifiedUI.revision=1;
 await n.unifiedUploadCalendar.click();
 assert.deepEqual(calls,[calls[0],calls[0]+1,calls[0]+1]);
 assert.equal(grid.children[0].dataset.month,(calls[0]+1)+'-01');
});

test('a shared calendar verifies the revision before revealing a cached year',async()=>{
 const time=clock(),calls=[];
 let finish;
 const {nodes:n,window}=mount({
  nativeReportYear:async({year})=>{calls.push(year);return calendar(year);},
  nativeRevision:()=>new Promise(done=>finish=done)
 },time);
 window.sharedWorkspace={state:{available:true,mode:'shared',workspace_token:'a',generation:10}};
 await n.unifiedUploadCalendar.click();await time.tick(400);
 const first=calls[0],grid=n.reportCalendar;
 await n.calendarNext.click();
 assert.equal(grid.inert,true);assert.equal(grid.children[0].dataset.month,first+'-01');
 finish(1);await flush();
 assert.equal(grid.children[0].dataset.month,(first+1)+'-01');assert.equal(calls.length,3);
 await n.calendarPrev.click();finish(2);await flush();
 assert.equal(grid.children.length,0);assert.equal(grid.inert,false);
 assert.match(n.calendarRange.parentElement.children.at(-1).textContent,/Общая база изменилась/);
 await n.unifiedUploadCalendar.click();assert.equal(calls.length,4);
});

test('a shared preload adopted mid-read also checks for external changes before display',async()=>{
 const time=clock(),calls=[];
 let resolve,checks=0;
 const {nodes:n,window}=mount({
  nativeReportYear:async({year})=>{
   calls.push(year);
   if(calls.length===2)await new Promise(done=>resolve=done);
   return calendar(year);
  },
  nativeRevision:async()=>{checks++;return 2;}
 },time);
 window.sharedWorkspace={state:{available:true,mode:'shared',workspace_token:'one',generation:5}};
 await n.unifiedUploadCalendar.click();await time.tick(400);
 await n.calendarPrev.click();resolve();await flush();
 assert.equal(checks,1);assert.equal(calls.length,2);
 assert.equal(n.reportCalendar.children.length,0);
 assert.match(n.calendarRange.parentElement.children.at(-1).textContent,/Общая база изменилась/);
});

test('calendar stops warming when hidden, recovers from failed preloads and rejects a wrong year',async()=>{
 const time=clock(),calls=[];
 let finish,signal;
 const {nodes:n,window,view}=mount({nativeReportYear:async({year},s)=>{
  calls.push(year);
  if(calls.length===2){signal=s;await new Promise(done=>finish=done);}
  if(calls.length===3)throw Error('предзагрузка недоступна');
  const data=calendar(year);
  if(calls.length===5)data.months[11]=calendar(year-1).months[11];
  return data;
 }},time);
 await n.unifiedUploadCalendar.click();await time.tick(400);
 await n.unifiedUploadList.click();assert.ok(signal.aborted);
 finish();await flush();await time.tick(500);
 assert.equal(calls.length,2);
 await n.unifiedUploadCalendar.click();await time.tick(400);
 assert.equal(calls.length,3);assert.equal(n.reportCalendar.children.length,12);
 assert.doesNotMatch(n.calendarRange.parentElement.children.at(-1).textContent,/недоступна/);
 await n.calendarPrev.click();await flush();assert.equal(calls.length,4);
 await n.calendarPrev.click();await flush();
 assert.equal(n.reportCalendar.children.length,0);
 assert.match(n.calendarRange.parentElement.children.at(-1).textContent,/Некорректная сводка/);
 await n.unifiedUploadCalendar.click();assert.equal(n.reportCalendar.children.length,12);
 await view('groups');await time.tick(500);assert.equal(calls.length,6);
 await view('upload');window.tauriOperations={saves:1};await time.tick(500);
 assert.equal(calls.length,6);
});

test('reopening the same filter cannot rejoin a cancelled calendar read',async()=>{
 const time=clock(),calls=[];
 const {nodes:n,window}=mount({nativeReportYear:({year},signal)=>new Promise(done=>{
  calls.push({signal,finish:()=>done(calendar(year))});
 })},time);
 window.sharedWorkspace={state:{available:true,workspace_token:'one',daily_source_filters:true}};
 const scope={revision:1,workspaceToken:'one',data:{source_id:null},organizations:['A']};
 const api=window.unifiedReports;
 api.refreshCalendarScope(scope);
 const old=n.unifiedUploadCalendar.click();
 await n.unifiedUploadList.click();
 api.refreshCalendarScope(null);api.refreshCalendarScope(scope);
 const current=n.unifiedUploadCalendar.click();
 assert.equal(calls[0].signal.aborted,true);
 assert.equal(calls.length,2);
 calls[0].finish();await old;
 assert.equal(n.reportCalendar.attrs['aria-busy'],'true');
 calls[1].finish();await current;
 assert.equal(n.reportCalendar.children.length,12);
 assert.equal(n.reportCalendar.inert,false);
});

test('calendar preloading respects both supported year boundaries',async()=>{
 const time=clock(),calls=[];
 let picker;
 const {nodes:n}=mount({nativeReportYear:async({year})=>{calls.push(year);return calendar(year);}},
  time,{open:args=>picker=args});
 await n.unifiedUploadCalendar.click();
 for(const [y,near,button] of [[1,2,n.calendarPrev],[9998,9997,n.calendarNext]]){
  await n.referenceReportYear.click();
  picker.apply(String(y).padStart(4,'0')+'-01-01');await flush();await time.tick(500);
  assert.deepEqual(calls.slice(-2),[y,near]);assert.equal(button.disabled,true);
 }
 assert.equal(calls.length,5);
});

test('workspace changes and failures never admit a stale quality result and cannot suppress retry',async()=>{
 let resolve,count=0;
 const {nodes:n,window}=mount({unifiedQualityPage:()=>{
  if(++count===1)return new Promise(r=>resolve=r);
  if(count===2)throw Error('недоступно');
  return page;
 }});
 window.sharedWorkspace={state:{workspace_token:'one',available:true}};
 const original=n.unifiedUploadQuality.click();window.sharedWorkspace.state.workspace_token='two';
 await n.unifiedUploadQuality.click();assert.match(n.qualitySummary.textContent,/недоступно/);
 await n.unifiedUploadQuality.click();resolve({...page,total:100});await original;
 assert.equal(n.qualityTable.scrollWindow.total,1);assert.equal(count,3);
});

test('a linked date range applies both boundaries to quality in one request',async()=>{
 const reads=[];let apply;
 const {nodes:n}=mount({unifiedQualityPage:async(_rev,f)=>{reads.push([f.from,f.to]);return page;}},undefined,{
  bindRange(from,to,done){apply=(a,b)=>{from.value=a;to.value=b;done();};}
 });
 await n.unifiedUploadQuality.click();reads.length=0;
 apply('2024-01-01','2024-03-31');await flush();
 assert.deepEqual(reads,[['2024-01-01','2024-03-31']]);
});

test('quality filter buttons clear one condition, reset the page and return keyboard focus',async()=>{
 const reads=[],{nodes:n}=mount({unifiedQualityPage:async(_rev,f,offset)=>{
  reads.push([f.organization,f.kind,f.sort,f.search,offset]);return {...page,total:51};
 }});
 n.qualityOrg.value='Б';n.qualityType.value='invalid';n.qualitySearch.value='ремонт';n.qualitySort.value='date-desc';
 await n.unifiedUploadQuality.click();await n.qualityTable.scrollWindow.go(1);
 const remove=label=>n.qualitySort.parentElement.parentElement.querySelectorAll('button').find(b=>b.attrs['aria-label']?.includes(label));
 await remove('Подразделение').click();await flush();
 assert.deepEqual(reads.at(-1),[null,'invalid','date-desc','ремонт',0]);assert.equal(n.qualityOrg.focused,true);
 await remove('Тип:').click();await flush();
 assert.deepEqual(reads.at(-1),[null,null,'date-desc','ремонт',0]);assert.equal(n.qualityType.focused,true);
 await remove('Сортировка').click();await flush();
 assert.deepEqual(reads.at(-1),[null,null,undefined,'ремонт',0]);assert.equal(n.qualitySort.focused,true);
});

for(const change of ['day','tab','page','same'])test('a confirmed calendar deletion still belongs to its original day, tab and page: '+change,async()=>{
 const writes=[];let finish;
 const {window,nodes:n}=mount({
  nativeReportYear:async({year})=>calendar(year),
  managementReportWindow:async(_rev,f,index)=>({rows:[{...report,id:f.from+'-'+index}],total_rows:51}),
  nativeDeleteReport:async(...args)=>writes.push(args)
 });
 window.confirm=()=>new Promise(done=>finish=done);
 await n.unifiedUploadCalendar.click();await n.reportCalendar.children[0].click();
 const day=prefix=>n.calendarDetails.querySelectorAll('button').find(b=>b.attrs['aria-label']?.startsWith(prefix));
 await day('01.01.').click();await flush();
 const action=n.calendarDayDetails.querySelectorAll('button').find(b=>b.textContent==='Удалить отчёт');
 const deleting=action.click();await flush();
 if(change==='day')await day('02.01.').click();
 if(change==='tab')await n.unifiedUploadQuality.click();
 if(change==='page')await n.calendarDayDetails.children.at(-1).scrollWindow.go(1);
 finish(true);await deleting;
 assert.equal(writes.length,change==='same'?1:0);
});

for(const destination of ['import','groups'])test('queued workbook scans stop when leaving quality for '+destination+' and resume from current conditions',async()=>{
 let finish;
 const reads=[],time=clock(),{nodes:n,view}=mount({
  chooseWideXlsx:async()=>'/example.xlsx',
  nativePreviewQualityPage:async q=>{
   reads.push(q.filter.search);
   return reads.length===1?new Promise(done=>finish=done):page;
  }
 },time);
 await n.excelFile.click();n.importWeek.value='2024-01-01';await n.inspectFile.click();
 n.qualitySource.value='pending';const opened=n.unifiedUploadQuality.click();await flush();
 await inputValue(n.qualitySearch,'замена');await time.tick(250);
 await inputValue(n.qualitySearch,'ремонт');await time.tick(250);
 if(destination==='import')await n.unifiedUploadImport.click();else await view('groups');
 finish({...page,total:17});await opened;await flush();await time.tick(300);
 assert.deepEqual(reads,[null]);
 assert.doesNotMatch(n.qualitySummary.textContent,/Не удалось/);
 if(destination==='import')await n.unifiedUploadQuality.click();else await view('upload');
 await flush();
 assert.deepEqual(reads,[null,'ремонт']);assert.equal(n.qualityTable.scrollWindow.total,1);
});

test('a paused workbook period continuation is retried after returning to quality',async()=>{
 let finish;
 const reads=[],{nodes:n,view}=mount({
  chooseWideXlsx:async()=>'/example.xlsx',
  nativeLegacyImportPreview:async()=>({reviewToken:'a'.repeat(64),reportCount:85,rowCount:85,
   conflicts:{},quality:{},sampleReports:[],qualityPeriodMonths:{'day:2024-01':1},qualityPeriodsPartial:true}),
  nativePreviewQualityPage:async q=>{
   const after=q.filter.periods_after;
   reads.push(after);
   if(reads.length===2)return new Promise(done=>finish=done);
   return after?{...page,periods:{'day:2024-02':2}}:{...page,periods:{'day:2024-01':1},next_period:'51'};
  }
 });
 await n.excelFile.click();n.importWeek.value='2024-01-01';await n.inspectFile.click();
 n.qualitySource.value='pending';await n.unifiedUploadQuality.click();await flush();
 assert.deepEqual(reads,['','51']);
 await view('groups');finish({...page,periods:{'day:1999-01':1},next_period:'52'});await flush();
 assert.deepEqual(reads,['','51']);
 await view('upload');await flush();
 assert.deepEqual(reads,['','51','','51']);
 assert.deepEqual(n.qualityPeriod.children.map(o=>o.value),['all','day:2024-01-01','day:2024-02-02']);
});
