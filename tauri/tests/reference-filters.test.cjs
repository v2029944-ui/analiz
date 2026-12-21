'use strict';
const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

async function fixture(storage = new Map(), width = 1440, timers = {setTimeout,clearTimeout}) {
  const elements = new Map();
  const lists = new Map();
  function element(tag) {
    return {tag,value:'',dataset:{}, options: [], style: {setProperty() {},removeProperty() {}}, classList: {toggle() {}},
      append(...children) { this.options.push(...children); }, prepend(...children) { this.options.unshift(...children); },
      replaceChildren(...children) { this.options = children; },
      querySelector(selector) {
        return selector==='[aria-pressed=true]'?this.options.find(child=>child.attrs?.['aria-pressed']==='true'):null;
      },
      querySelectorAll(selector) {
        return this.options.flatMap(child=>[
          ...(selector==='input[type=checkbox]'&&child.tag==='input'&&child.type==='checkbox'?[child]:[]),
          ...(child.querySelectorAll?.(selector)||[])
        ]);
      },
      attrs:{}, isConnected: true, focus() {}, closest() {return {close(){}};},
      addEventListener() {}, hasAttribute(name) {return name in this.attrs;}, setAttribute(name,value) {this.attrs[name]=value;}, removeAttribute(name) {delete this.attrs[name];}, getBoundingClientRect() { return {height: 40}; }, getClientRects() { return [this.getBoundingClientRect()]; },
    };
  }
  function one(selector) {
    if (!elements.has(selector)) elements.set(selector, element());
    return elements.get(selector);
  }
  one('.filter-fold').querySelector = one;
  const panel = one('#reportShell');
  panel.querySelector = one;
  panel.querySelectorAll = selector => {
    const n = {'[data-date]':2, '[data-shift]':2}[selector] || 0;
    if (!lists.has(selector)) lists.set(selector, Array.from({length:n}, element));
    return lists.get(selector);
  };
  one('#sharedHeader').querySelector = () => ({getBoundingClientRect: () => ({left:Math.max(32,(width-1480)/2+32)})});
  one('#refRoot').getBoundingClientRect = () => ({left:0});
  const document = {createElement: element, getElementById: id => id === 'refNative' ? null : one('#'+id)};
  const calls = [], seen = [], notices = [];
  const weeks = ['2026-11-04','2026-11-06','2026-11-16'];
  const window = {addEventListener() {}, referenceResults: {beginScopeChange() {},failScopeChange() {},refresh(scope) {seen.push(scope);}}};
  const choices=[{key:'group:1',kind:'group',name:'Ремонт'},{key:'work:p',kind:'work',name:'Покраска'}];
  let dialog,modal;
  window.referenceDesktop={dialog(){
    const listeners=new Map();
    modal={open:true,addEventListener(name,fn){listeners.set(name,fn);},close(){this.open=false;listeners.get('close')?.();}};
    dialog=element();
    dialog.append=child=>{child.closest=()=>modal;dialog.options.push(child);};
    return dialog;
  },setDialogApply(action){dialog.append(action);}};
  window.sqlRowScroll={attach(){},reset(){}};
  function checkboxInDialog(text) {
    const visit=node=>node.options.some(child=>child.textContent===text)?node.options[0]:node.options.map(visit).find(Boolean);
    return visit(dialog);
  }
  function findInDialog(text) {
    const visit=node=>node.textContent===text||node.attrs?.['aria-label']===text?node:node.options.map(visit).find(Boolean);
    return visit(dialog);
  }
  const ui = window.unifiedUI = {revision:1, notice(message) {notices.push(message);}, onSnapshot(fn) {this.configure = fn;}, api:{
    ...require('../../tests/fixtures/calendar-transport.js'),
    async nativeDailyFilterContext({scope}){
      const id=scope.data.source_id;
      calls.push(['scope',id,scope.revision]);
      if(id==='b'&&ui.hold)await ui.hold;
      if(id==='b'&&ui.fail)throw Error('fixture');
      const last=id==='b'?'2025-02-01':'2026-11-29';
      return {revision:scope.revision,data:scope.data,sources:ui.sources||[{id:'a',name:'Первый'},{id:'b',name:'Второй'}],
        first_day:id==='b'?'2024-12-01':'2024-01-03',last_day:last};
    },
    async unifiedNameOptions() { calls.push('catalog');return {total_rows:choices.length}; },
    async unifiedWorkPickerAtPage(revision,search,page,parent){
      calls.push(['picker',revision,search,page,parent]);
      const rows=parent?ui.groupMembers:choices;
      return {total_rows:rows.length,rows,has_omitted_names:ui.hiddenNames===true};
    },
    async unifiedSelectedNameOptions(rev,keys){return {total_rows:choices.length,rows:choices.filter(row=>keys.includes(row.key))};},
    async unifiedPeriodOptions(revision,kind,group,after,limit,day) {
      calls.push([kind,day]);
      if(kind==='week'&&ui.hold)await ui.hold;
      if (kind === 'week' && ui.fail) throw Error('fixture');
      if (day) return {rows:weeks.filter(start=>start<=window.referenceCalendar.period(day,'month')[1] && day<=window.referenceCalendar.day(start,6))
        .map(start=>({start,end:window.referenceCalendar.day(start,6)}))};
      return ui.periodOptions?.[kind]||{
        min:{day:'2024-01-03',week:weeks[0],month:'2024-12-01'}[kind],
        max:{day:'2026-11-29',week:weeks.at(-1),month:'2025-02-01'}[kind]
      };
    }
  }};
  window.localStorage={getItem:key=>storage.get(key),setItem:(key,value)=>storage.set(key,value)};
  const getComputedStyle=()=>({getPropertyValue:key=>({
    '--filter-sidebar-min-width':'208px','--filter-sidebar-max-width':'272px','--filter-sidebar-gap':'12px',
    '--filter-at-side':one('#refRoot').dataset.filterSidebar?'1':''
  })[key]||''});
  const observer=class {observe(){}};
  const ctx={window,document,AbortController,getComputedStyle,matchMedia:()=>({matches:width<=680}),ResizeObserver:observer,IntersectionObserver:observer,...timers};
  const run = name => vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../'+name+'.js'),'utf8'),ctx);
  run('analysis-summary');
  run('native-period-selection');
  run('reference-calendar');
  let draft;
  window.referenceCalendar={...window.referenceCalendar,open:options=>{draft=options;}};
  run('reference-filters');
  const controls = window.referenceFilters;
  const date = panel.querySelectorAll('[data-date]')[0];date.dataset={date:'start'};
  panel.querySelectorAll('[data-shift]')[1].dataset.shift='1';
  controls.init();await ui.configure({revision:1,org_names:['A']});
  const activate=async()=>{window.sharedWorkspace={state:{mode:'shared',folder:'/fixture',daily_source_filters:true,workspace_token:'f32'}};
    await ui.configure({revision:1,org_names:['A']});};
  const source=async name=>{
    const n=one('#referenceData');n.onclick({currentTarget:n});findInDialog(name).onclick();
    await new Promise(r=>setImmediate(r));
  };
  const selectPeriod=value=>{const n=one('[data-period-selection]');n.value=value;return n.onchange();};
  return {selectPeriod, controls, calls, ui, activate, source, seen, notices, one, panel, choices, window, findInDialog, checkboxInDialog, closeDialog:()=>modal.close(), draft:()=>draft, open:()=>{date.onclick();return draft;}};
}


test('weekly filters retain complete calendar weeks for both daily ranges',async()=>{
  const {controls,open,one,selectPeriod,draft}=await fixture();
  await selectPeriod('week:single');
  const d=open();
  assert.equal(d.weeksForDay,undefined);
  await d.apply('2026-11-07','week');
  assert.equal(controls.scope.type,'day');
  assert.equal(controls.scope.from,'2026-11-02');
  assert.equal(controls.scope.to,'2026-11-08');
  const compare=one('[data-compare]');compare.value='custom';await compare.onchange();
  await draft().apply('2026-10-31','week');
  assert.equal(controls.scope.baseFrom,'2026-10-26');
  assert.equal(controls.scope.baseTo,'2026-11-01');
});


test('year-ago monthly scope uses inclusive day bounds for leap February',async()=>{
  const {controls,selectPeriod,open,one}=await fixture();
  await selectPeriod('month:single');
  await open().apply('2025-02-01','month');
  const compare=one('[data-compare]');compare.value='year';await compare.onchange();
  assert.equal(controls.scope.displayBaseTo,'2024-02-29');
  assert.equal(controls.scope.baseTo,'2024-02-29');
});


test('a failed named bounds read retries before publishing and reuses catalog metadata',async()=>{
  const {controls,calls,activate,source,ui}=await fixture();
  await activate();
  const count=()=>calls.filter(v=>v==='catalog').length;
  const reads=count();
  ui.fail=true;await source('Второй');
  assert.equal(controls.scope,null);
  await controls.setMetric('count');
  assert.equal(controls.scope,null);
  ui.fail=false;await controls.setMetric('amount');
  assert.equal(controls.scope.data.source_id,'b');
  assert.equal(count(),reads);
  await ui.configure({revision:1,org_names:['B']});
  assert.equal(count(),reads+1);
});


test('pending named bounds disable date shifts and preserve the applied date windows',async()=>{
  const {controls,panel,activate,source,ui,one}=await fixture();
  await activate();
  const dates=['from','to','baseFrom','baseTo'];
  const previous=dates.map(key=>controls.scope[key]);
  let release;
  ui.hold=new Promise(resolve=>{release=resolve;});
  await source('Второй');
  const next=panel.querySelectorAll('[data-shift]')[1];
  assert.equal(next.disabled,true);
  release();await new Promise(r=>setImmediate(r));
  assert.deepEqual(dates.map(key=>controls.scope[key]),previous);
  assert.equal(controls.scope.data.source_id,'b');
  assert.equal(next.disabled,false);
  await source('Первый');ui.fail=true;await source('Второй');
  assert.equal(next.disabled,true);
  ui.fail=false;await one('[data-retry-periods]').onclick();
  assert.deepEqual(dates.map(key=>controls.scope[key]),previous);
});

test('a daily calendar draft cannot change a new snapshot with the same revision', async () => {
  const {controls,open,ui}=await fixture();
  const draft=open();
  await ui.configure({revision:1,org_names:['B']});
  const current=controls.scope;
  await draft.apply('2026-11-05','week');
  assert.equal(controls.scope,current);
});

test('calendar bounds follow the source and still allow an explicit search for missing reports',async()=>{
  const {controls,selectPeriod,open,one,draft,ui}=await fixture();
  await selectPeriod('day:range');
  const calendar=open();
  assert.equal(calendar.allowed.has('2024-01-02'),false);
  assert.equal(calendar.allowed.has('2024-01-03'),true);
  assert.equal(calendar.allowed.has('2025-01-01'),true);
  assert.equal(calendar.allowed.has('2026-11-30'),false);
  const before=controls.scope;
  await calendar.apply('2024-01-02','day');
  assert.equal(controls.scope,before);
  await calendar.apply('2024-01-02','day',null,true);
  assert.equal(controls.scope.from,'2024-01-02');
  const end=one('[data-base-start]');
  await end.onclick();
  assert.equal(draft().allowed.has('2024-01-02'),false);
  await selectPeriod('month:single');
  assert.equal(open().allowed.has('2024-01-01'),true,'a partly covered month stays selectable');
  ui.periodOptions={day:{min:null,max:null}};
  await ui.configure({revision:1,org_names:['B']});
  assert.equal(open().outsideLabel,null,'an empty source keeps its calendar usable');
});


test('a calendar opened from a draft uses the selected source and current revision',async()=>{
  const {controls,calls,activate,source,selectPeriod,draft,panel}=await fixture();
  await activate();
  const before=controls.scope;
  controls.openFilters();
  await selectPeriod('month:single');
  await source('Второй');
  assert.ok(!calls.some(call=>call[0]==='scope'&&call[1]==='b'));
  await panel.querySelectorAll('[data-date]')[0].onclick();
  const calendar=draft();
  assert.deepEqual(calls.at(-1),['scope','b',1]);
  assert.equal(calendar.initial,'2025-02-28');
  assert.equal(calendar.allowed.has('2024-11-01'),false);
  assert.equal(calendar.allowed.has('2025-02-01'),true);
  assert.equal(calendar.allowed.has('2025-03-01'),false);
  await calendar.apply('2024-12-01','month');
  assert.equal(controls.scope,before);
});

test('the all-works label does not undercount groups with names also used by works', async () => {
  const {one}=await fixture();
  assert.equal(one('[data-pick=works]').textContent,'Все работы и группы');
});

test('mixed work results mark only groups with a folder icon', async () => {
  const {one,findInDialog}=await fixture();
  one('[data-pick=works]').onclick();
  await new Promise(resolve=>setImmediate(resolve));
  assert.equal(findInDialog('Ремонт (группа)').className,'work-group-option');
  assert.notEqual(findInDialog('Покраска').className,'work-group-option');
});

test('the full list exposes ungrouped names, keeps selections and separates catalog and page counts', async () => {
  const {one,ui,findInDialog,checkboxInDialog,choices,controls}=await fixture();
  const pageCalls=[];
  ui.api.unifiedWorkPickerAtPage=async()=>({rows:[choices[0]],total_rows:1});
  ui.api.unifiedNameOptionsAtPage=async(...args)=>{
    pageCalls.push(args);
    return {rows:choices,total_rows:choices.length};
  };
  one('[data-pick=works]').onclick();
  await new Promise(resolve=>setImmediate(resolve));
  assert.equal(findInDialog('Покраска'),undefined);
  findInDialog('Снять выбор').onclick();
  const group=checkboxInDialog('Ремонт (группа)');
  group.checked=true;group.onchange();
  assert.ok(findInDialog('Во всём списке выбрано 1 из 2'));
  await findInDialog('Показать весь список').onclick();
  assert.deepEqual(pageCalls,[[1,'',0,50]]);
  assert.equal(checkboxInDialog('Ремонт (группа)').checked,true);
  const work=checkboxInDialog('Покраска');
  assert.equal(work.checked,false);
  assert.equal(work.disabled,false);
  work.checked=true;work.onchange();
  await findInDialog('Сначала группы').onclick();
  assert.equal(findInDialog('Покраска'),undefined);
  assert.ok(findInDialog('Во всём списке выбрано 2 из 2'));
  findInDialog('Применить').onclick();
  assert.deepEqual([...controls.scope.selectedKeys],choices.map(row=>row.key));
});

test('switching the list uses the current search and drops late full-catalog responses', async () => {
  const {one,ui,findInDialog,choices}=await fixture();
  let release;
  const requests=[];
  ui.api.unifiedWorkPickerAtPage=async()=>({rows:[choices[0]],total_rows:1});
  ui.api.unifiedNameOptionsAtPage=(...args)=>{
    requests.push(args);
    return new Promise(resolve=>{release=resolve;});
  };
  one('[data-pick=works]').onclick();
  await new Promise(resolve=>setImmediate(resolve));
  const search=findInDialog('Найти работу');
  search.value=' ремонт ';search.oninput();
  const full=findInDialog('Показать весь список').onclick();
  assert.deepEqual(requests,[[1,'ремонт',0,50]]);
  assert.equal(findInDialog('Применить').disabled,true);
  await findInDialog('Сначала группы').onclick();
  release({rows:[choices[1]],total_rows:1});
  await full;
  assert.equal(findInDialog('Покраска'),undefined);
  assert.ok(findInDialog('Ремонт (группа)'));
  assert.equal(findInDialog('Применить').disabled,false);
});

test('deselecting a group leaves thousands of other works in scope and passes only the excluded key', async () => {
  const {ui,one,findInDialog,checkboxInDialog,choices,controls}=await fixture();
  const groupRow=choices[0];
  const requests=[];
  ui.api.unifiedNameOptions=async()=>({total_rows:5871,work_counts:{selected:0,total:5870}});
  ui.api.unifiedWorkPickerAtPage=async()=>({rows:[groupRow],total_rows:1});
  ui.api.unifiedSelectedNameOptions=async(revision,keys)=>{
    requests.push([revision,[...keys]]);
    return {rows:[groupRow],work_counts:{selected:70,total:5870}};
  };
  await ui.configure({revision:1,org_names:['A'],work_group_hierarchy:true});
  one('[data-pick=works]').onclick();
  await new Promise(resolve=>setImmediate(resolve));
  const group=checkboxInDialog('Ремонт (группа)');
  assert.equal(group.checked,true);
  assert.equal(group.disabled,false);
  group.checked=false;
  group.onchange();
  await new Promise(resolve=>setImmediate(resolve));
  assert.equal(group.checked,false);
  assert.ok(findInDialog('Выбрано 5800 из 5870 работ'));
  findInDialog('Применить').onclick();
  await new Promise(resolve=>setImmediate(resolve));
  assert.equal(controls.scope.allNames,true);
  assert.deepEqual([...controls.scope.excludedGroupKeys],[groupRow.key]);
  assert.deepEqual([...controls.scope.selectedKeys],[]);
  assert.deepEqual([...controls.scope.selectedNames],[]);
  assert.deepEqual(requests,[[1,[groupRow.key]],[1,[groupRow.key]]]);
  assert.equal(one('[data-pick=works]').textContent,'Выбрано 5800 из 5870 работ');
});

test('excluding a subgroup checks its siblings and leaves an indeterminate parent', async () => {
  const {ui,one,findInDialog,checkboxInDialog,choices,controls}=await fixture();
  const root={...choices[0],has_children:true};
  const subgroup={key:'group:2',kind:'group',name:'Подгруппа',ancestor_keys:[root.key],has_children:true};
  const sibling={key:'work:direct',kind:'work',name:'Прямая работа',ancestor_keys:[root.key]};
  const leaf={key:'work:leaf',kind:'work',name:'Вложенная работа',ancestor_keys:[root.key,subgroup.key]};
  const outside=choices[1];
  const flush=()=>new Promise(resolve=>setImmediate(resolve));
  await ui.configure({revision:1,org_names:['A'],work_group_hierarchy:true});
  ui.api.unifiedWorkPickerAtPage=async(revision,query,index,parent)=>{
    const rows=parent===root.key?[subgroup,sibling]:parent===subgroup.key?[leaf]:[root,outside];
    return {rows,total_rows:rows.length};
  };
  one('[data-pick=works]').onclick();
  await flush();
  findInDialog('Состав группы «Ремонт»').onclick();
  await flush();
  findInDialog('Состав группы «Подгруппа»').onclick();
  await flush();
  const parent=checkboxInDialog('Ремонт (группа)');
  const target=checkboxInDialog('Подгруппа (группа)');
  const child=checkboxInDialog('Вложенная работа');
  target.checked=false;
  target.onchange();
  assert.equal(parent.indeterminate,true);
  assert.equal(target.checked,false);
  assert.equal(target.disabled,false);
  assert.equal(child.checked,false);
  assert.equal(child.disabled,true);
  assert.equal(checkboxInDialog('Прямая работа').checked,true);
  assert.equal(checkboxInDialog('Покраска').checked,true);
  findInDialog('Применить').onclick();
  assert.deepEqual([...controls.scope.excludedGroupKeys],[subgroup.key]);

  one('[data-pick=works]').onclick();
  await flush();
  const reopened=checkboxInDialog('Ремонт (группа)');
  assert.equal(reopened.indeterminate,true);
  reopened.checked=false;
  reopened.onchange();
  findInDialog('Применить').onclick();
  assert.deepEqual([...controls.scope.excludedGroupKeys],[root.key]);

  one('[data-pick=works]').onclick();
  await flush();
  const excluded=checkboxInDialog('Ремонт (группа)');
  assert.equal(excluded.checked,false);
  excluded.checked=true;
  excluded.onchange();
  findInDialog('Применить').onclick();
  assert.equal('excludedGroupKeys' in controls.scope,false);
});

test('work picker caps excluded keys independently of the size of the catalog', async () => {
  const {ui,one,findInDialog,checkboxInDialog,controls,window}=await fixture();
  const groups=Array.from({length:51},(_,index)=>({key:'group:'+index,kind:'group',name:'Группа '+index}));
  let pager;
  ui.api.unifiedWorkPickerAtPage=async(revision,query,index)=>({rows:groups.slice(index*50,index*50+50),total_rows:groups.length});
  window.sqlRowScroll.attach=(root,options)=>{pager=options;};
  one('[data-pick=works]').onclick();
  await new Promise(resolve=>setImmediate(resolve));
  for(const row of groups.slice(0,50)){
    const checkbox=checkboxInDialog(row.name+' (группа)');
    checkbox.checked=false;
    checkbox.onchange();
  }
  await pager.go(1);
  const last=checkboxInDialog('Группа 50 (группа)');
  last.checked=false;
  last.onchange();
  assert.equal(last.checked,true);
  assert.ok(findInDialog('Можно исключить до 50 групп. Верните одну из исключённых групп, чтобы выбрать другую.'));
  findInDialog('Применить').onclick();
  assert.deepEqual([...controls.scope.excludedGroupKeys],groups.slice(0,50).map(row=>row.key));
});

test('an open work or organization picker cannot apply its draft to a replacement snapshot', async () => {
  const {controls,ui,one,findInDialog}=await fixture();
  for (const type of ['works','orgs']) {
    one('[data-pick='+type+']').onclick();
    await new Promise(r=>setImmediate(r));
    findInDialog('Снять выбор').onclick();
    await ui.configure({revision:1,org_names:['Новое подразделение']});
    const current=controls.scope;
    findInDialog('Применить').onclick();
    assert.equal(controls.scope,current);
  }
});

test('selected group keys survive refresh in the same shared folder and reset when changing databases', async () => {
  const {controls,ui,one,findInDialog,checkboxInDialog,window,choices}=await fixture();
  window.sharedWorkspace={state:{mode:'shared',folder:'A',workspace_token:'A:1'}};
  await ui.configure({revision:1,org_names:['Первое','Второе']});
  one('[data-pick=works]').onclick();
  await new Promise(r=>setImmediate(r));
  findInDialog('Снять выбор').onclick();
  const check=checkboxInDialog('Ремонт (группа)');
  check.checked=true;check.onchange();
  findInDialog('Применить').onclick();
  await controls.setOrganizations(['Первое']);
  window.sharedWorkspace.state.workspace_token='A:2';
  ui.revision=2;
  await ui.configure({revision:2,org_names:['Первое','Второе']});
  assert.deepEqual([...controls.scope.selectedKeys],['group:1']);
  assert.deepEqual([...controls.scope.organizations],['Первое']);
  window.sharedWorkspace.state={mode:'shared',folder:'B',workspace_token:'B:2'};
  choices[0]={key:'group:1',kind:'group',name:'Монтаж'};
  await ui.configure({revision:2,org_names:['Первое','Другое']});
  assert.equal(controls.scope.allNames,true);
  assert.deepEqual([...controls.scope.selectedKeys],[]);
  assert.deepEqual([...controls.scope.organizations],['Первое','Другое']);
});

test('Dynamics group detail follows the work picker and the shared filter draft',async()=>{
  const {controls,window,one,findInDialog,closeDialog}=await fixture();
  window.referenceDetail={active:'chartPanel'};
  window.unifiedAnalytics={applyReferenceScope() {}};
  function choose(mode){
    one('[data-pick=works]').onclick();
    findInDialog('Строки таблицы по работам').options[0].value=mode;
  }
  controls.openFilters();
  choose('details');
  closeDialog();
  assert.equal(controls.scope.chartGroupDetails,false);
  choose('details');
  findInDialog('Готово').onclick();
  assert.equal(controls.scope.chartGroupDetails,false);
  controls.closeFilters();
  controls.openFilters();
  choose('details');
  findInDialog('Готово').onclick();
  await one('[data-apply-filters]').onclick();
  assert.equal(controls.scope.chartGroupDetails,true);
});

test('group exclusions participate in the filter draft and stay tied to the same database', async () => {
  const {controls,ui,one,findInDialog,checkboxInDialog,window,choices}=await fixture();
  const flush=()=>new Promise(resolve=>setImmediate(resolve));
  window.sharedWorkspace={state:{mode:'shared',folder:'A',workspace_token:'A:1'}};
  ui.api.unifiedNameOptions=async()=>({total_rows:2,work_counts:{selected:0,total:2}});
  await ui.configure({revision:1,org_names:['A'],work_group_hierarchy:true});
  const key=choices[0].key;
  async function exclude(){
    one('[data-pick=works]').onclick();
    await flush();
    const check=checkboxInDialog('Ремонт (группа)');
    check.checked=false;
    check.onchange();
    findInDialog('Готово').onclick();
  }
  controls.openFilters();
  await exclude();
  assert.equal('excludedGroupKeys' in controls.scope,false);
  assert.equal(one('[data-pick=works]').textContent,'Исключено групп: 1');
  controls.closeFilters();
  assert.equal('excludedGroupKeys' in controls.scope,false);

  controls.openFilters();
  await exclude();
  await one('[data-apply-filters]').onclick();
  assert.deepEqual([...controls.scope.excludedGroupKeys],[key]);
  assert.deepEqual([...controls.scope.excludedGroupNames],['Ремонт']);
  // An ambiguous label is no longer available for explicit inclusion, while
  // its stable group key remains meaningful for an existing exclusion.
  ui.api.unifiedSelectedNameOptions=async()=>({total_rows:1,rows:[],work_counts:{selected:0,total:2}});
  window.sharedWorkspace.state.workspace_token='A:2';
  ui.revision=2;
  await ui.configure({revision:2,org_names:['A'],work_group_hierarchy:true});
  assert.deepEqual([...controls.scope.excludedGroupKeys],[key]);
  assert.deepEqual([...controls.scope.excludedGroupNames],[null],'do not print an outdated group name');
  assert.equal(one('[data-pick=works]').textContent,'Исключено групп: 1');
  window.sharedWorkspace.state={mode:'shared',folder:'B',workspace_token:'B:2'};
  await ui.configure({revision:2,org_names:['A'],work_group_hierarchy:true});
  assert.equal('excludedGroupKeys' in controls.scope,false);
});

test('all works can be restored when no names are eligible for individual selection', async () => {
  const {controls,choices,ui,one,findInDialog}=await fixture();
  choices.length=0;
  await ui.configure({revision:1,org_names:['A']});
  one('[data-pick=works]').onclick();
  await new Promise(r=>setImmediate(r));
  findInDialog('Снять выбор').onclick();
  const all=findInDialog('Выбрать все');
  assert.equal(all.disabled,false);
  all.onclick();
  findInDialog('Применить').onclick();
  assert.equal(controls.scope.allNames,true);
});

test('calendar-month comparisons from daily reports include the leap day in the comparison month', async () => {
  const {controls,selectPeriod,open,one}=await fixture();
  await selectPeriod('month:single');
  await open().apply('2025-02-01','month');
  const compare=one('[data-compare]');compare.value='year';await compare.onchange();
  assert.equal(controls.scope.from,'2025-02-01');
  assert.equal(controls.scope.to,'2025-02-28');
  assert.equal(controls.scope.baseFrom,'2024-02-01');
  assert.equal(controls.scope.baseTo,'2024-02-29');
  await selectPeriod('day:single');
  await open().apply('2025-02-28','day');
  assert.equal(controls.scope.baseTo,'2024-02-28');
});

test('deselecting a visible work cannot silently discard an unlisted work and group with the same name', async()=>{
  const {controls,ui,choices,one,checkboxInDialog,findInDialog}=await fixture();
  choices.splice(0,choices.length,{key:'work:Уборка',kind:'work',name:'Уборка'});
  ui.hiddenNames=true;
  one('[data-pick=works]').onclick();await new Promise(r=>setImmediate(r));
  const work=checkboxInDialog('Уборка');
  assert.equal(work.disabled,true);
  const hint='Чтобы выбрать отдельные работы, нажмите «Снять выбор», затем отметьте нужные строки.';
  assert.equal(findInDialog(hint).hidden,false);
  findInDialog('Применить').onclick();
  assert.equal(controls.scope.allNames,true);
  one('[data-pick=works]').onclick();await new Promise(r=>setImmediate(r));
  findInDialog('Снять выбор').onclick();
  const individually=checkboxInDialog('Уборка');
  assert.notEqual(individually.disabled,true);
  assert.equal(findInDialog(hint).hidden,true);
  individually.checked=true;individually.onchange();findInDialog('Применить').onclick();
  assert.deepEqual([...controls.scope.selectedNames],['Уборка']);
});

test('reflecting works already applied in overview preserves its local metric choices',async()=>{
  const {controls,window}=await fixture();
  const updates=[];
  window.referenceDetail={active:'overviewPanel'};
  window.unifiedAnalytics={applyReferenceScope:scope=>updates.push(scope)};
  await controls.setWorks(false,new Map(),true);
  assert.equal(controls.scope.allNames,false);
  await controls.syncDetails();
  assert.equal(updates.length,0);
  await controls.setWorks(true,new Map());
  assert.equal(updates.length,1);
  assert.equal(updates[0].allNames,true);
});

test('filter placement stays on this device and falls back to the top in a narrow window', async () => {
  const storage=new Map();
  const wide=await fixture(storage,2048);
  const picker=wide.one('#appearanceFilterPlacement');
  assert.equal(picker.checked,false);
  const before=wide.controls.scope;
  picker.checked=true;
  picker.onchange();
  assert.equal(wide.controls.scope,before);
  assert.equal(wide.controls.atSide(),true);
  assert.equal((await fixture(storage,2048)).controls.atSide(),true);
  const narrow=await fixture(storage,1440);
  assert.equal(narrow.one('#appearanceFilterPlacement').checked,true);
  assert.equal(narrow.controls.atSide(),false);
});


test('baseline dates can be edited separately without changing the current period', async () => {
  const {controls,one,draft,panel} = await fixture();
  const current=[controls.scope.from,controls.scope.to];
  one('[data-base-start]').onclick();
  const start=draft();
  assert.equal(start.title,'Начало базового периода');
  await start.apply('2026-10-05','week');
  assert.equal(controls.scope.baseFrom,'2026-10-05');
  assert.equal(controls.scope.baseTo,'2026-10-11');
  one('[data-base-end]').onclick();
  const end=draft();
  assert.equal(end.title,'Конец базового периода');
  await end.apply('2026-10-26','week');
  assert.equal(controls.scope.baseFrom,'2026-10-05');
  assert.equal(controls.scope.baseTo,'2026-11-01');
  assert.deepEqual([controls.scope.from,controls.scope.to],current);
  assert.equal(one('[data-compare]').value,'custom');
  await end.apply('2026-09-14','week');
  assert.equal(controls.scope.baseTo,'2026-11-01','invalid earlier end must not overwrite prior range');
  const select=one('[data-compare]');select.value='prev';await select.onchange();
  assert.notEqual(controls.scope.baseTo,'2026-11-01');
});

test('baseline manual end supports leap February while keeping a single month intact', async () => {
  const {controls,one,selectPeriod,open,draft}=await fixture();
  await selectPeriod('month:single');
  await open().apply('2025-02-01','month');
  one('[data-base-start]').onclick();await draft().apply('2024-01-01','month');
  await selectPeriod('month:range');
  one('[data-base-end]').onclick();await draft().apply('2024-02-01','month');
  assert.equal(controls.scope.baseFrom,'2024-01-01');
  assert.equal(controls.scope.baseTo,'2024-02-29');
});


test('editing a weekly baseline end expands to Sunday in the daily scope',async()=>{
  const {controls,selectPeriod,one,draft}=await fixture();
  await selectPeriod('week:range');
  one('[data-base-start]').onclick();
  await draft().apply('2026-11-07','week');
  one('[data-base-end]').onclick();
  const end=draft();
  assert.equal(end.spanFor('2026-11-18','week')[0],'2026-11-16');
  await end.apply('2026-11-18','week');
  assert.equal(controls.scope.baseFrom,'2026-11-02');
  assert.equal(controls.scope.baseTo,'2026-11-22');
});

test('one selection applies the year and single-period mode and shows actual dates for both sides', async () => {
  const {controls, selectPeriod, one, seen, open}=await fixture();
  const before=seen.length;
  await selectPeriod('year:single');
  assert.equal(seen.length,before+1);
  assert.equal(controls.scope.displayType,'year');
  assert.equal(controls.scope.overviewMode,'single');
  await open().apply('2025-01-01','year');
  assert.equal(one('[data-base-start]').textContent,'02.01 — 31.12.2024');
  assert.equal(one('[data-date=start]').textContent,'01.01 — 31.12.2025');
  const compare=one('[data-compare]');
  compare.value='year';await compare.onchange();
  assert.equal(one('[data-base-start]').textContent,'01.01 — 31.12.2024');
});

test('unique work count remains correct through repeated selection and overlapping reads', async () => {
  const {controls,ui,one,choices}=await fixture();
  const group={...choices[0],has_children:true};
  const included={...choices[1],ancestor_keys:[group.key]};
  ui.api.unifiedNameOptions=async()=>({total_rows:6,work_counts:{selected:0,total:10}});
  await ui.configure({revision:1,org_names:['A']});
  const button=one('[data-pick=works]');
  assert.equal(button.textContent,'Выбрано 10 из 10 работ');
  const pending=[];
  ui.api.unifiedSelectedNameOptions=async(revision,keys)=>new Promise(resolve=>pending.push({keys:[...keys],resolve}));
  controls.setWorks(false,new Map([[group.key,group],[included.key,included]]));
  await new Promise(resolve=>setImmediate(resolve));
  assert.deepEqual(pending[0].keys,[group.key,included.key]);
  assert.equal(button.textContent,'Подсчёт работ…');
  controls.setWorks(false,new Map([[group.key,group]]));
  await new Promise(resolve=>setImmediate(resolve));
  pending[1].resolve({work_counts:{selected:5,total:10}});
  await new Promise(resolve=>setImmediate(resolve));
  assert.equal(button.textContent,'Выбрано 5 из 10 работ');
  pending[0].resolve({work_counts:{selected:6,total:10}});
  await new Promise(resolve=>setImmediate(resolve));
  assert.equal(button.textContent,'Выбрано 5 из 10 работ');
  controls.setWorks(false,new Map());
  assert.equal(button.textContent,'Выбрано 0 из 10 работ');
});

test('top filters start folded and their caption identifies detail work and metric selections', async () => {
  const {controls,one,panel,choices}=await fixture();
  assert.equal(one('.filter-fold').open,false);
  controls.setWorks(false,[[choices[0].key,choices[0]]]);
  controls.setMetric('count');
  assert.match(one('.filter-summary').textContent,/количество, в аналитике: Ремонт/);
  assert.equal(panel.querySelectorAll('[data-shift]')[1].title,'Сдвинуть вперёд на 1 нед.');
});


test('period and metric drafts survive collapse and require explicit cancellation or apply', async () => {
  const {controls,one,seen,selectPeriod} = await fixture();
  const initial=controls.scope, publications=seen.length;
  controls.openFilters();
  await selectPeriod('month:single');
  const metric=one('[data-measure]');
  metric.value='count';metric.onchange();
  assert.equal(controls.scope,initial);
  assert.equal(seen.length,publications);
  assert.equal(one('[data-apply-filters]').disabled,false);
  controls.closeFilters();
  assert.equal(controls.scope,initial);
  assert.equal(metric.value,'amount');
  assert.equal(one('[data-period-selection]').value,'week:range');

  controls.openFilters();
  await new Promise(r=>setImmediate(r));
  assert.equal(metric.value,'count');
  assert.equal(one('[data-period-selection]').value,'month:single');
  assert.equal(controls.scope,initial);
  one('[data-cancel-filters]').onclick();
  assert.equal(metric.value,'amount');
  assert.equal(one('[data-period-selection]').value,'week:range');
  assert.equal(seen.length,publications);
  controls.openFilters();
  await selectPeriod('month:single');
  metric.value='count';metric.onchange();
  await one('[data-apply-filters]').onclick();
  assert.equal(seen.length,publications+1);
  assert.equal(controls.scope.displayType,'month');
  assert.equal(controls.scope.metric,'count');
  assert.equal(one('.filter-fold').open,false);
});


test('changing the data source in a draft waits until Apply before reading its bounds', async () => {
  const {controls,one,activate,source,calls} = await fixture();
  await activate();
  const initial=controls.scope, reads=calls.length;
  controls.openFilters();
  await source('Второй');
  assert.equal(calls.length,reads);
  assert.equal(controls.scope,initial);
  await one('[data-apply-filters]').onclick();
  assert.equal(controls.scope.data.source_id,'b');
  assert.equal(controls.scope.type,'day');
  assert.equal(controls.scope.from,initial.from);
});

test('confirming the work picker changes only the draft until the shared filter is applied', async () => {
  const {controls,one,findInDialog,checkboxInDialog} = await fixture();
  controls.openFilters();
  one('[data-pick=works]').onclick();
  await new Promise(resolve=>setImmediate(resolve));
  findInDialog('Снять выбор').onclick();
  const check=checkboxInDialog('Ремонт (группа)');
  check.checked=true;check.onchange();
  findInDialog('Готово').onclick();
  assert.equal(controls.scope.allNames,true);
  assert.match(one('[data-filter-draft-status]').textContent,/Нажмите «Применить»/);
  assert.match(one('[data-pick=works]').textContent,/1/);
  await one('[data-apply-filters]').onclick();
  assert.deepEqual([...controls.scope.selectedKeys],['group:1']);
});

test('confirming unchanged pickers or restoring a selection leaves the filter draft clean', async () => {
  const {controls,one,ui,seen,findInDialog,checkboxInDialog}=await fixture();
  await ui.configure({revision:1,org_names:['A','B']});
  const initial=controls.scope,publications=seen.length,apply=one('[data-apply-filters]');
  const flush=()=>new Promise(resolve=>setImmediate(resolve));
  controls.openFilters();

  one('[data-pick=works]').onclick();
  await flush();
  findInDialog('Готово').onclick();
  assert.equal(apply.disabled,true);

  one('[data-pick=works]').onclick();
  await flush();
  const group=checkboxInDialog('Ремонт (группа)');
  group.checked=false;group.onchange();
  findInDialog('Готово').onclick();
  assert.equal(apply.disabled,false);
  one('[data-pick=works]').onclick();
  await flush();
  findInDialog('Выбрать все').onclick();
  findInDialog('Готово').onclick();
  assert.equal(apply.disabled,true);

  one('[data-pick=orgs]').onclick();
  const org=checkboxInDialog('A');
  org.checked=false;org.onchange();
  org.checked=true;org.onchange();
  findInDialog('Применить').onclick();
  assert.equal(apply.disabled,true);
  assert.equal(one('[data-filter-draft-status]').hidden,true);
  await apply.onclick();
  assert.equal(controls.scope,initial);
  assert.equal(seen.length,publications);
});

test('work picker distinguishes names with and without a trailing comma and selects the exact name',async()=>{
  const {controls,one,ui,findInDialog,checkboxInDialog}=await fixture();
  await ui.configure({revision:1,org_names:['A'],work_group_hierarchy:true});
  const names=['Ремонт','Ремонт,'];
  ui.api.unifiedWorkPickerAtPage=async()=>({
    rows:names.map(name=>({key:'work:'+name,kind:'work',name})),total_rows:names.length,
  });
  one('[data-pick=works]').onclick();
  await new Promise(resolve=>setImmediate(resolve));
  findInDialog('Снять выбор').onclick();
  const exact=checkboxInDialog('Ремонт,');
  assert.notEqual(exact,checkboxInDialog('Ремонт'));
  exact.checked=true;exact.onchange();
  findInDialog('Применить').onclick();
  assert.deepEqual([...controls.scope.selectedNames],['Ремонт,']);
});

test('work picker loads group members only on expansion and inherits selection', async () => {
  const {one,ui,calls,choices,findInDialog,checkboxInDialog,controls} = await fixture();
  choices[0].has_children=true;
  ui.groupMembers=[{kind:'work',key:'work:Монтаж',name:'Монтаж',ancestor_keys:['group:1']}];
  await ui.configure({revision:1,org_names:['A'],work_group_hierarchy:true});
  one('[data-pick=works]').onclick();
  const flush=()=>new Promise(resolve=>setImmediate(resolve));
  await flush();
  assert.equal(calls.some(call=>call[4]==='group:1'),false);
  const toggle=findInDialog('Состав группы «Ремонт»');
  assert.equal(toggle.attrs['aria-expanded'],'false');
  toggle.onclick();
  await flush();
  assert.equal(toggle.attrs['aria-expanded'],'true');
  assert.equal(calls.filter(call=>call[4]==='group:1').length,1);
  const child=checkboxInDialog('Монтаж'),group=checkboxInDialog('Ремонт (группа)');
  findInDialog('Снять выбор').onclick();
  assert.equal(child.checked,false);
  group.checked=true;group.onchange();
  assert.equal(child.checked,true);
  assert.equal(child.disabled,true);
  group.checked=false;group.onchange();
  assert.equal(child.disabled,false);
  child.checked=true;child.onchange();
  toggle.onclick();toggle.onclick();
  assert.equal(calls.filter(call=>call[4]==='group:1').length,1);
  findInDialog('Применить').onclick();
  assert.deepEqual([...controls.scope.selectedKeys],['work:Монтаж']);
});

test('work picker keeps the old group page during loading and returns to the group heading', async () => {
  const {one,ui,choices,findInDialog,window}=await fixture();
  const flush=()=>new Promise(resolve=>setImmediate(resolve));
  choices[0].has_children=true;
  await ui.configure({revision:1,org_names:['A'],work_group_hierarchy:true});
  let release, groupPager, list;
  ui.api.unifiedWorkPickerAtPage=(revision,query,index,parent)=>{
    if(!parent)return Promise.resolve({rows:[choices[0]],total_rows:1});
    if(index===1)return new Promise(resolve=>{release=resolve;});
    return Promise.resolve({rows:[{kind:'work',key:'work:first',name:'Первая работа'}],total_rows:70});
  };
  window.sqlRowScroll.attach=(root,options)=>{
    if(!options.controlsOnly){
      list=root;
      return;
    }
    groupPager=options;
  };
  one('[data-pick=works]').onclick();
  await flush();
  const heading=list.options.find(node=>node.className==='work-picker-row');
  const branch=list.options.find(node=>node.className==='work-picker-branch');
  branch.contains=()=>false;
  heading.getBoundingClientRect=()=>({top:-140});
  list.getBoundingClientRect=()=>({top:30});
  list.clientTop=1;
  findInDialog('Состав группы «Ремонт»').onclick();
  await flush();
  list.scrollTop=320;
  const page=groupPager.go(1);
  assert.ok(findInDialog('Первая работа'));
  assert.equal(list.scrollTop,320);
  release({rows:[{kind:'work',key:'work:second',name:'Следующая работа'}],total_rows:70});
  await page;
  assert.equal(findInDialog('Первая работа'),undefined);
  assert.ok(findInDialog('Следующая работа'));
  assert.equal(list.scrollTop,149);
});

test('work picker coalesces typing and invalidates outstanding reads before the delay',async()=>{
  const pending=new Map();
  let nextTimer=0;
  const {one,ui,findInDialog,closeDialog}=await fixture(new Map(),1440,{
    setTimeout(run,delay){assert.equal(delay,180);pending.set(++nextTimer,run);return nextTimer;},
    clearTimeout(id){pending.delete(id);}
  });
  const calls=[];
  let releaseInitial;
  ui.api.unifiedWorkPickerAtPage=(revision,query,index)=>{
    calls.push([revision,query,index]);
    return query ? Promise.resolve({rows:[{key:'work:new',kind:'work',name:'Новая работа'}],total_rows:1}) :
      new Promise(resolve=>{releaseInitial=resolve;});
  };
  one('[data-pick=works]').onclick();
  const search=findInDialog('Найти работу');
  assert.equal(findInDialog('Загрузка списка…').attrs.role,'status');
  assert.equal(findInDialog('Применить').disabled,true);
  assert.deepEqual(calls,[[1,'',0]]);
  for(const term of ['но','нов','новая']){
    search.value=term;
    search.oninput({});
  }
  assert.equal(pending.size,1);
  assert.deepEqual(calls,[[1,'',0]]);
  releaseInitial({rows:[{key:'work:old',kind:'work',name:'Старая работа'}],total_rows:1});
  await new Promise(resolve=>setImmediate(resolve));
  assert.equal(findInDialog('Старая работа'),undefined);

  const [id,run]=pending.entries().next().value;
  pending.delete(id);run();
  await new Promise(resolve=>setImmediate(resolve));
  assert.deepEqual(calls,[[1,'',0],[1,'новая',0]]);
  assert.ok(findInDialog('Новая работа'));
  search.value='отмена';search.oninput({});
  assert.equal(pending.size,1);
  closeDialog();
  assert.equal(pending.size,0);
});

test('work picker offers reopening after a snapshot change and discards the old response',async()=>{
  const {ui,one,findInDialog}=await fixture();
  let release;
  ui.api.unifiedWorkPickerAtPage=()=>new Promise(resolve=>{release=resolve;});
  one('[data-pick=works]').onclick();
  assert.ok(findInDialog('Загрузка списка…'));
  await ui.configure(null);
  assert.equal(findInDialog('Открыть список заново').disabled,true);
  ui.revision=2;
  await ui.configure({revision:2,org_names:['A']});
  release({total_rows:1,rows:[{key:'work:old',kind:'work',name:'Старая работа'}]});
  await new Promise(resolve=>setImmediate(resolve));
  assert.equal(findInDialog('Старая работа'),undefined);
  assert.equal(findInDialog('Применить').disabled,true);

  const reopen=findInDialog('Открыть список заново');
  assert.equal(reopen.disabled,false);
  ui.api.unifiedWorkPickerAtPage=async revision=>{
    assert.equal(revision,2);
    throw Error('временный сбой');
  };
  reopen.onclick();
  await new Promise(resolve=>setImmediate(resolve));
  assert.ok(findInDialog('Не удалось открыть список. временный сбой'));
  ui.api.unifiedWorkPickerAtPage=async()=>({total_rows:1,rows:[{key:'work:new',kind:'work',name:'Новая работа'}]});
  await findInDialog('Повторить загрузку').onclick();
  assert.ok(findInDialog('Новая работа'));
  assert.equal(findInDialog('Применить').disabled,false);
});

test('same personal source survives rename, while switching to scoped shared clears the source',async()=>{
  const f=await fixture();
  f.window.sharedWorkspace={state:{mode:'personal',daily_source_filters:true,workspace_token:'personal'}};
  await f.ui.configure({revision:1,org_names:['A']});
  await f.source('Первый');
  assert.equal(f.controls.scope.data.source_id,'a');
  f.ui.sources=[{id:'a',name:'Новое имя'},{id:'b',name:'Второй'}];
  f.ui.revision=null;
  f.ui.configure(null);
  f.ui.revision=2;
  await f.ui.configure({revision:2,org_names:['A']});
  assert.equal(f.controls.scope.data.source_id,'a');
  assert.equal(f.controls.scope.dataLabel,'Новое имя');
  f.window.sharedWorkspace.state={mode:'shared',folder:'/fixture/shared',daily_source_filters:true,workspace_token:'shared'};
  f.ui.sources=[{id:'other',name:'Общий источник'}];
  f.ui.configure(null);
  assert.equal(f.one('#referenceData').textContent,'Общий итог');
  await f.ui.configure({revision:2,org_names:['A']});
  assert.equal(f.controls.scope.data.source_id,null);
  assert.equal(f.controls.scope.dataLabel,'Общий итог');
});

test('all four date anchors explain a replaced snapshot during opening and allow a clean retry',async()=>{
 for(const single of [false,true]){
  for(const date of ['base','baseEnd','start','end']){
   if(single&&['baseEnd','end'].includes(date))continue;
   const {one,controls,ui,activate,source,selectPeriod,panel,draft}=await fixture();
   await activate();await source('Второй');await selectPeriod(single?'day:single':'day:range');
   const anchor=date.startsWith('base')?one(date==='base'?'[data-base-start]':'[data-base-end]'):panel.querySelectorAll('[data-date]')[date==='end'?1:0];
   if(!date.startsWith('base'))anchor.dataset.date=date;
   let finish;ui.hold=new Promise(r=>finish=r);
   const click=anchor.onclick();await anchor.onclick();
   assert.equal(anchor.attrs['aria-busy'],'true');
   ui.hold=null;await ui.configure({revision:1,org_names:['A']});
   const before=controls.scope;finish();await click;
   assert.notEqual(anchor.attrs['aria-busy'],'true');
   assert.match(one('[data-date-feedback]').textContent,/повторно/);
   assert.equal(controls.scope,before);
   ui.fail=true;await anchor.onclick();
   assert.match(one('[data-date-feedback]').textContent,/Не удалось/);
   ui.fail=false;await anchor.onclick();assert.ok(draft());
   assert.equal(one('[data-date-feedback]').hidden,true);
  }
 }
});
