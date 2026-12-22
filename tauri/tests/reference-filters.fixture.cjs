'use strict';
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
    async nativeDailyBounds(scope){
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

module.exports = fixture;
