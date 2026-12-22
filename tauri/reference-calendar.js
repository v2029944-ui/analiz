/* Shared, draft-only calendar for the report shell and native period fields. */
(function () {
'use strict';
const make=(tag,text)=>{const node=document.createElement(tag);if(text!==undefined)node.textContent=text;return node;};
const dateOf=value=>new Date(value+'T12:00:00Z');
function serial(date){
 const year=date.getUTCFullYear();
 return year>=1&&year<=9999?date.toISOString().slice(0,10):null;
}
const valid=value=>typeof value==='string'&&/^\d{4}-\d{2}-\d{2}$/.test(value)&&serial(dateOf(value))===value;
function dateAt(year,month,day=1){
 const date=new Date(0);
 date.setUTCFullYear(year,month,day);date.setUTCHours(12,0,0,0);
 return serial(date);
}
function day(value,offset){
 if(!valid(value)||!Number.isInteger(offset))return null;
 const date=dateOf(value);date.setUTCDate(date.getUTCDate()+offset);return serial(date);
}
function period(value,unit,weekStartsOn=1){
 if(!valid(value))return [null,null];
 const date=dateOf(value),year=date.getUTCFullYear(),month=date.getUTCMonth();
 if(unit==='week'){
  const start=day(value,-((date.getUTCDay()-weekStartsOn+7)%7)),end=day(start,6);
  return end?[start,end]:[null,null];
 }
 if(unit==='month')return [dateAt(year,month),dateAt(year,month+1,0)];
 if(unit==='year')return [dateAt(year,0),dateAt(year,11,31)];
 return [value,value];
}
const short=value=>value.slice(8)+'.'+value.slice(5,7);
const stamp=value=>value?short(value)+'.'+value.slice(0,4):'—';
const btn=(text,run)=>{const button=make('button',text);button.type='button';button.addEventListener('click',run);return button;};
// Fetch a bounded month once per open calendar, including overlapping report weeks.
function savedWeeksForDay(api, revision, current) {
 let month, request;
 return async value => {
  const start=period(value,'month')[0];
  if(!start)return [];
  if(month!==start){
   month=start;
   const pending=api.unifiedPeriodOptions(revision,'week',null,null,37,start);
   request=pending;
   Promise.resolve(pending).catch(()=>{if(request===pending)month=null;});
  }
  const page=await request;
  if(!current())throw Error('Изменились фильтры.');
  return page.rows.filter(row=>row.start<=value&&value<=row.end);
 };
}
// Keep both endpoints in the dialog until one explicit confirmation. Native
// fields allow an open-ended filter, analysis periods require both endpoints.
function rangeEditor(range,unit,spanFor,refresh){
 const root=make('div');root.className='cal-range';
 const inputs=[],edited=[false,false];
 let index=range.boundary==='end'?1:0;
 const clear=range.optional?btn('Очистить дату',()=>{
  inputs[index].value='';
  edited[index]=true;
  refresh(null);
  inputs[index].focus({preventScroll:true});
 }):null;
 function activate(i){
  index=i;
  if(clear)clear.title=i?'Очистить конец диапазона':'Очистить начало диапазона';
  inputs.forEach((el,k)=>el.parentElement.classList.toggle('is-current',i===k));
 }
 for(const [i,text] of ['С','По'].entries()){
  const label=make('label',text),input=make('input');
  input.type='date';input.required=!range.optional;input.min='0001-01-01';input.max='9999-12-31';
  input.value=(i?range.to:range.from)||'';
  input.setAttribute('aria-label',i?'Конец диапазона':'Начало диапазона');
  label.append(input);root.append(label);inputs.push(input);
  input.onfocus=()=>activate(i);
  input.oninput=()=>{edited[i]=true;refresh(null);};
  input.onchange=()=>refresh(valid(input.value)?input.value:null);
  input.onkeydown=e=>{
   if(e.key==='Enter'){e.preventDefault();root.closest('dialog').querySelector('.cal-confirm').click();}
  };
 }
 if(clear){clear.type='button';root.append(clear);}
 activate(index);
 function automatic(){return range.baseDays&&edited[0]&&!edited[1];}
 function endpoints(){
  const dates=inputs.map((el,i)=>edited[i]?(valid(el.value)?spanFor(el.value,unit)[i]:''):el.value);
  if(automatic()){
   dates[1]=day(dates[0],range.baseDays-1)||'';
   inputs[1].value=dates[1];
  }
  return dates;
 }
 return {
  root,endpoints,edited,automatic,
  choose(value){
   const span=spanFor(value,unit);
   inputs[index].value=span[index]||'';
   edited[index]=true;
   const [a,b]=endpoints();
   if(!range.optional&&a&&b&&a>b){
    inputs[1-index].value=span[1-index]||'';
    if(index===1)edited[0]=true;
   }
   activate(1-index);
  },
  problem(allowed){
   const [lo,hi]=endpoints();
   if(inputs.some((el,i)=>!el.validity.valid||el.value&&!valid(i?hi:lo)))return 'Проверьте даты начала и конца.';
   if(lo&&hi&&lo>hi)return 'Начало диапазона позже конца.';
   if(lo&&(!edited[1]||edited[0])&&!allowed(lo)||hi&&(!edited[0]||edited[1])&&!allowed(hi))return 'Дата за пределами доступных периодов.';
   return '';
  }
 };
}
function openCalendar({anchor, title, initial, range, unit='day', allowed, variants, allLabel, allSelected=false, outsideLabel, spanFor=period, weeksForDay, apply}){
 if(!valid(initial))initial=serial(new Date());
 const dialog=make('dialog');dialog.className='period-calendar';dialog.setAttribute('aria-label',title);
 const heading=make('div',title);heading.className='cal-title';
 // Otherwise showModal focuses the first date editor even when opening “По”.
 if(range){heading.tabIndex=-1;heading.autofocus=true;}
 const toolbar=make('div');toolbar.className='cal-toolbar';
 const grid=make('div');grid.className='cal-grid';
 const weekdays=make('div');weekdays.className='cal-weekdays';
 for(const name of ['Пн','Вт','Ср','Чт','Пт','Сб','Вс'])weekdays.append(make('span',name));
 const footer=make('div');footer.className='cal-footer';
 const summary=make('output');summary.setAttribute('aria-live','polite');
 const actions=make('div');actions.className='cal-actions';
 let selected=initial,view=initial,mode=unit==='year'?'years':unit==='month'?'months':'days';
 const editor=range?rangeEditor(range,unit,spanFor,value=>{
  if(value)selected=view=value;
  draw();
 }):null;
 let allowOutside=false;
 const isAllowed=value=>allowOutside||!allowed||allowed.has(value);
 const monthName=new Intl.DateTimeFormat('ru-RU',{month:'long',timeZone:'UTC'});
 const fullDate=new Intl.DateTimeFormat('ru-RU',{day:'numeric',month:'long',year:'numeric',timeZone:'UTC'});
 const dateOf=v=>new Date(v+'T12:00Z');
 const iso=dateAt;
 const capital=v=>v.charAt(0).toUpperCase()+v.slice(1);
 const press=(label,fn)=>{const button=btn(label,fn);button.type='button';return button};
 const weekField=make('label','Сохранённая неделя'),weekSelect=make('select');weekField.className='lbl';weekSelect.className='sel';weekField.hidden=true;weekField.append(weekSelect);
 let weekStart=null,weekStatus='',weekRequest=0;
 weekSelect.onchange=()=>{weekStart=weekSelect.value||null;draw();};
 async function loadWeeks(preferred){
  const ticket=++weekRequest;
  weekStart=null;weekStatus='Загрузка недель…';weekField.hidden=true;draw();
  try{
   const rows=await weeksForDay(selected);
   if(ticket!==weekRequest||!dialog.isConnected)return;
   weekStatus='';
   weekStart=rows.find(r=>r.start===preferred)?.start||(rows.length===1?rows[0].start:null);
   if(rows.length>1){
    const empty=make('option','Выберите неделю');empty.value='';weekSelect.replaceChildren(empty);
    for(const row of rows){const option=make('option',stamp(row.start)+' — '+stamp(row.end));option.value=row.start;weekSelect.append(option);}
    weekField.hidden=false;weekSelect.value=weekStart||'';
   }
  }catch(error){
   if(ticket!==weekRequest||!dialog.isConnected)return;
   weekStatus='Не удалось прочитать недели. Выберите дату повторно.';
  }
  const focused=document.activeElement;
  const focusDate=grid.contains(focused)?focused.dataset.stamp:null;
  const toolbarIndex=Array.prototype.indexOf.call(toolbar.children,focused);
  draw();
  if(focusDate)grid.querySelector('[data-stamp="'+focusDate+'"]')?.focus({preventScroll:true});
  else if(toolbarIndex>=0)toolbar.children[toolbarIndex]?.focus({preventScroll:true});
  position();
 }
 function choose(v){
  allSelected=false;selected=v;view=v;editor?.choose(v);
  if(weeksForDay)void loadWeeks();else draw();
  grid.querySelector('[data-stamp="'+v+'"]')?.focus({preventScroll:true});
 }
 function move(n){
  const y=Number(view.slice(0,4)),m=Number(view.slice(5,7))-1;
  const next=mode==='days'?iso(y,m+n):iso(y+n*(mode==='years'?12:1),m);
  if(next)view=next;
  draw();toolbar.children[n<0?0:2].focus({preventScroll:true});
 }
 function draw(){
  grid.replaceChildren();toolbar.replaceChildren();grid.dataset.mode=mode;weekdays.hidden=mode!=='days';
  const date=dateOf(view),y=date.getUTCFullYear(),m=date.getUTCMonth(),firstYear=y-y%12;
  const headingText=mode==='days'?capital(monthName.format(date))+' '+y:mode==='months'?String(y):firstYear+' – '+(firstYear+11);
  const titleButton=press(headingText,()=>{mode=mode==='days'?'months':'years';draw();grid.querySelector('button:not(:disabled)')?.focus()});
  titleButton.disabled=mode==='years';titleButton.title=mode==='days'?'Выбрать месяц':'Выбрать год';
  const prev=press('‹',()=>move(-1)),next=press('›',()=>move(1));prev.setAttribute('aria-label','Назад по календарю');next.setAttribute('aria-label','Вперёд по календарю');toolbar.append(prev,titleButton,next);
  const [lo,hi]=weekStart?[weekStart,day(weekStart,6)]:!weekField.hidden?[selected,selected]:spanFor(selected,unit);
  const completeSpan=valid(lo)&&valid(hi);
  const [start,end]=editor?editor.endpoints():[lo,hi];
  const weekCaption=()=>completeSpan?(lo.slice(0,4)===hi.slice(0,4)?short(lo):stamp(lo))+' — '+stamp(hi):'Неделя выходит за границы календаря.';
  summary.textContent=unit==='year'?selected.slice(0,4):unit==='month'?capital(monthName.format(dateOf(selected)))+' '+selected.slice(0,4):unit==='week'?weekCaption():fullDate.format(dateOf(selected));
  if(weekStatus)summary.textContent=weekStatus;
  else if(!weekField.hidden&&!weekStart)summary.textContent='На эту дату приходится несколько отчётных недель.';
  if(allSelected)summary.textContent=allLabel;
  if(allButton)allButton.setAttribute('aria-pressed',String(allSelected));
  confirm.disabled=Boolean(weekStatus||(!weekField.hidden&&!weekStart)||(!allSelected&&(!completeSpan||!isAllowed(selected))));
  if(editor){
   const problem=editor.problem(isAllowed);
   summary.textContent=problem||(!start&&!end?'Все даты':stamp(start)+' — '+stamp(end)+
    (editor.automatic()?' · равная длительность':''));
   confirm.disabled=Boolean(problem);
  }
  for(const button of variantRow.children)button.setAttribute('aria-pressed',String(!allSelected&&button.dataset.unit===unit));
  const firstDayOffset=(dateOf(iso(y,m)).getUTCDay()+6)%7;
  const count=mode==='days'?42:12;
  for(let i=0;i<count;i++){
   const stamp=mode==='days'?iso(y,m,i+1-firstDayOffset):mode==='months'?iso(y,i):iso(firstYear+i,0);
   if(!valid(stamp)){
    const gap=make('span');gap.setAttribute('aria-hidden','true');grid.append(gap);continue;
   }
   const item=press(mode==='days'?String(+stamp.slice(8)):mode==='months'?capital(monthName.format(dateOf(stamp))):stamp.slice(0,4),()=>{
    if(mode==='years'&&unit!=='year'){view=stamp;mode='months';draw();grid.firstChild.focus()}
    else if(mode==='months'&&!['month','year'].includes(unit)){view=stamp;mode='days';draw();grid.querySelector('[data-stamp="'+stamp+'"]')?.focus()}
    else choose(stamp);
   });
   item.dataset.stamp=stamp;const selectable=mode==='days'||(mode==='months'&&unit==='month')||(mode==='years'&&unit==='year');
   if(selectable&&(!isAllowed(stamp)||unit==='week'&&!weeksForDay&&!spanFor(stamp,unit).every(valid)))item.disabled=true;
   const match=!allSelected&&(mode==='days'?stamp>=lo&&stamp<=hi:mode==='months'?stamp.slice(0,7)===selected.slice(0,7):stamp.slice(0,4)===selected.slice(0,4));
   const within=editor&&selectable&&start&&end&&stamp>=start&&stamp<=end;
   item.setAttribute('aria-pressed',String(editor&&selectable?Boolean(within||stamp===start||stamp===end):match));if(mode==='days'){item.setAttribute('aria-label',fullDate.format(dateOf(stamp)));item.classList.toggle('adjacent',stamp.slice(0,7)!==view.slice(0,7))}
   grid.append(item);
  }
  grid.onkeydown=e=>{const stride=mode==='days'?7:3,offset={ArrowLeft:-1,ArrowRight:1,ArrowUp:-stride,ArrowDown:stride}[e.key];if(!offset)return;const items=[...grid.children],nextItem=items[items.indexOf(e.target)+offset];if(nextItem?.tagName==='BUTTON'&&!nextItem.disabled){e.preventDefault();nextItem.focus()}};
 }
 function position(){
  const rect=anchor.getBoundingClientRect(),frame=anchor.ownerDocument.defaultView.frameElement;
  let left=rect.left,bottom=rect.bottom,top=rect.top;
  if(frame){const outer=frame.getBoundingClientRect(),scale=outer.width/frame.offsetWidth;left=outer.left+rect.left*scale;bottom=outer.top+rect.bottom*scale;top=outer.top+rect.top*scale}
  const w=document.documentElement.clientWidth||innerWidth,h=innerHeight,box=dialog.getBoundingClientRect();
  const zoom=dialog.currentCSSZoom||1;
  dialog.style.left=Math.max(8,Math.min(left,w-box.width-8))/zoom+'px';
  dialog.style.top=Math.max(8,Math.min(bottom+6+box.height<=h-8?bottom+6:top-box.height-6,h-box.height-8))/zoom+'px';
 }
 const variantRow=make('div');variantRow.className='cal-types';
 if(variants)for(const [kind,dates] of variants){
  const button=press(({day:'Дни',week:'Недели',month:'Месяцы',year:'Годы'})[kind]||kind,()=>{
   unit=kind;allowed=dates;allSelected=false;selected=dates.has(selected)?selected:dates.values().next().value;view=selected;
   mode=unit==='month'?'months':unit==='year'?'years':'days';draw();position();
  });button.dataset.unit=kind;variantRow.append(button);
 }
 const allButton=allLabel?press(allLabel,()=>{allSelected=true;draw()}):null;
 const outside=outsideLabel?press(outsideLabel,()=>{
  allowOutside=!allowOutside;outside.setAttribute('aria-pressed',String(allowOutside));draw();
 }):null;
 outside?.setAttribute('aria-pressed','false');
 const confirm=press('Подтвердить',async()=>{
  if(dialog.inert||!dialog.open||confirm.disabled)return;
  const [first,last]=editor?.edited||[];
  if(editor&&!first&&!last){dialog.close();return;}
  const pending=editor?range.apply(...editor.endpoints(),allowOutside,first&&!last,last&&!first)
    :apply(allSelected?null:selected,unit,weekStart,allowOutside);
  // Return focus to the filters only after the period and Apply state agree.
  if(pending?.then){
   dialog.inert=true;
   try{await pending;}finally{dialog.inert=false;}
  }
  dialog.close();
 });
 confirm.className='cal-confirm';
 actions.append(press('Отмена',()=>dialog.close()),confirm);footer.append(summary,actions);
 const body=make('div');body.className='cal-body';body.append(weekdays,grid);
 dialog.append(heading);if(editor)dialog.append(editor.root);if(variantRow.childElementCount>1)dialog.append(variantRow);if(allButton)dialog.append(allButton);if(outside)dialog.append(outside);dialog.append(toolbar,body);if(weeksForDay)dialog.append(weekField);dialog.append(footer);(document.getElementById('refRoot')||document.body).append(dialog);draw();dialog.showModal();position();
 if(weeksForDay)void loadWeeks(spanFor(initial,unit)[0]);
 const focus=grid.querySelector('[data-stamp="'+selected+'"]:not(:disabled)')||grid.querySelector('[aria-pressed=true]:not(:disabled)')||grid.querySelector('button:not(:disabled)');focus?.focus({preventScroll:true});
 window.addEventListener('resize',position);dialog.addEventListener('click',e=>{if(e.target!==dialog)return;const r=dialog.getBoundingClientRect();if(e.clientX<r.left||e.clientX>r.right||e.clientY<r.top||e.clientY>r.bottom)dialog.close()});
 dialog.addEventListener('close',()=>{window.removeEventListener('resize',position);dialog.remove();anchor.focus({preventScroll:true})},{once:true});
}

const nativeFields='input[type="date"],input[type="week"],input[type="month"],input[data-period-type="year"],#dailyYear,#qualityPeriod';
const controls=new WeakMap();
const sourceFields=new WeakMap();
const fieldLabels=new WeakMap();
let fieldIndex=0;
const ranges=new WeakMap(),clearControls=new WeakMap();
function clearButton(input,label){
 const button=btn('×',e=>{
  e.preventDefault();
  if(input.disabled||input.readOnly||!input.value)return;
  input.value='';
  input.dispatchEvent(new Event(ranges.has(input)?'change':'input',{bubbles:true}));
  syncField(input);
  (controls.get(input)||input).focus({preventScroll:true});
 });
 button.className='filter-clear-one';button.setAttribute('aria-label',label);button.title=label;
 const update=()=>{
  const hidden=!input.value||input.hidden,disabled=Boolean(input.disabled||input.readOnly);
  if(button.hidden!==Boolean(hidden))button.hidden=Boolean(hidden);
  if(button.disabled!==disabled)button.disabled=disabled;
 };
 clearControls.set(input,update);input.addEventListener('input',update);input.addEventListener('change',update);update();
 return button;
}
function bindRange(from,to,apply){
 const pair={from,to,apply};
 for(const field of [from,to]){
  if(!field||ranges.has(field))continue;
  ranges.set(field,pair);
  const host=field.closest('label')||field.parentElement;
  const clear=clearButton(field,field===from?'Очистить начало диапазона':'Очистить конец диапазона');
  // Keep the clear action outside the date label to avoid a second activation.
  const slot=make('div');slot.className='range-filter-slot';
  host.before(slot);slot.append(host,clear);
 }
}
// These forms already react to one change. Keep both values consistent for
// validation and publish only one change, even when both endpoints were edited.
const nativePairs=[
 ['metricKindFrom','metricKindTo',true],['reportTransferFrom','reportTransferTo',true],
 ['rangeStart','rangeEnd'],['changesFrom','changesTo'],['comparisonRangeStart','comparisonRangeEnd'],
 ['baseRangeStart','baseRangeEnd'],['currentRangeStart','currentRangeEnd']
];
function nativePair(field){
 const ids=nativePairs.find(([a,b])=>field.id===a||field.id===b);
 if(!ids)return;
 const [a,b,optional=false]=ids,from=document.getElementById(a),to=document.getElementById(b);
 // Do not turn the visible period in a single-period mode into a range.
 const visible=()=>[from,to].every(input=>{
  const button=controls.get(input);
  return button&&!button.disabled&&button.getClientRects().length>0;
 });
 if(!visible()||kindOf(from)!==kindOf(to))return;
 return {from,to,optional,visible,apply(changed){
  for(const input of changed)input.dispatchEvent(new Event('input',{bubbles:true}));
  changed[0].dispatchEvent(new Event('change',{bubbles:true}));
 }};
}
function openPair(anchor,pair,field,initial){
 const {from,to,apply}=pair,lo=from.value,hi=to.value,unit=kindOf(field);
 const selection=window.nativePeriodSelection;
 const startDate=selection.normalize(unit,lo),endDate=selection.normalize(unit,hi);
 const state=()=>[window.unifiedUI?.snapshot,window.unifiedUI?.revision,window.sharedWorkspace?.state?.workspace_token];
 const context=state();
 openCalendar({anchor,title:'Выберите период',initial,unit,range:{
  optional:pair.optional??true,from:startDate,to:period(endDate,unit)[1],boundary:field===from?'start':'end',
  apply(start,end){
   if(!anchor.isConnected||(pair.visible&&!pair.visible())||kindOf(from)!==unit||kindOf(to)!==unit||from.disabled||to.disabled||from.readOnly||to.readOnly||
      lo!==from.value||hi!==to.value||state().some((item,i)=>item!==context[i])){
    window.unifiedUI?.notice?.('Данные изменились. Выберите период заново.',true);return;
   }
   const a=start?selection.fromIsoDate(start,unit):'',b=end?selection.fromIsoDate(end,unit):'';
   const changed=[];
   if(lo!==a)changed.push(from);
   if(hi!==b)changed.push(to);
   if(!changed.length)return;
   from.value=a;to.value=b;syncField(from);syncField(to);
   return apply(changed);
  }
 }});
}
function syncField(field){
 clearControls.get(field)?.();
 const trigger=controls.get(field);
 if(!trigger)return;
 const text=fieldText(field);
 if(trigger.textContent!==text)trigger.textContent=text;
 if(trigger.hidden!==field.hidden)trigger.hidden=field.hidden;
 const disabled=field.disabled||field.readOnly;if(trigger.disabled!==Boolean(disabled))trigger.disabled=Boolean(disabled);
 const label=field.getAttribute('aria-label')||(fieldLabels.get(field)||[]).flatMap(label=>
  [...label.childNodes].filter(n=>n!==field&&n!==trigger&&n.tagName!=='SMALL').map(n=>n.textContent.trim()).filter(Boolean)
 ).join(' ');
 const caption=(label||'Выбрать период')+' · '+text;
 if(trigger.getAttribute('aria-label')!==caption)trigger.setAttribute('aria-label',caption);
}
function enhance(panel){
 function sync(){
  for(const field of panel.querySelectorAll(nativeFields)){
   let trigger=controls.get(field);
   if(!trigger){
    trigger=btn('',event=>{event.preventDefault();openField(field,trigger);});
    trigger.className='ref-calendar-field button date-field-trigger';trigger.setAttribute('aria-haspopup','dialog');
    const labels=Array.from(field.labels||[]);
    trigger.id=(field.id||'periodField'+(++fieldIndex))+'Calendar';
    fieldLabels.set(field,labels);
    for(const label of labels)label.htmlFor=trigger.id;
    controls.set(field,trigger);sourceFields.set(trigger,field);
    field.classList.add('ref-calendar-source');field.after(trigger);
   }
   syncField(field);
  }
 }
 const observer=new MutationObserver(sync);
 observer.observe(panel,{subtree:true,childList:true,attributes:true,attributeFilter:['type','disabled','readonly','hidden','value','data-range-boundary']});
 panel.addEventListener('change',sync);panel.addEventListener('input',sync);
 panel.addEventListener('focusin',event=>{if(sourceFields.has(event.target))sync();});
 sync();return sync;
}
function kindOf(field){return field.id==='dailyYear'||field.dataset.periodType==='year'?'year':({month:'month',week:'week'})[field.type]||'day';}
function fieldText(field){
 if(field.options)return field.selectedOptions[0]?.textContent||'Все периоды';
 const kind=kindOf(field),date=window.nativePeriodSelection.normalize(kind,field.value);
 if(!date)return kind==='year'?'Выбрать год':kind==='month'?'Выбрать месяц':'Выбрать дату';
 const boundary=field.dataset.rangeBoundary;
 if(boundary)return stamp(boundary==='end'?period(date,kind)[1]:date);
 if(kind==='year')return date.slice(0,4);
 if(kind==='month')return new Intl.DateTimeFormat('ru-RU',{month:'long',year:'numeric',timeZone:'UTC'}).format(dateOf(date));
 if(kind==='week')return stamp(date)+' — '+stamp(period(date,kind)[1]);
 return stamp(date);
}
function openField(field,anchor){
 const title=anchor.getAttribute('aria-label'),fallback=window.referenceFilters?.scope?.from||serial(new Date());
 const commit=value=>{
  field.value=value;field.dispatchEvent(new Event('input',{bubbles:true}));field.dispatchEvent(new Event('change',{bubbles:true}));
  if(anchor.isConnected)anchor.textContent=fieldText(field);
 };
 if(field.options){
  const variants=new Map();
  for(const option of field.options){
   const [kind,date]=option.value.split(':');
   if(!valid(date)||option.disabled)continue;
   if(!variants.has(kind))variants.set(kind,new Set());variants.get(kind).add(date);
  }
  const [selectedKind,date]=field.value.split(':'),unit=variants.has(selectedKind)?selectedKind:variants.keys().next().value||'day';
  openCalendar({anchor,title,initial:date||variants.get(unit)?.values().next().value||fallback,unit,variants,allowed:variants.get(unit)||new Set(),allLabel:'Все периоды',allSelected:field.value==='all',
   spanFor:(v,k)=>k==='week'?[v,day(v,6)]:period(v,k),apply:(v,k)=>commit(v?k+':'+v:'all')});
  return;
 }
 const unit=kindOf(field),selection=window.nativePeriodSelection;
 const initial=selection.normalize(unit,field.value)||fallback;
 const pair=ranges.get(field)||nativePair(field);
 if(pair)return openPair(anchor,pair,field,initial);
 const allowed={has:value=>{const raw=selection.fromIsoDate(value,unit);return Boolean(raw)&&(!field.min||(unit==='year'?Number(raw)>=Number(field.min):raw>=field.min))&&(!field.max||(unit==='year'?Number(raw)<=Number(field.max):raw<=field.max));}};
 const optional=!field.required&&!field.dataset.periodType;
 openCalendar({anchor,title,initial,unit,allowed,allLabel:optional?(field.id==='dailyYear'?'Определить по Excel':'Очистить дату'):null,allSelected:optional&&!field.value,
  apply:value=>commit(value?selection.fromIsoDate(value,unit):'')});
}
window.referenceCalendar=Object.freeze({open:openCalendar,savedWeeksForDay,enhance,syncField,bindRange,clearButton,period,day,dateAt,dateOf,stamp,valid});
})();
