'use strict';
const {test}=require('node:test');
const assert=require('node:assert/strict');
const fixture=require('./reference-filters.fixture.cjs');
const flush=()=>new Promise(resolve=>setImmediate(resolve));
const first=f=>f.panel.querySelectorAll('[data-date]')[0];
const work=f=>f.one('[data-pick=works]').onclick();
const readings=f=>f.calls.filter(call=>call[0]==='scope');
const pickerCalls=f=>f.calls.filter(call=>call[0]==='picker');
function clock(){
 const tasks=new Map();
 let next=0;
 return {
  setTimeout(fn,ms){tasks.set(++next,{fn,ms});return next;},
  clearTimeout(id){tasks.delete(id);},
  count:ms=>[...tasks.values()].filter(item=>item.ms===ms).length,
  run(ms){for(const [id,item] of tasks)if(item.ms===ms){tasks.delete(id);item.fn();}}
 };
}

test('dates reuse successful boundaries even before applying a draft; source and organization remain distinct',async()=>{
 const f=await fixture();
 const {controls,ui,one}=f;
 const requests=[];
 const read=ui.api.nativeDailyBounds;
 ui.api.nativeDailyBounds=(request,signal)=>{
  assert.deepEqual(Object.keys(request).sort(),['data','organizations','revision']);
  requests.push([request.data.source_id,...request.organizations]);
  return read(request,signal);
 };
 await f.activate();
 assert.equal(requests.length,1);
 const opening=first(f).onclick();
 assert.ok(f.draft(),'already opens in the same turn');
 await opening;
 await first(f).onclick();
 assert.equal(requests.length,1);
 await ui.configure({revision:1,org_names:['A','B']});
 controls.openFilters();
 await f.source('Второй');
 await controls.setOrganizations(['B'],true);
 assert.equal(requests.length,2,'no eager bounds for a draft');
 await first(f).onclick();await first(f).onclick();
 await one('[data-apply-filters]').onclick();
 assert.deepEqual(requests,[[null,'A'],[null,'A','B'],['b','B']]);
 await controls.setOrganizations(['A']);
 assert.deepEqual(requests.at(-1),['b','A']);
 assert.deepEqual([...controls.scope.organizations],['A']);
 await controls.setOrganizations(['B']);
 assert.equal(requests.length,4);
});

test('a pending draft bounds read serves different buttons, last click wins, status is delayed, cancellation clears the timer',async()=>{
 const timers=clock(),f=await fixture(new Map(),1440,timers);
 const {ui,controls,one}=f;
 await f.activate();controls.openFilters();await f.source('Второй');
 const pending=Promise.withResolvers();
 ui.hold=pending.promise;
 const before=readings(f).length;
 const a=first(f),b=one('[data-base-start]');
 const opening=a.onclick();
 await a.onclick();
 const other=b.onclick();
 assert.equal(readings(f).length,before+1);
 assert.equal(a.attrs['aria-busy'],undefined);
 assert.equal(b.attrs['aria-busy'],'true');
 assert.equal(one('[data-date-feedback]').hidden,true);
 assert.equal(timers.count(200),1);timers.run(200);
 assert.match(one('[data-date-feedback]').textContent,/Проверяем/);
 pending.resolve();
 await Promise.all([opening,other]);
 assert.equal(f.draft().anchor,b);
 assert.equal(b.attrs['aria-busy'],undefined);
 assert.equal(one('[data-date-feedback]').hidden,true);
 assert.equal(timers.count(200),0);
});

test('source waits explain blocked dates after 200 ms and never let an outdated draft win',async()=>{
 const timers=clock(),f=await fixture(new Map(),1440,timers);
 const {ui,controls,one}=f;
 await f.activate();
 const status=one('[data-period-status]');
 const pending=Promise.withResolvers();
 ui.hold=pending.promise;await f.source('Второй');
 assert.equal(first(f).disabled,true);
 assert.equal(status.hidden,true);
 assert.equal(timers.count(200),1);
 timers.run(200);
 assert.match(status.textContent,/Загрузка периодов/);
 pending.resolve();await flush();
 assert.equal(first(f).disabled,false);
 assert.equal(status.hidden,true);
 const before=controls.scope;
 controls.openFilters();
 await first(f).onclick();const range=f.draft().range;
 await f.source('Первый');
 await range.apply('2025-01-01','2025-01-03',true);
 assert.equal(controls.scope,before);
 assert.match(f.notices.at(-1),/изменились/);
});

test('same numeric revision in another workspace discards pending reads and never reuses the old source',async()=>{
 const timers=clock(),f=await fixture(new Map(),1440,timers);
 await f.activate();f.controls.openFilters();await f.source('Второй');
 const pending=Promise.withResolvers();
 f.ui.hold=pending.promise;
 let signal;
 const read=f.ui.api.nativeDailyBounds;
 f.ui.api.nativeDailyBounds=(request,controller)=>{signal=controller;return read(request,controller);};
 const waiting=first(f).onclick(),old=signal;
 f.window.sharedWorkspace.state.workspace_token='other';
 f.window.sharedWorkspace.state.folder='other';
 await f.ui.configure({revision:1,org_names:['A']});
 assert.equal(old.aborted,true);assert.equal(timers.count(200),0);
 pending.resolve();await waiting;
 assert.equal(f.draft(),undefined);
 assert.equal(f.controls.scope.data.source_id,null);
 assert.deepEqual(readings(f).map(x=>x[1]),[null,'b',null]);
 f.ui.hold=null;await f.source('Второй');await first(f).onclick();
 assert.equal(readings(f).length,4);
});

test('retry bounds after mismatched source and invalid dates; empty results are valid and reusable',async()=>{
 const f=await fixture();
 await f.activate();f.controls.openFilters();await f.source('Второй');
 let count=0;
 f.ui.api.nativeDailyBounds=async({revision,data})=>{
  const result={revision,data,sources:[],first_day:null,last_day:null};
  if(++count===1)return {...result,data:{source_id:null}};
  if(count===2)return {...result,first_day:'2019-01-01'};
  return result;
 };
 for(let i=0;i<2;i++){
  await first(f).onclick();
  assert.equal(f.draft(),undefined);
  assert.match(f.one('[data-date-feedback]').textContent,/Не удалось/);
 }
 await first(f).onclick();await first(f).onclick();
 assert.equal(f.draft().outsideLabel,null);
 assert.ok(f.draft().allowed.has('2022-01-01'));
 assert.equal(count,3);
});

test('a single range commit plans once, supports comparison periods, leap dates and explicit outside mode',async()=>{
 const f=await fixture(),{controls,ui,one}=f;
 await f.selectPeriod('day:range');
 controls.openFilters();
 const plan=ui.api.nativeFilterPeriods;
 let calls=0;
 ui.api.nativeFilterPeriods=request=>{calls++;return plan(request);};
 const open=f.open(),before=controls.scope;
 assert.equal(open.range.boundary,'start');
 await open.range.apply('2024-03-01','2024-02-01',true);
 await open.range.apply('2023-12-01','2024-02-01',false);
 assert.equal(calls,0);
 await open.range.apply('2024-02-01','2024-02-29',false);
 assert.equal(calls,1);assert.equal(controls.scope,before);
 await one('[data-base-end]').onclick();
 const {range}=f.draft();
 assert.equal(range.boundary,'end');
 await range.apply('2023-12-01','2023-12-31',true);
 await one('[data-apply-filters]').onclick();
 assert.equal(calls,2);
 assert.deepEqual([controls.scope.from,controls.scope.to,controls.scope.baseFrom,controls.scope.baseTo],
  ['2024-02-01','2024-02-29','2023-12-01','2023-12-31']);
 await f.selectPeriod('month:single');
 assert.equal(f.open().range,null);
});

test('period planner deduplicates simultaneous requests and allows explicit retry without publishing a failed draft',async()=>{
 const f=await fixture(),{controls,one,ui}=f;
 const original=controls.scope,read=ui.api.nativeFilterPeriods;
 let count=0;
 ui.api.nativeFilterPeriods=async()=>{count++;throw Error('planner offline');};
 controls.openFilters();
 await Promise.all([f.selectPeriod('day:range'),controls.refresh()]);
 assert.equal(count,1);assert.equal(controls.scope,original);
 assert.equal(one('[data-apply-filters]').disabled,true);
 const retry=one('[data-retry-periods]');
 assert.equal(retry.hidden,false);
 ui.api.nativeFilterPeriods=read;
 await retry.onclick();
 assert.equal(retry.hidden,true);
 assert.equal(one('[data-apply-filters]').disabled,false);
 await one('[data-apply-filters]').onclick();
 assert.equal(controls.scope.displayType,'day');
});

test('resetting defaults or returning a choice to its original value cannot reapply filters',async()=>{
 const f=await fixture(),{controls,one,seen}=f;
 const original=seen.length;
 controls.openFilters();
 await one('.filter-reset').onclick();
 const apply=one('[data-apply-filters]');
 assert.equal(apply.disabled,true);
 await apply.onclick();
 const metric=one('[data-measure]');
 metric.value='count';metric.onchange();
 metric.value='amount';metric.onchange();
 assert.equal(apply.disabled,true);
 await apply.onclick();assert.equal(seen.length,original);
 f.window.referenceResults.hasSelectionChanges=true;
 await one('.filter-reset').onclick();
 assert.equal(apply.disabled,false);
});

test('individual resets affect only their own draft and keep direct focus on the control',async()=>{
 const f=await fixture(),{one,controls,ui,choices}=f;
 await f.activate();
 await ui.configure({revision:1,org_names:['A','B']});
 controls.openFilters();
 await f.source('Второй');
 await controls.setOrganizations(['A'],true);
 await controls.setWorks(false,[[choices[0].key,choices[0]]],false,true);
 const compare=one('[data-compare]');compare.value='year';await compare.onchange();
 const before=controls.scope;
 for(const [field,selector] of [['compare','[data-compare]'],['source','#referenceData'],['orgs','[data-pick=orgs]'],['works','[data-pick=works]']]){
  const clear=one('[data-clear-one='+field+']');
  assert.equal(clear.hidden,false);
  let focused=false;one(selector).focus=()=>{focused=true;};
  await clear.onclick();
  assert.equal(focused,true);assert.equal(clear.hidden,true);
  assert.equal(controls.scope,before);
 }
 assert.equal(one('[data-apply-filters]').disabled,true);
});

test('work picker restores search, scroll, selected names and page without refetching a 15,001-entry catalog',async()=>{
 const timers=clock(),f=await fixture(new Map(),1440,timers);
 const {ui,findInDialog,window,checkboxInDialog,closeDialog}=f;
 let list,pager;
 window.sqlRowScroll.attach=(node,settings)=>{list=node;pager=settings;};
 const requests=[];
 ui.api.unifiedWorkPickerAtPage=async(rev,search,index)=>{
  requests.push([search,index]);
  const rows=Array.from({length:50},(_,i)=>({key:'work:'+(index*50+i),kind:'work',name:'Ремонт '+(index*50+i)}));
  return {rows,total_rows:15001};
 };
 work(f);await flush();closeDialog();work(f);await flush();
 assert.equal(requests.length,1);
 const search=findInDialog('Найти работу');
 for(const word of ['р','ре','ремонт']){search.value=word;search.oninput();}
 search.onkeydown({key:'Enter',preventDefault(){}});
 timers.run(180);await flush();
 assert.equal(requests.length,2);
 await pager.go(1);
 list.scrollTop=100;list.onscroll();
 findInDialog('Снять выбор').onclick();
 const chosen=checkboxInDialog('Ремонт 51');chosen.checked=true;chosen.onchange();
 findInDialog('Применить').onclick();
 work(f);await flush();
 assert.equal(findInDialog('Найти работу').value,'ремонт');
 assert.equal(list.scrollTop,100);assert.equal(pager.index,1);
 assert.equal(checkboxInDialog('Ремонт 51').checked,true);
 assert.deepEqual(requests,[['',0],['ремонт',0],['ремонт',1]]);
 closeDialog();await ui.configure({revision:1,org_names:['A']});
 work(f);await flush();
 assert.equal(findInDialog('Найти работу').value,'');
 assert.deepEqual(requests.at(-1),['',0]);
 assert.equal(requests.length,4);assert.equal(timers.count(220),0);
});

test('work picker shares pending read after reopen and never displays a failed response as a ready page',async()=>{
 const f=await fixture(),deferred=Promise.withResolvers();
 let n=0;
 f.ui.api.unifiedWorkPickerAtPage=async()=>++n===1?deferred.promise:{rows:f.choices,total_rows:2};
 work(f);f.closeDialog();work(f);await flush();
 assert.equal(n,1);
 deferred.reject(Error('failed page'));await flush();
 assert.ok(f.findInDialog('Повторить загрузку'));
 await f.findInDialog('Повторить загрузку').onclick();
 assert.equal(n,2);
 assert.ok(f.findInDialog('Покраска'));
 f.closeDialog();work(f);
 assert.equal(n,2);
 assert.ok(f.findInDialog('Покраска'),'cached rows visible immediately');
});

test('work search defers composition, clears immediately and separates full-list from grouped pages',async()=>{
 const timers=clock(),f=await fixture(new Map(),1440,timers);
 f.ui.api.unifiedNameOptionsAtPage=async()=>({rows:[],total_rows:0});
 work(f);await flush();
 const input=f.findInDialog('Найти работу');
 input.oncompositionstart();input.value='ре';input.oninput({isComposing:true});
 timers.run(180);assert.equal(pickerCalls(f).length,1);
 input.value='ремонт';input.oncompositionend();input.oninput({});
 timers.run(180);await flush();
 assert.equal(pickerCalls(f).length,2);
 await f.findInDialog('Показать весь список').onclick();
 assert.ok(f.findInDialog('Совпадений нет.'));
 await f.findInDialog('Сначала группы').onclick();
 assert.ok(f.findInDialog('Покраска'));
 input.value='';input.oninput();
 assert.equal(timers.count(180),0);assert.equal(pickerCalls(f).length,2);
 assert.ok(f.findInDialog('Покраска'));
});

test('each range endpoint covers a whole week or month and editing only the comparison start preserves its length',async()=>{
 const f=await fixture(),{controls,one}=f;
 await f.selectPeriod('week:range');
 await f.open().range.apply('2024-12-31','2025-01-07',false);
 assert.deepEqual([controls.scope.from,controls.scope.to],['2024-12-30','2025-01-12']);
 await one('[data-base-start]').onclick();
 const old=f.draft().range;
 await old.apply('2024-12-01','2024-12-29',false,true);
 assert.deepEqual([controls.scope.baseFrom,controls.scope.baseTo],['2024-11-25','2024-12-08']);
 await f.selectPeriod('month:range');
 await f.open().range.apply('2024-01-03','2024-02-04',false);
 assert.deepEqual([controls.scope.from,controls.scope.to],['2024-01-01','2024-02-29']);
 await one('[data-base-start]').onclick();
 await f.draft().range.apply('2023-11-03','2024-01-31',true,true);
 // January and leap February span 60 days. Custom start keeps the day
 // count, while explicitly choosing both endpoints selects full months.
 assert.deepEqual([controls.scope.baseFrom,controls.scope.baseTo],['2023-11-01','2023-12-30']);
 await one('[data-base-end]').onclick();
 await f.draft().range.apply('2023-11-03','2024-01-15',true,false);
 assert.deepEqual([controls.scope.baseFrom,controls.scope.baseTo],['2023-11-01','2024-01-31']);
 const compare=one('[data-compare]');compare.value='prev';await compare.onchange();
 await f.open().range.apply('2024-02-03','2024-02-12',false);
 assert.equal(controls.scope.baseFrom,'2024-01-03');
 await one('[data-base-end]').onclick();
 await f.draft().range.apply('2024-01-01','2024-02-29',true,false,true);
 assert.deepEqual([controls.scope.baseFrom,controls.scope.baseTo],['2024-01-03','2024-02-29']);
});

test('metric-only refresh leaves active, pending and hidden detail choices intact; explicit changes still replay the shared scope',async()=>{
 const f=await fixture(),{window,controls,one,choices}=f;
 const calls=[],pending=Promise.withResolvers();
 const chart={metric:'average'};
 window.referenceDetail={active:'chartPanel'};
 window.unifiedAnalytics={displayedOverviewScope:null,applyReferenceScope(value){
  calls.push(value);
  if(calls.length===1)return pending.promise;
  if(value)chart.metric=value.metric;
 }};
 const request=controls.syncDetails();
 controls.openFilters();
 const select=one('[data-measure]');select.value='count';select.onchange();
 await one('[data-apply-filters]').onclick();
 assert.equal(controls.scope.metric,'count');
 assert.equal(calls.length,1,'in-flight request is retained');
 window.unifiedAnalytics.displayedOverviewScope=calls[0];
 pending.resolve();await request;
 window.referenceDetail.active='upload';
 await controls.setMetric('amount');
 window.referenceDetail.active='chartPanel';
 await controls.syncDetails();
 assert.equal(calls.length,1,'returning does not replay a hidden panel');
 assert.equal(chart.metric,'average');
 await controls.setMetric('count');
 assert.equal(calls.length,1);
 await controls.setWorks(false,[[choices[0].key,choices[0]]]);
 assert.equal(calls.length,2);
 assert.deepEqual([...calls[1].selectedKeys],[choices[0].key]);
 await controls.refresh();
 assert.equal(calls.length,3,'explicit refresh is not skipped');
 window.unifiedAnalytics.displayedOverviewScope=null;
 await controls.setMetric('amount');
 assert.equal(calls.length,4,'failed result cannot be reused');
 window.unifiedAnalytics.displayedOverviewScope=calls.at(-1);
 await f.ui.configure({revision:1,org_names:['A']});
 assert.equal(calls.length,5,'new snapshot still needs a read at the same revision');
});

test('new lease at the same path and revision drops old source, group keys and delayed bounds',async()=>{
 const f=await fixture();await f.activate();
 f.controls.openFilters();await f.source('Второй');
 await f.one('[data-apply-filters]').onclick();
 await f.controls.setWorks(false,new Map([['group:1',{name:'Монтаж',key:'group:1',kind:'group'}]]));
 assert.equal(f.controls.scope.data.source_id,'b');
 assert.deepEqual([...f.controls.scope.selectedKeys],['group:1']);
 f.window.sharedWorkspace.state.workspace_token='restored';
 await f.ui.configure({revision:1,org_names:['A']});
 assert.deepEqual([...f.controls.scope.selectedKeys],[]);
 assert.equal(f.controls.scope.data.source_id,null);
 assert.equal(f.controls.scope.allNames,true);
});

test('organization picker uses every current name, never filters, and refuses stale choices',async()=>{
 const f=await fixture(),open=()=>f.one('[data-pick=orgs]').onclick();
 const names=['Сборка','Контроль','Хранение','Погрузка','Доставка','Выдача'];
 await f.ui.configure({revision:1,org_names:names});
 open();
 assert.equal(f.findInDialog('Найти в списке'),undefined);
 assert.equal(f.findInDialog('Поиск'),undefined);
 for(const n of names)assert.equal(f.checkboxInDialog(n).checked,true);
 f.findInDialog('Снять выбор').onclick();
 for(const n of names)assert.equal(f.checkboxInDialog(n).checked,false);
 f.findInDialog('Выбрать все').onclick();
 assert.equal(f.findInDialog('Выбрано 6 из 6').textContent,'Выбрано 6 из 6');
 const oldApply=f.findInDialog('Применить');
 await f.ui.configure({revision:1,org_names:['Новый']});
 oldApply.onclick();
 assert.match(f.notices.at(-1),/изменились/);
 open();assert.equal(f.checkboxInDialog('Новый').checked,true);
 assert.equal(f.findInDialog('Доставка'),undefined);
});
