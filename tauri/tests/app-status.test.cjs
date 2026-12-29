'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
const bridge=fs.readFileSync(path.join(__dirname,'../bridge.js'),'utf8');
const filename=path.join(__dirname,'../app-status.js');
const statusSource=()=>fs.existsSync(filename)?fs.readFileSync(filename,'utf8'):'';
function deferred(){let resolve,reject;const promise=new Promise((yes,no)=>{resolve=yes;reject=no;});return{promise,resolve,reject};}
function setup({mounts=true,version=deferred(),operations=null,observerThrows=false}={}){
 const ids={},listeners={},events=[],pending=[],observers=[],warnings=[];
 function node(tag='div'){
  const classes=new Set();
  return {tagName:tag.toUpperCase(),children:[],attributes:{},dataset:{},hidden:false,textContent:'',className:'',
   classList:{toggle(name,on){if(on)classes.add(name);else classes.delete(name);},contains:name=>classes.has(name)},
   append(...children){this.children.push(...children);for(const child of children)if(child.id)ids[child.id]=child;},
   getAttribute(k){return this.attributes[k]??null;},setAttribute(k,v){this.attributes[k]=String(v);},removeAttribute(k){delete this.attributes[k];}};
 }
 const main=node('main'),header=node('header'),headerActions=node('div');header.append(headerActions);
 if(mounts)for(const id of ['appVersion','appActivity','appActivityText']){ids[id]=node();ids[id].id=id;}
 const document={getElementById:id=>ids[id]||null,createElement:node,
  querySelector:selector=>selector==='#sqlMain'||selector==='main'?main:selector==='header .header-actions'?headerActions:selector==='header'?header:null};
 const window={__TAURI__:{core:{invoke(command){const request=deferred();pending.push({command,...request});return request.promise;}},dialog:{open:async()=>null},app:{getVersion:()=>version.promise}},
  addEventListener(name,fn){(listeners[name]??=[]).push(fn);},
  dispatchEvent(event){events.push(event);for(const fn of listeners[event.type]||[])fn(event);if(observerThrows)throw Error('observer failed');},tauriOperations:operations};
 class CustomEvent{constructor(type,init){this.type=type;this.detail=init.detail;}}
 const timers=new Map();let nextTimer=0;
 const runTimers=(elapsed=Infinity)=>{
  for(const [id,{fn,delay}] of timers){
   if(delay>elapsed)continue;
   timers.delete(id);fn();
  }
 };
 class MutationObserver{constructor(callback){this.callback=callback;}observe(){if(!observers.includes(this.callback))observers.push(this.callback);}}
 const context={window,document,console:{warn:(...args)=>warnings.push(args)},CustomEvent,MutationObserver,setInterval(){},clearInterval(){},setTimeout(fn,delay){timers.set(++nextTimer,{fn,delay});return nextTimer;},clearTimeout(id){timers.delete(id);}};
 function loadBridge(){vm.runInNewContext(bridge,context);}
 function loadStatus(){vm.runInNewContext(statusSource(),context);}
 return{runTimers,notifyDom:()=>observers.forEach(callback=>callback()),window,document,ids,main,headerActions,events,pending,version,warnings,loadBridge,loadStatus};
}
const flush=()=>new Promise(resolve=>setImmediate(resolve));
test('installed version comes from runtime independently of available updater version',async()=>{
 const ui=setup();ui.window.availableUpdate={version:'99.0.0'};ui.loadStatus();
 ui.version.resolve('1.6.2');await flush();
 assert.equal(ui.ids.appVersion.textContent,'Версия 1.6.2');
});
test('missing or failed runtime version is truthful and does not throw',async()=>{
 const ui=setup();ui.window.__TAURI__.app=null;ui.loadStatus();await flush();
 assert.match(ui.ids.appVersion.textContent,/недоступна/i);
 const failed=setup();failed.loadStatus();failed.version.reject(Error('IPC failed'));await flush();
 assert.match(failed.ids.appVersion.textContent,/недоступна/i);
});
test('activity does not read layout to anchor an inactive history panel',async()=>{
 const ui=setup();ui.ids.refNative={dataset:{panel:'dashboard'}};
 let reads=0;
 Object.defineProperty(ui.window,'scrollY',{get(){reads++;return 0;}});
 ui.loadBridge();ui.loadStatus();
 const read=ui.window.desktopAPI.nativeReportPage(1,{});
 ui.runTimers();
 ui.pending[0].resolve([]);await read;
 assert.equal(reads,0);
});
test('year preload stays accounted for without moving the header or concealing other operations',async()=>{
 const ui=setup();ui.ids.reportCalendar={getAttribute:()=> 'true'};
 ui.loadBridge();ui.loadStatus();
 const api=ui.window.desktopAPI,calendar=api.nativeReportYear({year:2024});
 ui.runTimers();
 assert.equal(ui.window.tauriOperations.reads,1);
 assert.equal(ui.ids.appActivity.hidden,true);
 const read=api.nativeReportPage(1,{});
 ui.runTimers();assert.equal(ui.ids.appActivity.hidden,false);
 ui.pending[1].resolve([]);await read;
 assert.equal(ui.ids.appActivity.hidden,true);
 const save=api.nativeSetRuleChecked('Отчёт.xlsx',{type:'day',start:'2024-01-01'},1,'C:/Reports','test-signature');
 ui.runTimers();assert.equal(ui.ids.appActivity.hidden,false);
 ui.pending[2].resolve({});await save;
 assert.equal(ui.ids.appActivity.hidden,true);
 ui.pending[0].resolve({});await calendar;
 assert.equal(ui.window.tauriOperations.reads,0);
});

test('a delayed calendar notice tracks the visible target year and clears on tab changes',()=>{
 const ui=setup();
 for(const id of ['refNative','reportCalendar','reportPeriods'])ui.ids[id]=ui.document.createElement('div');
 ui.ids.refNative.dataset.panel='upload';
 ui.loadStatus();
 const {reportCalendar:grid,reportPeriods:panel,appActivity:activity,appActivityText:label}=ui.ids;
 grid.dataset.loadingYear='2025';grid.setAttribute('aria-busy','true');
 ui.notifyDom();ui.runTimers(200);assert.equal(activity.hidden,true);
 grid.dataset.loadingYear='2024';ui.notifyDom();ui.runTimers();
 assert.equal(activity.hidden,false);assert.equal(label.textContent,'Загружаем 2024 год…');
 grid.dataset.loadingYear='2023';ui.notifyDom();
 assert.equal(label.textContent,'Загружаем 2023 год…');
 panel.hidden=true;ui.notifyDom();ui.runTimers();
 assert.equal(activity.hidden,true);
 panel.hidden=false;ui.ids.refNative.dataset.panel='changes';ui.notifyDom();ui.runTimers();
 assert.equal(activity.hidden,true);
 ui.ids.refNative.dataset.panel='upload';ui.notifyDom();
 delete grid.dataset.loadingYear;grid.setAttribute('aria-busy','false');ui.notifyDom();ui.runTimers();
 assert.equal(activity.hidden,true);assert.equal(ui.main.attributes['aria-busy'],'false');
});

test('bridge activity remains visible until concurrent reads and writes settle, including rejection',async()=>{
 const ui=setup();ui.loadBridge();ui.loadStatus();ui.version.resolve('1.6.2');
 assert.equal(ui.ids.appActivity.hidden,true);
 const read=ui.window.desktopAPI.nativeReportPage(1,{});
 assert.equal(ui.main.attributes['aria-busy'],'true');
 assert.match(ui.ids.appActivityText.textContent,/Загрузка данных/);
 const save=ui.window.desktopAPI.nativeSetRuleChecked('Отчёт.xlsx',{type:'day',start:'2025-01-01'},7,'C:/Reports','test-signature');
 assert.equal(ui.ids.appActivity.hidden,true);
 ui.runTimers();
 assert.equal(ui.ids.appActivity.hidden,false);
 assert.equal(ui.ids.appActivity.attributes.role,'status');
 assert.equal(ui.main.attributes['aria-busy'],'true');
 assert.match(ui.ids.appActivityText.textContent,/Сохран|Загруз/i);
 assert.equal(ui.events.length,2);
 assert.equal(ui.events[1].detail.reads,1);assert.equal(ui.events[1].detail.saves,1);
 ui.pending[0].resolve([]);await read;
 assert.equal(ui.ids.appActivity.hidden,false);
 assert.match(ui.ids.appActivityText.textContent,/Сохран/i);
 const rejected=assert.rejects(save,/disk full/);ui.pending[1].reject(Error('disk full'));await rejected;
 assert.equal(ui.ids.appActivity.hidden,true);
 assert.equal(ui.main.attributes['aria-busy'],'false');
 assert.equal(ui.events.length,4);
 assert.equal(ui.events[3].detail.reads,0);assert.equal(ui.events[3].detail.saves,0);
});
test('status initializes from pending operations that began before it loaded',()=>{
 const ui=setup({operations:{reads:2,saves:0,updating:false}});ui.loadStatus();assert.equal(ui.ids.appActivity.hidden,true);ui.runTimers();
 assert.equal(ui.ids.appActivity.hidden,false);assert.match(ui.ids.appActivityText.textContent,/Загруз/i);
 assert.equal(ui.main.attributes['aria-busy'],'true');
 ui.version.resolve('1.6.2');
});
test('observer exceptions never replace original IPC errors or corrupt operation counts',async()=>{
 const ui=setup({observerThrows:true});ui.loadBridge();
 const read=ui.window.desktopAPI.nativeRevision();
 assert.equal(ui.pending.length,1);assert.equal(ui.window.tauriOperations.reads,1);
 const rejected=assert.rejects(read,/original database error/);ui.pending[0].reject(Error('original database error'));await rejected;
 assert.equal(ui.window.tauriOperations.reads,0);assert.equal(ui.events.length,2);
 assert.equal(ui.warnings.length,1);
 assert.equal(ui.warnings[0][1].code,'operation-notification-failed');
 assert.equal(ui.warnings[0][1].command,'native_read_revision');
 assert.doesNotMatch(JSON.stringify(ui.warnings),/observer failed|original database error/);
 ui.window.tauriOperations.updating=true;
 await assert.rejects(ui.window.desktopAPI.nativeRevision(),/обновления/);
 assert.equal(ui.events.length,2);assert.equal(ui.pending.length,1);
});
test('notices distinguish incomplete results, missing data and errors',()=>{
 const ui=setup(),flash=ui.ids.flash=ui.document.createElement('div');
 ui.loadStatus();
 for(const [severity,expected] of [['warning',['warning']],[true,['error']],['info',['info']],['error',['error']],['success',[]],[false,[]]]){
  ui.window.showDesktopNotice('Сообщение',severity);
  assert.deepEqual(['warning','error','info'].filter(name=>flash.classList.contains(name)),expected);
  assert.equal(flash.children[0].textContent,'Сообщение');
  assert.equal(flash.hidden,false);
 }
 ui.window.clearDesktopNotice();
 assert.equal(flash.hidden,true);
 assert.equal(flash.children[0].textContent,'');
 ui.window.showDesktopNotice('Новая база','info');
 assert.equal(flash.children[0].textContent,'Новая база');
 assert.equal(flash.hidden,false);
});
test('classic shell receives accessible version and activity mounts without HTML injection',async()=>{
 const ui=setup({mounts:false});ui.loadStatus();ui.version.resolve('1.6.2');await flush();
 assert.equal(ui.ids.appVersion?.textContent,'Версия 1.6.2');
 assert.equal(ui.ids.appActivity?.attributes.role,'status');
 assert.equal(ui.ids.appActivity?.attributes['aria-live'],'polite');
 assert.equal(ui.ids.appActivity?.hidden,true);
 assert.ok(ui.ids.appActivityText);assert.equal(ui.headerActions.children.includes(ui.ids.appVersion),true);
});
test('no DOM mounts or Tauri API does not throw',()=>{
 assert.doesNotThrow(()=>vm.runInNewContext(statusSource(),{window:{},document:{getElementById:()=>null,querySelector:()=>null}}));
});

test('dismissing an activity notification preserves the operation and resets for the next one',async()=>{
 const ui=setup();ui.loadBridge();ui.loadStatus();
 const read=ui.window.desktopAPI.nativeRevision();
 ui.runTimers();const dismiss=ui.ids.appActivity.children.find(n=>n.className==='status-dismiss');
 dismiss.onclick();
 assert.equal(ui.ids.appActivity.hidden,true);
 assert.equal(ui.main.attributes['aria-busy'],'true');
 assert.equal(ui.window.tauriOperations.reads,1);
 ui.pending[0].resolve(1);await read;
 assert.equal(ui.main.attributes['aria-busy'],'false');
 const next=ui.window.desktopAPI.nativeRevision();ui.runTimers();
 assert.equal(ui.ids.appActivity.hidden,false);
 ui.pending[1].resolve(1);await next;
});

test('ordinary reads react immediately and show a notification only after 240 ms',async()=>{
 const ui=setup();ui.loadBridge();ui.loadStatus();
 const read=ui.window.desktopAPI.nativeRevision();ui.runTimers(239);
 assert.equal(ui.ids.appActivity.hidden,true);
 ui.runTimers(240);assert.equal(ui.ids.appActivity.hidden,false);
 ui.pending[0].resolve(1);await read;ui.runTimers();
 assert.equal(ui.ids.appActivity.hidden,true);
});

test('a completed short read never flashes later',async()=>{
 const ui=setup();ui.loadBridge();ui.loadStatus();
 const read=ui.window.desktopAPI.nativeRevision();ui.runTimers(200);
 assert.equal(ui.ids.appActivity.hidden,true);
 assert.equal(ui.main.attributes['aria-busy'],'true');
 ui.pending[0].resolve(1);await read;ui.runTimers();
 assert.equal(ui.ids.appActivity.hidden,true);assert.equal(ui.main.attributes['aria-busy'],'false');
});

test('the indicator names the active stage and removes it when that request finishes',async()=>{
 const ui=setup();ui.loadBridge();ui.loadStatus();
 const prepare=ui.window.desktopAPI.nativeAnalysisIndexPage(1,'day');
 const picker=ui.window.desktopAPI.unifiedWorkPickerAtPage(1,'',0);
 ui.runTimers();
 assert.equal(ui.ids.appActivity.hidden,false);
 assert.equal(ui.ids.appActivityText.textContent,'Подготавливаем отчёты для анализа…');
 ui.pending[0].resolve({});await prepare;
 assert.equal(ui.ids.appActivityText.textContent,'Загружаем работы и группы…');
 assert.equal(ui.ids.appActivity.hidden,false);
 ui.pending[1].resolve({});await picker;
 assert.equal(ui.ids.appActivity.hidden,true);
});

test('the active report describes the work and stays busy after IPC until rendering finishes',async()=>{
 const ui=setup();
 for(const id of ['refNative','chartsContainer','regularityResults'])ui.ids[id]=ui.document.createElement('div');
 ui.ids.refNative.dataset.panel='chartPanel';
 ui.window.unifiedUI={state:{chart:'table'}};
 ui.loadBridge();ui.loadStatus();
 ui.ids.chartsContainer.setAttribute('aria-busy','true');
 ui.notifyDom();
 const read=ui.window.desktopAPI.nativeRevision();
 ui.runTimers(1000);
 assert.equal(ui.ids.appActivity.hidden,false);
 assert.equal(ui.main.attributes['aria-busy'],'true');
 assert.equal(ui.ids.appActivityText.textContent,'Обновляем таблицу значений…');
 ui.pending[0].resolve(1);await read;
 assert.equal(ui.ids.appActivity.hidden,false);
 ui.ids.refNative.dataset.panel='regularityPanel';
 ui.notifyDom();
 assert.equal(ui.ids.appActivity.hidden,true);
 ui.ids.regularityResults.setAttribute('aria-busy','true');
 ui.notifyDom();ui.runTimers();
 assert.equal(ui.ids.appActivityText.textContent,'Рассчитываем частоту…');
 ui.ids.regularityResults.setAttribute('aria-busy','false');
 ui.notifyDom();
 assert.equal(ui.ids.appActivity.hidden,true);
});

test('only the active comparison uses its inline status for slow totals and period graphs',()=>{
 const ui=setup();
 for(const id of ['refNative','comparisonTable','comparisonUpdateStatus','s1','refRoot'])ui.ids[id]=ui.document.createElement('div');
 const status=ui.ids.comparisonUpdateStatus;
 ui.ids.refNative.dataset.panel='comparison';
 status.dataset.pending='true';
 ui.loadStatus();
 function activity(commands,saves=0){
  ui.window.dispatchEvent({type:'tauri-operation-change',detail:{reads:commands.length-saves,saves,activeCommands:commands}});
  ui.runTimers();
  return !ui.ids.appActivity.hidden;
 }
 const graph=['native_analysis_work_timelines','unified_comparison_window','native_analysis_compare'];
 assert.equal(activity(graph),false);
 assert.equal(ui.main.attributes['aria-busy'],'true');
 assert.equal(activity(['native_daily_analysis_compare','native_daily_analysis_compare_window','native_daily_analysis_trends']),false);
 assert.equal(activity(['native_analysis_organization_trends']),false);
 assert.equal(activity(['native_composition_page']),false);
 assert.equal(activity([...graph,'native_report_page']),true);
 assert.equal(activity([...graph,'export_csv'],1),true);
 assert.match(ui.ids.appActivityText.textContent,/CSV/);
 assert.equal(activity(graph,1),true);
 ui.ids.refRoot.hasAttribute=()=>true;
 ui.ids.s1.setAttribute('aria-busy','true');
 assert.equal(activity(graph),true);
 ui.ids.s1.setAttribute('aria-busy','false');
 assert.equal(activity(graph),false);
 status.dataset.pending='false';
 assert.equal(activity(graph),true);
 status.dataset.pending='true';
 ui.ids.refNative.dataset.panel='chartPanel';
 assert.equal(activity(graph),true);
 assert.equal(activity([]),false);
});

test('a short write never flashes and a long transfer survives a failed overlapping preview',async()=>{
 const ui=setup();ui.loadBridge();ui.loadStatus();
 const quick=ui.window.desktopAPI.nativeSetRuleChecked('a.xlsx',{},1,'folder','signature');
 assert.equal(ui.ids.appActivity.hidden,true);
 ui.pending[0].resolve();await quick;ui.runTimers();
 assert.equal(ui.ids.appActivity.hidden,true);
 const csv=ui.window.desktopAPI.referenceSummaryCsv({},'synthetic.csv');
 const check=ui.window.desktopAPI.nativePartsImportPreview({});
 ui.runTimers();
 assert.equal(ui.ids.appActivity.hidden,false);
 assert.match(ui.ids.appActivityText.textContent,/CSV/);
 const rejected=assert.rejects(check,/cancelled/);
 ui.pending[2].reject(Error('cancelled'));await rejected;
 assert.equal(ui.ids.appActivity.hidden,false);
 assert.match(ui.ids.appActivityText.textContent,/CSV/);
 ui.pending[1].resolve();await csv;
 assert.equal(ui.ids.appActivity.hidden,true);
 assert.equal(ui.main.attributes['aria-busy'],'false');
});

test('operation names follow active work, including two reads of the same type settled out of order',async()=>{
 const ui=setup();ui.loadBridge();ui.loadStatus();
 const first=ui.window.desktopAPI.nativePartsImportPreview({});
 const second=ui.window.desktopAPI.nativePartsImportPreview({});
 ui.runTimers();
 assert.match(ui.ids.appActivityText.textContent,/Проверяем Excel/);
 const save=ui.window.desktopAPI.nativePartsImportApply({});
 assert.match(ui.ids.appActivityText.textContent,/Импортируем.*Excel/);
 ui.pending[1].resolve();await second;
 ui.pending[2].resolve();await save;
 assert.equal(ui.ids.appActivity.hidden,false);
 assert.match(ui.ids.appActivityText.textContent,/Проверяем Excel/);
 ui.pending[0].resolve();await first;
 assert.equal(ui.ids.appActivity.hidden,true);
});
