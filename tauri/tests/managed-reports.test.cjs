'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const script = name => fs.readFileSync(path.join(__dirname,'..',name+'.js'),'utf8');

test('managed reports route typed requests through the selected workspace and track writes', async () => {
  const events = [];
  const window = {__TAURI__:{core:{invoke:()=>assert.fail('bypassed workspace')},dialog:{open:()=>null}}};
  vm.runInNewContext(script('bridge'),{window});
  await assert.rejects(async () => window.desktopAPI.managedReport({kind:'catalog'}), /баз/);
  window.sharedWorkspace = {
    state:{workspace_token:'local'},
    invoke:async (command, {workspaceToken,request}) => {
      const {reads,saves} = window.tauriOperations;
      events.push([command,workspaceToken,request,reads,saves]);
      return {kind:'cancelled'};
    }
  };
  const stamp = {database:'d',epoch:'e',revision:7,head:'h'};
  const list = {kind:'choose',stamp,folder:true};
  const apply = {kind:'apply',stamp,review:'ticket',approvals:{replace:true,together:false}};
  await window.desktopAPI.managedReport(list);
  await window.desktopAPI.managedReport(apply);
  const save={kind:'save_csv',stamp,ticket:'ticket'};
  await window.desktopAPI.managedReport(save);
  assert.deepEqual(events, [
    ['native_managed_report','local',list,1,0],
    ['native_managed_report','local',apply,0,1],
    ['native_managed_report','local',save,0,1],
  ]);
  window.tauriOperations.updating=true;
  await assert.rejects(window.desktopAPI.managedReport(apply),/обновления/);
  assert.equal(events.length,3);
});

function profile(store = new Map()) {
  const localStorage = {
    getItem:key=>store.get(key)??null,
    setItem:(key,value)=>store.set(key,value)
  };
  const navigator={locks:{request:(_,f)=>Promise.resolve(f())}};
  const window={localStorage,navigator};
  const crypto=require('node:crypto').webcrypto;
  const context={window,document:{},console,crypto,structuredClone,navigator};
  for(const file of ['reference-calendar','report-presets','managed-presets']) {
    vm.runInNewContext(script(file),context);
  }
  return {store,localStorage,api:window.managedPresets};
}

const scope='e'.repeat(64), a='a'.repeat(32), b='b'.repeat(32);
const sourceIds=['1'.repeat(32),'2'.repeat(32)];
function registry() {
  return {views:[a,b].map(id=>({id,name:id,versions:[{fields:[{},{}]}]})),sources:sourceIds.map(id=>({id}))};
}
const copy=value=>JSON.parse(JSON.stringify(value));

test('managed reports keep workbook columns when a new file request is blocked',()=>{
  const nodes={};
  const document={
    getElementById:id=>nodes[id],
    createElement:()=>({
      set id(id){nodes[id]=this;},append(){},focus(){},
      replaceChildren(){this.cleared=true;}
    })
  };
  const window={managedProjection:{}};
  for(const file of ['managed-elements','managed-excel']){
    vm.runInNewContext(script(file),{window,document});
  }
  const pending=[];
  const ui={show(){},pick:folder=>pending.push(folder)};
  window.managedExcel.profile(ui,{name:'Вид',versions:[{fields:[]}]});
  nodes.mdChoose.onclick();
  nodes.mdFolder.onclick();
  assert.deepEqual(pending,[false,true]);
  for(const id of ['mdSheet','mdFile'])assert.ok(!nodes[id].cleared,id);
});

function refreshEditor() {
  const workspace={workspace_token:'one',mode:'personal',available:true,parts_only:true};
  const snapshot={preset_scope:'profile-a'};
  const reply={kind:'catalog',scope,state:{stamp:{database:'D',epoch:1,revision:1,head:'H'},registry:{views:[]}}};
  const nodes=new Map(), handlers=[], requests=[];
  const byId=id=>{
    if(!nodes.has(id))nodes.set(id,{replaceChildren(){},removeAttribute(){},focus(){}});
    return nodes.get(id);
  };
  let draft='',phase='',editor;
  const model={
    init(){},open(session){draft='new variant';editor=session;},
    get editing(){return !!draft;},close(){draft='';phase='';},
    connection(value){phase=value;}
  };
  const window={
    sharedWorkspace:{state:workspace},reportDesigner:model,managedSummary:{},
    managedElements:{byId,button:()=>({}),el:()=>({}),message:e=>e.message},
    managedPresets:{open:(_,valid)=>{handlers.push(valid);return {items:[]};}},
    desktopAPI:{managedReport:async request=>{
      assert.equal(request.kind,'catalog');
      return requests.length?requests.shift()():reply;
    }}
  };
  vm.runInNewContext(script('managed-reports'),{window});
  const ui=window.managedReports;
  ui.init({draw(){}});
  return {
    workspace,snapshot,reply,requests,handlers,
    get phase(){return phase;},get draft(){return draft;},get dialog(){return editor;},
    async start(){await ui.configure(snapshot,()=>true);ui.open('preset');},
    wait:()=>ui.configure(null,()=>false),
    resume:()=>ui.configure(snapshot,()=>true)
  };
}

test('managed reports retain a draft without authorizing writes during a snapshot gap',async()=>{
  const f=refreshEditor();
  await f.start();
  const canSave=f.handlers[0];
  assert.ok(canSave()&&f.dialog.valid());
  await f.wait();
  assert.equal(f.draft,'new variant');
  assert.ok(!canSave()&&!f.dialog.valid());
  f.requests.push(()=>{throw Error('catalog unavailable');});
  await f.resume();
  assert.ok(!canSave()&&!f.dialog.valid());
  assert.equal(f.draft,'new variant');
  await f.wait();
  await f.resume();
  assert.deepEqual(f.handlers,[canSave]);
  assert.ok(canSave()&&f.dialog.valid());
  assert.equal(f.phase,'');
  assert.equal(f.draft,'new variant');
});

test('managed reports never revive a draft across owners or delayed catalog checks',async()=>{
  for(const change of ['session','profile','epoch','revision','unavailable']){
    const f=refreshEditor();
    await f.start();
    const canSave=f.handlers[0];
    await f.wait();
    let send;
    f.requests.push(()=>new Promise(resolve=>{send=resolve;}));
    const early=f.resume();
    assert.equal(typeof send,'function');
    assert.ok(!canSave());
    if(change==='session')f.workspace.workspace_token='two';
    if(change==='profile')f.snapshot.preset_scope='profile-b';
    if(change==='unavailable')f.workspace.available=false;
    await f.wait();
    const next=copy(f.reply);
    if(change==='epoch')next.scope='b'.repeat(64);
    if(change==='revision')next.state.stamp.revision++;
    f.requests.push(()=>next);
    await f.resume();
    send(f.reply);
    await early;
    assert.ok(!canSave()&&!f.dialog.valid(),change);
    assert.equal(f.draft,change==='revision'?'new variant':'',change);
    if(change==='revision')assert.equal(f.phase,'stale');
    if(change!=='unavailable')assert.ok(f.handlers.at(-1)(),change);
  }
});

test('managed reports isolate personal variants across views, epochs and sessions', async () => {
  const reg=registry(), first=profile(), host=first.api.open(scope,()=>true);
  const brief=first.api.blank(reg.views[0],'2026-01-17');
  brief.name='Коротко';
  brief.blocks=['chart'];
  await host.save([brief]);
  const check=first.api.duplicate(brief);
  check.name='Сверка';
  check.period={kind:'fixed',first:'2026-01-10',last:'2026-01-17'};
  check.sources={kind:'only',ids:sourceIds.slice()};
  check.blocks=['table'];
  const another={...first.api.duplicate(check),view:b};
  await host.save([brief,check,another]);
  const reopen=profile(first.store).api;
  const saved=reopen.open(scope,()=>true);
  assert.deepEqual(copy(saved.items),copy([brief,check,another]));
  assert.notEqual(check.id,brief.id);
  assert.deepEqual(copy(reopen.query(brief,reg,'2026-02-01').window),{kind:'fixed',period:{first:'2026-02-01',last:'2026-02-28'}});
  assert.deepEqual(copy(reopen.query(check,reg,'2026-02-01').window),{kind:'fixed',period:{first:'2026-01-10',last:'2026-01-17'}});
  reg.sources.push({id:'3'.repeat(32)});
  reg.sources[0].archived=true;
  assert.equal(reopen.query(brief,reg,'2026-02-01').sources.kind,'all');
  assert.deepEqual(copy(reopen.query(check,reg,'2026-02-01').sources.ids),sourceIds);
  reg.sources.shift();
  assert.throws(()=>reopen.query(check,reg,'2026-02-01'),/источник/i);
  assert.equal(reopen.open('f'.repeat(64),()=>true).items.length,0);
  assert.equal(profile().api.open(scope,()=>true).items.length,0);
  const archived={...check,archived:true};
  await saved.save([brief,archived,another]);
  assert.equal(reopen.open(scope,()=>true).items[1].archived,true);
  await saved.save([brief,check,another]);
  assert.equal(reopen.open(scope,()=>true).items[1].archived,false);
});

test('managed reports reject stale writes, forged grants and unknown definitions without data loss',async()=>{
  const {api,store,localStorage}=profile(),reg=registry();
  const p=api.blank(reg.views[0],'2026-01-01');
  const host=api.open(scope,()=>true),race=api.open(scope,()=>true);
  await host.save([p]);
  const saved=[...store.entries()];
  await assert.rejects(race.save([p]),/измен[её]н/i);
  const offline=api.open(scope,()=>false);
  await assert.rejects(offline.save([{...p,name:'Ждёт подтверждения'}]),/после обновления данных/);
  assert.deepEqual([...store.entries()],saved);
  for (const bad of [{path:'private'},{review:'ticket'},{blocks:[]},{blocks:['table','table']},
                     {sources:{kind:'only',ids:[]}},{sources:{kind:'only',ids:[a,a]}},
                     {period:{kind:'fixed',first:'2026-02-29',last:'2026-03-01'}}]) {
    await assert.rejects(host.save([{...p,...bad}]));
  }
  const other=api.duplicate(p);
  other.name=p.name.toUpperCase();
  await assert.rejects(host.save([p,other]));
  assert.throws(()=>api.query({...p,definition:2},reg,'2026-01-10'),/верс/i);
  localStorage.setItem=()=>{throw Error('disk');};
  await assert.rejects(host.save([{...p,name:'Исправление'}]),/сохран/i);
  assert.deepEqual([...store.entries()],saved);
  store.set(saved[0][0],'{invalid');
  const broken=api.open(scope,()=>true);
  assert.ok(broken.warning);
  await assert.rejects(broken.save([p]));
  assert.equal(store.get(saved[0][0]),'{invalid');
});


test('managed reports order variants within one view without moving another view or cloning facts',async()=>{
  const reg=registry(), actor=profile(), store=actor.api.open(scope,()=>true);
  const values=[0,1,0,0,1].map((n,i)=>({...actor.api.blank(reg.views[n]),name:'Вариант '+(i+1)}));
  values[2].archived=true;
  const reordered=actor.api.ordered(values,values[3],0);
  assert.deepEqual(copy(reordered.map(v=>v.name)),[4,2,1,3,5].map(i=>'Вариант '+i));
  assert.equal(reordered[1],values[1]);
  assert.equal(reordered[4],values[4]);
  assert.equal(reordered[3].archived,true);
  assert.throws(()=>actor.api.ordered(values,values[0],3));
  assert.throws(()=>actor.api.ordered(values,{...values[1],view:a},0));
  const cloned=actor.api.duplicate(values[0]);
  const created=actor.api.ordered(reordered,cloned,1);
  assert.equal(created.length,6);
  await store.save(created);
  assert.deepEqual(copy(actor.api.open(scope,()=>true).items.filter(i=>i.view===a).map(i=>i.id)),
    [values[3].id,cloned.id,values[0].id,values[2].id]);
  assert.equal(values[0].name,'Вариант 1');
});

test('managed reports preserve old settings and pin optional analytics to one selection',async()=>{
  const reg=registry(), scopeA=profile(), api=scopeA.api;
  const old=api.blank(reg.views[0]);
  assert.equal(api.layout(old).layout,'stacked','table before chart in new presets');
  delete old.presentation;
  assert.equal(api.layout(old).layout,'auto','preserve the previous saved layout');
  const classic=copy(old);
  const item={...api.duplicate(old),blocks:['chart','table','trend','comparison','detail'],
    presentation:{layout:'stacked',chart:'dot',comparison:{kind:'fixed',first:'2024-02-01',last:'2024-02-29'}}};
  const host=api.open(scope,()=>true);
  await host.save([old,item]);
  const [saved,other]=profile(scopeA.store).api.open(scope,()=>true).items;
  assert.deepEqual(copy(saved),classic);
  assert.deepEqual(copy(other),copy(item));
  assert.equal(api.options(saved),null);
  assert.deepEqual(copy(api.options(other,50)),{trend:true,detail:{offset:50,limit:50},
    comparison:{kind:'fixed',period:{first:'2024-02-01',last:'2024-02-29'}}});
  for(const mod of [{layout:'hidden'},{chart:'script'},{comparison:{kind:'off'}},
    {comparison:{kind:'fixed',first:'2024-02-30',last:'2024-03-01'}},
    {comparison:{kind:'previous',unexpected:'x'}}]) {
    assert.throws(()=>api.validate([{...item,presentation:{...item.presentation,...mod}}]));
  }
  assert.throws(()=>api.validate([{...old,blocks:['comparison']}]));
  assert.deepEqual(copy(api.options({...old,blocks:['detail']})),
    {detail:{offset:0,limit:50},trend:false,comparison:{kind:'off'}});
});

test('managed reports show percentage points separately and never average ratios',()=>{
  const window={};
  for(const f of ['managed-elements','managed-projection'])vm.runInNewContext(script(f),{window});
  const {difference}=window.managedProjection;
  assert.deepEqual(copy(difference(100/3,50,2)),['-16,67','-33,33']);
  assert.deepEqual(copy(difference(400/15,50,2)),['-23,33','-46,67']);
  assert.deepEqual(copy(difference(0,0,0)),['0','—']);
  assert.deepEqual(copy(difference(0,null,2)),['—','—']);
  assert.deepEqual(copy(difference(null,1,2)),['—','—']);
  assert.deepEqual(copy(difference(6,0,2)),['6,00','—']);
  assert.deepEqual(copy(difference(-3,-2,1)),['-1,0','—']);
  assert.throws(()=>difference(1e308,-1e308,2),/диапазон/);
});

test('managed reports reuse formatters for detail cells without changing numeric text',()=>{
  const scope=vm.createContext({window:{}});
  // Count per-call locale setup as well as explicit constructors, without
  // changing the host realm or using an elapsed-time threshold in CI.
  vm.runInContext(`
    let setups=0;
    const Native=Intl.NumberFormat;
    Intl.NumberFormat=class extends Native { constructor(...args){super(...args);setups++;} };
    for(const proto of [Number.prototype,BigInt.prototype]){
      const native=proto.toLocaleString;
      proto.toLocaleString=function(...args){setups++;return native.apply(this,args);};
    }
  `,scope);
  vm.runInContext(script('managed-elements'),scope);
  const {number}=scope.window.managedElements;
  assert.equal(number(null),'—');
  const values=[-0,0,-0.005,1.005,1e-8,12345.678,-1234567890.125,0n,10n**25n];
  for(let digits=0;digits<=8;digits++){
    const expected=values.map(n=>n.toLocaleString('ru-RU',{minimumFractionDigits:digits,maximumFractionDigits:digits}));
    for(let pass=0;pass<3;pass++)assert.deepEqual(values.map(n=>number(n,digits)),expected);
  }
  assert.equal(number(8.5),'8,50');
  assert.ok(vm.runInContext('setups',scope)<=9,'reuse the formatter for each supported precision');
});

test('managed reports round one ratio consistently across all blocks and the total',()=>{
  const window={managedPresets:{layout:()=>({chart:'bars'})}};
  for(const file of ['managed-elements','managed-projection'])vm.runInNewContext(script(file),{window});
  const {build}=window.managedProjection;
  const divisions=['А','Б','В','Г'].map((name,id)=>({id,name}));
  const registry={divisions,sources:[{id:1,name:'Пункт'}]};
  const spec={fields:['Сумма','Объём'].map(name=>({name,digits:3,unit:''})),result:'Доля',
    unit:'%',digits:0,formula:{op:'ratio',numerator:0,denominator:1,factor:'100'}};
  const view={versions:[spec],classic:false,name:'Сводка'};
  const item={sources:{kind:'all'},blocks:['table','comparison','chart','trend','detail'],
    definition:1,sort:'default',metric:'result'};
  const period={first:'2026-01-02',last:'2026-01-02'};
  const metric=(n,d)=>({sums:[n,d],known:[1,1],rows:1,result:d?n/d*100:null});
  function summary(total){
    return {period,documents:1,days:1,stamp:{revision:9},partial:[],excluded_versions:[],total,
      divisions:divisions.map(({id})=>({id,metrics:id===0?total:metric(null,null)}))};
  }
  const project=(metrics,prior)=>build(registry,view,item,{
    summary:summary(metrics),baseline:summary(prior),trend:[{period,documents:1,metrics}],
    detail:[{period,source:1,division:0,work:'А / Б\nВ',metrics}]
  },{offset:0,limit:50});
  for(const sign of [1,-1]){
    const m=metric(sign*201,200);
    const shown=String(sign*101);
    const {meta,blocks}=project(m,metric(0,1));
    assert.equal(meta.find(([label])=>label==='Результат')[1],shown+' %');
    for(const [i,index] of [3,1,1,1,6].entries()){
      assert.equal(blocks[i].rows[0][index],shown);
      assert.equal(blocks[i].footer[index],shown);
    }
    assert.deepEqual(copy(blocks[1].rows[0].slice(1)),[shown,'0',shown,'—']);
    assert.equal(project(metric(0,1),m).blocks[1].rows[0][2],shown);
    assert.equal(blocks[2].bars[0],m.result);
    assert.equal(blocks[4].rows[0][3],'А / Б\nВ');
  }
  const unknown={...metric(201,200),result:null};
  assert.equal(project(unknown,unknown).blocks[0].footer[3],'—');
  view.classic=true;spec.digits=2;spec.unit='руб.';spec.formula.factor='1';
  const classic={...metric(0.009,0.2),paired_sum:0.0081,paired_quantity:0.18,
    result:0.0081/0.18,known_per_quantity:0.009/0.2};
  const base={...classic,paired_sum:null,paired_quantity:null,result:null};
  const [table,comparison]=project(classic,base).blocks;
  assert.deepEqual(copy(table.footer.slice(-2)),['0,05','0,05']);
  assert.deepEqual(copy(comparison.rows[0].slice(1)),['0,05','—','—','—']);
  assert.deepEqual(copy(project(base,base).blocks[0].footer.slice(-2)),['—','0,05']);
  item.metric=0;
  assert.equal(project(classic,base).blocks[2].footer[1],'0,009');
});

test('managed reports round signed comparison differences only after comparing unrounded ratios',()=>{
  const window={};
  for(const file of ['managed-elements','managed-projection'])vm.runInNewContext(script(file),{window});
  const {build,difference}=window.managedProjection;
  const divisions=['Север','Восток','Юг','Запад'].map((name,id)=>({id,name}));
  const fields=['Выпущено','Время'].map((name,i)=>({name,digits:0,unit:i?'ч':'шт'}));
  const spec={fields,result:'Темп',unit:'шт/ч',digits:2,formula:{op:'ratio',numerator:0,denominator:1,factor:'1'}};
  const view={versions:[spec],name:'Темп',classic:false};
  const item={sources:{kind:'all'},blocks:['comparison'],definition:1,sort:'default',metric:'result'};
  function snapshot(date,values,total){
    const metrics=([a,b],rows=b?1:0)=>({sums:[a,b],result:b?a/b:null,rows,known:[rows,rows]});
    return {period:{first:date,last:date},documents:1,days:1,stamp:{revision:31},partial:[],excluded_versions:[],
      divisions:values.map((pair,id)=>({id,metrics:metrics(pair)})),total:metrics(total,3)};
  }
  const current=snapshot('2026-01-02',[[201,200],[3,2000],[0,1],[null,null]],[204,2201]);
  const prior=snapshot('2026-01-01',[[200,200],[2,2000],[0,1],[null,null]],[202,2201]);
  const compare=(summary,baseline)=>copy(build({divisions,sources:[]},view,item,{summary,baseline}).blocks[0]);
  const forward=compare(current,prior);
  assert.deepEqual(forward.rows,[
    ['Север','1,01','1,00','0,01','0,50'],
    ['Восток','0,00','0,00','0,00','50,00'],
    ['Юг','0,00','0,00','0,00','—'],
    ['Запад','—','—','—','—']
  ]);
  assert.deepEqual(forward.footer,['Итого','0,09','0,09','0,00','0,99']);
  assert.deepEqual(compare(prior,current).rows[0].slice(3),['-0,01','-0,50']);
  // 211/2200 - 1/11 = 11/2200. Subtracting even the decimal strings of the two results loses the tie.
  const single=(date,n,d)=>snapshot(date,[[n,d],[0,1],[0,1],[null,null]],[n,d+2]);
  const next=single('2026-01-02',211,2200), old=single('2026-01-01',1,11);
  assert.deepEqual(compare(next,old).rows[0].slice(3),['0,01','5,50']);
  // Extra non-paired quantities cannot change the classic comparison.
  view.classic=true;
  for (const data of [next,old]) {
    for (const m of [...data.divisions.map(row=>row.metrics),data.total]) {
      [m.paired_sum,m.paired_quantity]=m.sums;
      if (m.rows) m.sums[1]+=100;
    }
  }
  assert.deepEqual(compare(next,old).rows[0].slice(3),['0,01','5,50']);
  assert.deepEqual(copy(difference(50.005,50,2,[10001,20000,100],[1,2,100])),['0,01','0,01']);
  assert.equal(difference(0.99995,1,2)[1],'-0,01');
  assert.equal(difference(1.0049999999999997,1,2)[0],'0,00');
  assert.equal(difference(1.0050000000000001,1,2)[0],'0,01');
  assert.deepEqual(copy(difference(9.996,9.994,2)),['0,00','0,02']);
  assert.deepEqual(copy(difference(1.5e-7,1e-7,8)),['0,00000005','50,00']);
});

function outputTools(){
  const controls = {};
  const el = (_,attrs={}) => {
    const item={...attrs,setAttribute(k,v){this[k]=v;}};
    if (item.id) controls[item.id]=item;
    return item;
  };
  const button=(text,onclick,id)=>el('button',{id,onclick,text});
  const select=(id,_,value)=>el('select',{id,value});
  const window={managedElements:{el,button,select,box:()=>({}),message:error=>error.message}};
  vm.runInNewContext(script('managed-output'),{window,document:{}});
  return {api:window.managedOutput,controls};
}

test('managed reports export every detail once and stop on cancellation or a short read', async()=>{
  const {api:{complete}}=outputTools();
  const all=Array.from({length:1051},(_,i)=>[String(i)]);
  const table={kind:'table',rows:[['Итог']]};
  const detail={kind:'detail',headers:['Работа'],page:{offset:50,count:all.length},
    rows:all.slice(50,100),lines:items=>items};
  const projection={meta:[],blocks:[table,detail]};
  const calls=[];
  const more=async(offset,limit)=>{calls.push(offset);return all.slice(offset,offset+limit);};
  const ok=()=>{};
  const read=(kind,actions={more},ensure=ok)=>complete(projection,kind,actions,ensure,ok);
  assert.deepEqual(copy((await read('table')).blocks),[table]);
  assert.deepEqual(calls,[]);
  const full=await read('all');
  assert.deepEqual(copy(full.blocks[1].rows),all);
  assert.equal(calls[0],0);
  assert.ok(calls.length>=2);
  detail.page.offset=0;
  detail.rows=all.slice(0,50);
  calls.length=0;
  assert.deepEqual(copy((await read('detail')).blocks[0].rows),all);
  assert.equal(calls[0],50);
  await assert.rejects(read('all',{more:async()=>[]}),/изменились/);
  calls.length=0;
  await assert.rejects(read('detail',{more},()=>{if(calls.length)throw Error('отмена');}),/отмена/);
  assert.deepEqual(calls,[50]);
  detail.page.count=500001;
  await assert.rejects(read('all'),/большой/);
  assert.deepEqual(calls,[50]);
});

test('managed reports preflight the combined cell count before fetching any detail page',async()=>{
  const {api:{complete}}=outputTools();
  const small=kind=>({kind,headers:Array(5).fill('h'),rows:Array(4).fill(Array(5).fill('1'))});
  const table=small('table'), comparison=small('comparison');
  const row=Array(8).fill('1'), noop=()=>{};
  let calls=0;
  const detail={kind:'detail',headers:Array(8).fill('h'),page:{count:62495,offset:0},
    rows:Array(50).fill(row),lines:batch=>batch};
  const more=async(start,limit)=>{
    ++calls;
    return Array(Math.min(limit,detail.page.count-start)).fill(row);
  };
  const read=(blocks,kind='all')=>complete({meta:[],blocks},kind,{more},noop,noop);
  const blocks=[table,comparison,detail];
  const exact=await read(blocks);
  assert.equal(exact.blocks[2].rows.length,62495); // 40 + 62,495 * 8 = 500,000
  assert.ok(calls>0);
  detail.page.count++;
  calls=0;
  for(const offset of [0,50]){
    detail.page.offset=offset;
    await assert.rejects(read(blocks),/Слишком большой отчёт/);
    await assert.rejects(read([detail,table,comparison]),/Слишком большой отчёт/);
    assert.equal(calls,0);
  }
  assert.equal((await read(blocks,'table')).blocks[0],table);
  assert.equal(calls,0);
  assert.equal((await read(blocks,'detail')).blocks[0].rows.length,62496);
  assert.ok(calls>0);
});

test('managed reports count UTF-16 units across visible and fetched rows before requesting more',async()=>{
  const {api:{complete}}=outputTools();
  const empty=['',''], noop=()=>{};
  const prefix='😀'.repeat(7999999);
  for(const offset of [0,50]){
    for(const suffix of ['ab','abc']){
      let calls=0;
      const detail={kind:'detail',headers:['a','b'],page:{count:551,offset},
        rows:Array(50).fill(empty),lines:batch=>batch};
      if(!offset) detail.rows[0]=[prefix,''];
      const more=async(start,limit)=>{
        ++calls;
        const rows=Array(Math.min(limit,551-start)).fill(empty);
        if(calls===1) rows[0]=offset?[prefix,suffix]:[suffix,''];
        return rows;
      };
      const promise=complete({blocks:[detail]},'all',{more},noop,noop);
      if(suffix==='ab') assert.equal((await promise).blocks[0].rows.length,551);
      else await assert.rejects(promise,/Слишком большой отчёт/);
      assert.equal(calls,suffix==='ab'?2:1);
    }
  }
});

test('managed reports abandon an uncommitted save when leaving and returning to the same view',async()=>{
  const {api,controls}=outputTools();
  const requests=[];
  let visit=0;
  const stamp={revision:2};
  const projection={meta:[],blocks:[{kind:'table',rows:[['А']]}]};
  const send=async req=>{
    requests.push(req.kind);
    if(req.kind==='choose_csv'){
      ++visit;
      return {kind:'destination',ticket:'one'};
    }
    assert.equal(req.kind,'dismiss');
    assert.equal(req.selection,'one');
  };
  api.toolbar(projection,{valid:()=>true,stamp,send,get visit(){return visit;}});
  await controls.mdCsv.onclick();
  assert.deepEqual(requests,['choose_csv','dismiss']);
  assert.match(controls.mdOutputStatus.textContent,/отменена/);
  assert.equal(controls.mdCsv.disabled,false);
});
