'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
function node(){return {dataset:{},children:[],hidden:false,append(...x){this.children.push(...x);},setAttribute(){},addEventListener(name,fn){this[name]=fn;}};}
function mount(){const status=node(),calls=[],listeners=[],state={reports:[],settings:{},selectedOrganizations:new Set()};let failure=null;const api={nativeSettingsBootstrap:async()=>{calls.push('bootstrap');return{revision:7,org_names:['А','Б','В','Г'],reports:21};},nativeAnalysisIndexPage:async(revision,kind,after,limit)=>{calls.push([kind,after,limit]);if(failure)throw failure;return kind==='day'&&!after?{processed:20,done:false,next:'cursor'}:{processed:kind==='day'?1:0,done:true,next:null};},nativeAnalysisIndexSettings:async()=>calls.push('settings')};const csv=()=>{};const window={desktopAPI:api,unifiedOriginal:{state,$:()=>null,el:()=>node(),notice(){},tableCsvButton:csv},nativePeriodSelection:{range(){}}};const context={window,AbortController,document:{querySelector:()=>status},tableCsvButton:csv};vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../unified-base.js'),'utf8'),context);window.unifiedUI.onSnapshot(value=>listeners.push(value?.revision??null));return{window,UI:window.unifiedUI,calls,listeners,status,fail:error=>failure=error};}
test('startup indexes bounded chunks then publishes revision without whole-history capabilities',async()=>{const m=mount();await m.UI.refresh();assert.deepEqual(JSON.parse(JSON.stringify(m.calls)),['bootstrap',['day',null,20],['day','cursor',20],['week',null,20],['month',null,20],'settings']);assert.deepEqual(m.listeners,[null,7]);assert.ok(Object.isFrozen(m.UI.state.reports));assert.equal(m.UI.state.reports.length,0);});
test('failed refresh invalidates previously published queries and rejects without stale revision',async()=>{const m=mount();await m.UI.refresh();m.fail(Error('SQL locked'));await assert.rejects(m.UI.refresh(),/SQL locked/);assert.equal(m.UI.revision,null);assert.equal(m.UI.snapshot,null);assert.deepEqual(m.listeners,[null,7,null,null]);assert.equal(m.UI.isCurrent(7),false);assert.throws(()=>m.UI.request({revision:7}),/изменились/);});
test('cancel stops before next chunk and leaves retry available',async()=>{const m=mount();m.UI.api.nativeAnalysisIndexPage;const request=m.UI.refresh();m.status.children[0].children[1].click();await assert.rejects(request,/остановлена/);assert.equal(m.UI.revision,null);assert.equal(m.status.children[0].children[2].hidden,false);});

test('one cancellable request per type indexes a large backlog without page round trips',async()=>{
 const m=mount();
 m.UI.api.nativeAnalysisIndexType=async(revision,kind,signal,progress)=>{
  m.calls.push(kind);assert.equal(revision,7);assert.equal(signal.aborted,false);
  if(kind==='day')progress(99980);
  return kind==='day'?100000:0;
 };
 let cleared=0;m.window.clearDesktopNotice=()=>cleared++;
 await m.UI.refreshWorkspace();
 assert.equal(cleared,1);
 assert.deepEqual(m.calls,['bootstrap','day','week','month','settings']);
 assert.deepEqual(m.listeners,[null,7]);
});
test('stop aborts an in-flight startup pass, suppresses remaining work and permits retry',async()=>{
 const m=mount();
 const [label,stop,retry]=m.status.children[0].children;
 let entered;const started=new Promise(resolve=>entered=resolve);
 m.UI.api.nativeAnalysisIndexType=(_rev,kind,signal,progress)=>new Promise((_,reject)=>{
  m.calls.push(kind);progress(20);entered();
  signal.addEventListener('abort',()=>reject(Error('interrupted')));
 });
 const request=m.UI.refresh();await started;
 assert.match(label.textContent,/Подготовлено отчётов: 20/);
 stop.click();
 await assert.rejects(request,error=>m.UI.isIndexingStopped(error)&&/остановлена/.test(error.message));
 assert.equal(m.UI.revision,null);
 assert.deepEqual(m.calls,['bootstrap','day']);
 assert.equal(retry.hidden,false);
 assert.equal(retry.textContent,'Продолжить');
 assert.equal(label.textContent,'Подготовка остановлена');
 let cleared=0;m.window.clearDesktopNotice=()=>cleared++;
 m.UI.api.nativeAnalysisIndexType=async()=>0;
 await retry.click();
 assert.equal(cleared,1);
 assert.equal(m.UI.revision,7);
 assert.doesNotMatch(label.textContent,/остановлена|недоступны/);
});
test('a subscriber that fails before SQLite opens leaves the refresh retryable',async()=>{
 const m=mount(),error=Error('snapshot reset failed'),updates=[];
 const unsubscribe=m.UI.onSnapshot(async()=>{throw error;});
 m.UI.onSnapshot(value=>updates.push(value?.revision??null));
 const [label,cancel,retry]=m.status.children[0].children;
 await assert.rejects(m.UI.refresh(),failure=>failure===error);
 assert.deepEqual(m.calls,[]);
 assert.deepEqual(updates,[null]);
 assert.match(label.textContent,/Данные недоступны.*snapshot reset failed/);
 assert.equal(m.UI.isIndexingStopped(error),false);
 assert.equal(retry.textContent,'Обновить данные');
 assert.equal(cancel.hidden,true);
 assert.equal(retry.hidden,false);
 unsubscribe();
 await m.UI.refresh();
 assert.equal(m.UI.revision,7);
 assert.deepEqual(updates,[null,null,7]);
});

test('failure during cleanup leaves the original SQL error visible and allows another refresh',async()=>{
 const m=mount(),error=Error('SQL locked'),updates=[];
 let initialReset=true;
 const unsubscribe=m.UI.onSnapshot(value=>{
  if(value!==null)return;
  if(initialReset){initialReset=false;return;}
  throw Error('subscriber cleanup failed');
 });
 m.UI.onSnapshot(value=>updates.push(value?.revision??null));
 const [label,cancel,retry]=m.status.children[0].children;
 m.fail(error);
 await assert.rejects(m.UI.refresh(),failure=>failure===error);
 assert.equal(m.UI.revision,null);
 assert.deepEqual(updates,[null,null]);
 assert.match(label.textContent,/Данные недоступны.*SQL locked/);
 assert.equal(cancel.hidden,true);
 assert.equal(retry.hidden,false);
 unsubscribe();
 m.fail(null);
 await m.UI.refreshWorkspace();
 assert.equal(m.UI.revision,7);
});

test('startup timings separate bootstrap and indexing and remain stable on refresh',async()=>{
 const m=mount(),entries=[];
 let time=0;
 m.window.performance={
  now:()=>time+=10,
  getEntriesByName:name=>entries.filter(entry=>entry.name===name),
  measure:(name,{start,end})=>entries.push({name,start,end})
 };
 await m.UI.refresh();
 await m.UI.refresh();
 assert.deepEqual(entries,[
  {name:'analiz-startup-bootstrap',start:10,end:20},
  {name:'analiz-startup-indexing',start:20,end:undefined}
 ]);
});

test('autoimport refresh waits for at least the committed revision',async()=>{
 const m=mount();
 const commit={revision:7},orig=m.UI.api.nativeSettingsBootstrap;
 m.UI.api.nativeSettingsBootstrap=async()=>({...await orig(),revision:commit.revision});
 let indexed,finish;
 const indexing=new Promise(resolve=>{indexed=resolve;});
 const pending=new Promise(resolve=>{finish=resolve;});
 m.UI.api.nativeAnalysisIndexSettings=async rev=>{if(rev===7){indexed();await pending;}};
 const manual=m.UI.refresh();
 await indexing;
 commit.revision=8;
 const afterImport=m.window.nativeWorkspaceRefresh(8);
 finish();
 assert.equal((await manual).revision,7);
 assert.equal(await afterImport,true);
 assert.equal(m.UI.snapshot.revision,8);
 assert.deepEqual(m.listeners,[null,7,null,8]);
});

test('large fallback indexing uses bounded multi-hundred pages and publishes only a complete snapshot', async () => {
  const m = mount();
  const calls = [];
  m.UI.api.nativeSettingsBootstrap = async () => ({revision: 8, reports: 100000, org_names: ['А']});
  m.UI.api.nativeAnalysisIndexPage = async (revision, kind, after, size) => {
    assert.equal(revision, 8);
    assert.ok(size >= 200 && size <= 500, String(size));
    calls.push([kind, after]);
    if (kind === 'day' && !after) return {processed: size, done: false, next: 'more'};
    return {processed: 0, done: true, next: null};
  };
  await m.UI.refresh();
  assert.deepEqual(calls, [['day', null], ['day', 'more'], ['week', null], ['month', null]]);
  assert.deepEqual(m.listeners, [null, 8]);
  m.UI.api.nativeAnalysisIndexPage = async (_rev, _kind, _after, size) =>
    ({processed: size+1, done: true, next: null});
  await assert.rejects(m.UI.refresh(), /Некорректная порция/);
  assert.equal(m.UI.revision, null);
});

test('native IPC accepts the same bounded large startup page as the data model', () => {
 const read = f => fs.readFileSync(path.join(__dirname, '../src-tauri/src', f), 'utf8');
 const commands = read('commands/native_analysis_queries.rs');
 const page = commands.slice(commands.indexOf('pub async fn native_analysis_index_page('),
   commands.indexOf('pub async fn native_analysis_index_type('));
 assert.match(page, /(?:storage::MAX_PAGE_ROWS|\.\.=500)\)\.contains\(&limit\)/);
 assert.doesNotMatch(page, /\.\.=20\b/);
});
