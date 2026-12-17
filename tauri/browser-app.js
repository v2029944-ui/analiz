'use strict';

const $ = (id) => document.getElementById(id);
const METRIC_CAPTIONS = {
  average: 'Средняя сумма на работу',
  perWork: 'Средняя сумма на одну работу',
  completed: 'Количество выполненных работ',
  count: 'Количество работ'
};
const DEFAULT_ORGS = ['СМУ16', 'АВТО', 'ТРАК', 'ЦЕНТР'];
const REPORT_TYPES = ['week','month','day'];
const DB_NAME = 'work-reports-local-v1';
const DB_VERSION = 1;
const COLORS = Array.from({length:8},(_,index)=>'var(--plot-'+index+')');
const state = { db: null, reports: [], settings: { orgNames: DEFAULT_ORGS.slice(), groups: [], catalog: [] },
  browserWriteBlock: 'Запись заблокирована до завершения чтения хранилища.',
  workbook: null, fileName: '', pending: [], catalogPreview: [], selectedCategories: new Set(), selectionInitialized: false,
  chart: 'line', chartMetrics:new Set(['amount','count','average']), editingGroup: null, selectedWorks: new Set(),
  selectedOrganizations:new Set(DEFAULT_ORGS), orgSelectionInitialized:false,
  selectedMetrics:new Set(['amount']) };

function notice(message, error) {
  const node = $('flash');
  node.textContent = message;
  node.classList.toggle('error', !!error);
  node.hidden = false;
  node.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
}
function number(value) {
  if (typeof value === 'number') return Number.isFinite(value) ? value : null;
  if (value === null || value === undefined || String(value).trim() === '') return null;
  const cleaned = String(value).replace(/\s|\u00a0/g, '').replace(',', '.');
  const result = Number(cleaned);
  return Number.isFinite(result) ? result : null;
}
function round(value, decimals) { const p = 10 ** decimals; return Math.round((value + Number.EPSILON) * p) / p; }
// A missing source amount invalidates the complete monetary total, not the quantity.
function addAmount(total,value){return total===null||value===null?null:total+value;}
function mergeAmounts(total,value){
  total.amount=addAmount(total.amount,value.amount);
  const known=value.knownAmount??value.amount;
  if(known!==null)total.knownAmount=(total.knownAmount??0)+known;
}
const amountFormatter=new Intl.NumberFormat('ru-RU',{minimumFractionDigits:2,maximumFractionDigits:2});
const countFormatter=new Intl.NumberFormat('ru-RU',{maximumFractionDigits:3});
const numberFormatter=new Intl.NumberFormat('ru-RU',{maximumFractionDigits:2});
function fmtNumber(value, metric) {
  if (!Number.isFinite(value)) return '—';
  const formatter=metric==='count'?countFormatter:metric==='amount'||metric==='average'?amountFormatter:numberFormatter;
  return formatter.format(value);
}
function normalized(s) { return String(s || '').toLocaleLowerCase('ru-RU').replace(/[.,;:]+$/g,'').replace(/\s+/g,' ').trim(); }
// Prefixes precede substrings for every nonempty query; empty search retains the list order.
function searchNames(items,query,nameOf=item=>item,extraOf=()=>[]){
  const term=normalized(query);if(!term)return [...items];
  const short=[...term].length<3;
  return items.filter(item=>{
    const name=normalized(nameOf(item));
    return name.includes(term)||(!short&&extraOf(item).some(value=>normalized(value).includes(term)));
  }).sort((a,b)=>Number(!normalized(nameOf(a)).startsWith(term))-Number(!normalized(nameOf(b)).startsWith(term))||String(nameOf(a)).localeCompare(String(nameOf(b)),'ru'));
}
function uuid() { return typeof crypto !== 'undefined' && crypto.randomUUID ? crypto.randomUUID() : String(Date.now()) + '-' + Math.random().toString(36).slice(2); }
function reportDateString(date){
  const year=date.getUTCFullYear();
  return year>=1&&year<=9999?date.toISOString().slice(0,10):null;
}
function addDays(iso, n) { const dt = new Date(iso + 'T12:00:00Z'); dt.setUTCDate(dt.getUTCDate() + n); return reportDateString(dt); }
function addMonths(iso, n) { const dt = new Date(iso?.slice(0,7) + '-01T12:00:00Z'); dt.setUTCMonth(dt.getUTCMonth()+n); return reportDateString(dt); }
function lastDayOfMonth(iso) { const dt=new Date(iso+'T12:00:00Z');dt.setUTCMonth(dt.getUTCMonth()+1,0);return reportDateString(dt); }
function periodEnd(start, type) { return type==='day'?start:type==='month'?lastDayOfMonth(start):addDays(start,6); }
function periodTitle(type){return {day:'День',week:'Неделя',month:'Месяц'}[type]||'Период';}
function periodScale(type){return {day:'дни',week:'недели',month:'месяцы'}[type]||'периоды';}
function periodUnit(type,count){
  const forms={day:['день','дня','дней'],week:['неделя','недели','недель'],month:['месяц','месяца','месяцев']}[type]||['период','периода','периодов'];
  return ruPlural(count,...forms);
}
function plotPeriodLabel(period){
  return period.type==='day'?displayDay(period.start).slice(0,5):period.type==='week'?displayDay(period.start).slice(0,5)+'–'+displayDay(period.end).slice(0,5):period.start.slice(0,7);
}
function displayDay(iso) { if (!iso) return '—'; const a=iso.split('-'); return a[2]+'.'+a[1]+'.'+a[0]; }
function displayPeriod(r) {
  if(r.type==='day')return displayDay(r.start);
  return r.type === 'month' ? new Intl.DateTimeFormat('ru-RU', { month:'long', year:'numeric', timeZone:'UTC' }).format(new Date(r.start+'T12:00:00Z'))
    : displayDay(r.start)+' — '+displayDay(r.end);
}
function elem(tag, text, className) {
  const node=document.createElement(tag);
  if (text !== undefined && text !== null) node.textContent=String(text);
  if (className) node.className=className;
  return node;
}
function empty(node, text) { node.replaceChildren(elem('div',text,'empty')); }
function request(req) { return new Promise((resolve,reject) => { req.onsuccess=()=>resolve(req.result);req.onerror=()=>reject(req.error); }); }
function txDone(tx) { return new Promise((resolve,reject)=>{ tx.oncomplete=()=>resolve();tx.onerror=()=>reject(tx.error);tx.onabort=()=>reject(tx.error||Error('Транзакция прервана')); }); }
async function openDb() {
  return new Promise((resolve,reject)=>{
    const r=indexedDB.open(DB_NAME,DB_VERSION);
    r.onupgradeneeded=()=>{const db=r.result;if(!db.objectStoreNames.contains('reports')) db.createObjectStore('reports',{keyPath:'id'});if(!db.objectStoreNames.contains('settings')) db.createObjectStore('settings',{keyPath:'key'});};
    r.onsuccess=()=>resolve(r.result);
    r.onerror=()=>reject(r.error);
  });
}
const FALLBACK_KEY='work-reports-local-json-v1';
function fallbackSave(reports=state.reports,settings=state.settings){
  if(state.browserWriteBlock)throw Error(state.browserWriteBlock);
  try{
    localStorage.setItem(FALLBACK_KEY,JSON.stringify({reports,settings}));
  }catch(err){
    throw new Error('Данные не сохранены: браузер запретил запись или хранилище заполнено. Прежние отчёты не заменены. Скачайте резервную копию и освободите место.',{cause:err});
  }
}
// browser-only begin storage
async function loadData(db=state.db) {
  if(window.desktopAPI){
    const data=await window.desktopAPI.load();
    state.reports=data.reports;
    state.settings=data.settings;
    return;
  }
  if(!db) {
    const stored=localStorage.getItem(FALLBACK_KEY);
    if(stored===null)return;
    const v=JSON.parse(stored);
    if(!Array.isArray(v?.reports))throw Error('Запасное хранилище не содержит списка отчётов.');
    state.reports=v.reports;
    if(v.settings && Array.isArray(v.settings.orgNames) && v.settings.orgNames.length===4)
      state.settings={orgNames:v.settings.orgNames,groups:Array.isArray(v.settings.groups)?v.settings.groups:[],
        catalog:Array.isArray(v.settings.catalog)?v.settings.catalog:[]};
    return;
  }
  const tx=db.transaction(['reports','settings'],'readonly');
  const reportRead=tx.objectStore('reports').getAll();
  const settingsRead=tx.objectStore('settings').get('main');
  const [reports,saved]=await Promise.all([request(reportRead),request(settingsRead)]);
  state.reports=reports;
  if(saved && saved.value) state.settings={
    orgNames:Array.isArray(saved.value.orgNames) && saved.value.orgNames.length===4 ? saved.value.orgNames : DEFAULT_ORGS.slice(),
    groups:Array.isArray(saved.value.groups) ? saved.value.groups : [],
    catalog:Array.isArray(saved.value.catalog) ? saved.value.catalog : [] };
}
async function saveSettings(next=state.settings) {
  if(window.desktopAPI){
    if(state.desktopBlocked)throw Error('Запись запрещена: не удалось открыть данные на диске.');
    await window.desktopAPI.save({reports:state.reports,settings:next});
    state.settings=next;return;
  }
  if(!state.db){fallbackSave(state.reports,next);state.settings=next;return;}
  const tx=state.db.transaction('settings','readwrite');
  tx.objectStore('settings').put({key:'main',value:next});
  await txDone(tx);state.settings=next;
}
async function storeReports(next) {
  if(window.desktopAPI){
    if(state.desktopBlocked)throw Error('Запись запрещена: не удалось открыть данные на диске.');
    await window.desktopAPI.save({reports:next,settings:state.settings});
    state.reports=next;return;
  }
  if(!state.db){fallbackSave(next,state.settings);state.reports=next;return;}
  const tx=state.db.transaction('reports','readwrite'),store=tx.objectStore('reports');
  store.clear(); for(const r of next) store.put(r);
  await txDone(tx); state.reports=next;
}
async function storeAllData(reports,settings){
  if(window.desktopAPI){
    if(state.desktopBlocked)throw Error('Запись запрещена: не удалось открыть данные на диске.');
    await window.desktopAPI.save({reports,settings});
    state.reports=reports;state.settings=settings;return;
  }
  if(!state.db){fallbackSave(reports,settings);state.reports=reports;state.settings=settings;return;}
  const tx=state.db.transaction(['reports','settings'],'readwrite'),store=tx.objectStore('reports');
  store.clear();for(const report of reports)store.put(report);
  tx.objectStore('settings').put({key:'main',value:settings});
  await txDone(tx);
  state.reports=reports;state.settings=settings;
}
// browser-only end storage
function orgName(text) {
  const wanted=normalized(text);
  return state.settings.orgNames.find(x=>normalized(x)===wanted)||null;
}
function readTripleColumns(matrix) {
  const triples=[];
  for(let row=0;row<Math.min(10,matrix.length);row++){
    const v=matrix[row]||[];
    for(let c=0;c<v.length-2;c++){
      if(normalized(v[c+1]).includes('количеств') && normalized(v[c+2]).includes('сумм')) {
        if(!triples.some(t=>t.col===c)) triples.push({col:c,headerRow:row});
      }
    }
  }
  return triples.sort((a,b)=>a.col-b.col);
}
function excelColumnName(index){
  if(!Number.isInteger(index)||index<0||index>=2048)return null;
  let letters='';
  for(let n=index+1;n>0;n=Math.floor((n-1)/26))letters=String.fromCharCode(65+(n-1)%26)+letters;
  return letters;
}
function excelCellRef(column,row){
  const letters=excelColumnName(column);
  return letters&&Number.isInteger(row)&&row>0?letters+row:null;
}
function parseSheet(sheet,manualMappings=null,options={}) {
  const matrix=window.XLSX.utils.sheet_to_json(sheet,{header:1,raw:true,defval:null,blankrows:true});
  const triples=manualMappings===null?readTripleColumns(matrix):manualMappings;
  if(!triples.length) throw Error('Не найдены тройки столбцов «Работа / Количество / Сумма». Проверьте второй ряд заголовков.');
  return triples.map((triple,index)=>{
    const rows=[],warnings=[],totals=[],issues=[],organizations=new Set();
    let active=null, skipped=0, hasMismatch=false,overallRow=null;
    const sourceColumn=offset=>offset===0?triple.col:offset===1?(triple.countCol??triple.col+1):(triple.amountCol??triple.col+2);
    const cellsAt=(row,offsets)=>offsets.map(offset=>excelCellRef(sourceColumn(offset),row)).filter(Boolean);
    const numberCells=(row,q,a)=>cellsAt(row,[...(q===null?[1]:[]),...(a===null?[2]:[])]);
    const issue=(type,reason,row,organization=active?.name||null,raw=null,extra={})=>{
      const cells=Array.isArray(extra.cells)?extra.cells:cellsAt(row,[1,2]);
      issues.push({type,reason,row,organization,raw,...extra,cells});
    };
    function addWork(work,q,a) {
      rows.push({organization:active.name,work,count:q,amount:a});
      organizations.add(active.name);
      active.actual.count+=q;active.actual.amount=addAmount(active.actual.amount,a);
    }
    function checkBlock() {
      if(!active||active.expectedCount===null||active.expectedAmount===null) return;
      const actual=active.actual;
      if(Math.abs(actual.count-active.expectedCount)>0.001 || actual.amount!==null&&Math.abs(actual.amount-active.expectedAmount)>0.03) {
        hasMismatch=true;
        warnings.push('Не сошлись контрольные значения '+active.name+': количество '+fmtNumber(actual.count,'count')+' / '+fmtNumber(active.expectedCount,'count')+', сумма '+fmtNumber(actual.amount,'amount')+' / '+fmtNumber(active.expectedAmount,'amount'));
        issue('mismatch',warnings.at(-1),active.sourceRow,active.name,null,{expected:{count:active.expectedCount,amount:active.expectedAmount},actual:{...actual}});
      }
    }
    for(let ri=triple.headerRow+1;ri<matrix.length;ri++){
      const values=matrix[ri]||[];
      const work=String(values[triple.col]??'').trim();
      const q=number(values[sourceColumn(1)]),a=number(values[sourceColumn(2)]);
      const raw=[values[triple.col]??null,values[sourceColumn(1)]??null,values[sourceColumn(2)]??null];
      const blankPair=raw.slice(1).every(value=>value===null||String(value).trim()==='');
      if(!work) {
        if(q!==null && a!==null && active) {
          addWork('[Без названия — строка '+(ri+1)+']',q,a);
          warnings.push('Строка '+(ri+1)+' имеет количество и сумму, но название работы пустое. Включена в итоги с временным названием.');
          issue('empty-name',warnings.at(-1),ri+1,active.name,raw,{cells:cellsAt(ri+1,[0])});
        } else if(q!==null || a!==null) {
          skipped++;
          warnings.push('Строка '+(ri+1)+' без названия содержит числовые данные, но не может быть импортирована: проверьте оба числа и подразделение.');
          issue('invalid',warnings.at(-1),ri+1,active?.name||null,raw,
            {skipped:true,cells:cellsAt(ri+1,[0,...(q===null?[1]:[]),...(a===null?[2]:[])])});
        } else if(raw.slice(1).some(x=>x!==null&&String(x).trim()!=='')){
          skipped++;warnings.push('Строка '+(ri+1)+' без названия содержит некорректные значения.');
          issue('invalid',warnings.at(-1),ri+1,active?.name||null,raw,
            {skipped:true,cells:cellsAt(ri+1,[0,...(raw[1]!==null&&String(raw[1]).trim()!==''?[1]:[]),
              ...(raw[2]!==null&&String(raw[2]).trim()!==''?[2]:[])])});
        }
        continue;
      }
      if(/^(итого|всего)(\s|:|$)/i.test(work)) {
        if(options.dailyWide&&blankPair){if(rows.length)break;continue;}
        if(rows.length||options.dailyWide) {
          checkBlock();
          overallRow=ri+1;
          if(q===null||a===null){warnings.push('Общий итог (строка '+(ri+1)+') содержит некорректное количество или сумму.');issue('invalid',warnings.at(-1),ri+1,null,raw,{cells:numberCells(ri+1,q,a)});}
          totals.push({type:'all',count:number(values[sourceColumn(1)]),amount:number(values[sourceColumn(2)]),row:ri+1});
          break;
        }
        continue;
      }
      const known=orgName(work);
      if(known) {
        checkBlock();
        if(options.dailyWide&&blankPair){active={name:known,actual:{count:0,amount:0},expectedCount:null,expectedAmount:null,sourceRow:ri+1};continue;}
        if(q===null||a===null){warnings.push('Итог подразделения '+known+' (строка '+(ri+1)+') не содержит оба числа');issue('invalid',warnings.at(-1),ri+1,known,raw,{cells:numberCells(ri+1,q,a)});active=null;continue;}
        active={name:known,actual:{count:0,amount:0},expectedCount:q,expectedAmount:a,sourceRow:ri+1};
        totals.push({type:'org',name:known,count:q,amount:a,row:ri+1});
        organizations.add(known);
        continue;
      }
      if(options.dailyWide&&blankPair)continue;
      const missingAmount=a===null&&dailyBlank(raw[2]);
      if(q===null||(a===null&&!missingAmount)){skipped++;const reason='Пропущена строка '+(ri+1)+' (нет количества или суммы): '+work.slice(0,65);if(skipped<=6)warnings.push(reason);issue('invalid',reason,ri+1,active?.name||null,raw,{skipped:true,cells:numberCells(ri+1,q,a)});continue;}
      if(!active){skipped++;const reason='Строка '+(ri+1)+' без распознанного подразделения: '+work.slice(0,65);if(skipped<=6)warnings.push(reason);issue('skipped',reason,ri+1,null,raw,{skipped:true,cells:cellsAt(ri+1,[0])});continue;}
      addWork(work,q,a);
      if(missingAmount){
        const reason='Сумма не указана в строке '+(ri+1)+': '+work.slice(0,65);
        warnings.push(reason);issue('warning',reason,ri+1,active.name,raw,{cells:cellsAt(ri+1,[2])});
      }
    }
    if(active && !totals.some(t=>t.type==='all'))checkBlock();
    if(skipped>6)warnings.push('Всего пропущено строк: '+skipped);
    const byCount=rows.reduce((x,r)=>x+r.count,0),byAmount=rows.reduce((x,r)=>addAmount(x,r.amount),0);
    const total=totals.find(x=>x.type==='all');
    if(total && Number.isFinite(total.count) && Number.isFinite(total.amount) && (Math.abs(byCount-total.count)>0.001||byAmount!==null&&Math.abs(byAmount-total.amount)>0.03)) {
      hasMismatch=true;
      warnings.push('Общий итог не совпадает с детализацией (сверьте строки)');
      issue('mismatch',warnings.at(-1),overallRow,null,null,{expected:{count:total.count,amount:total.amount},actual:{count:byCount,amount:byAmount}});
    }
    const explicitZero=!!options.dailyWide&&!rows.length&&totals.some(t=>t.type==='org')&&totals.every(t=>t.count===0&&t.amount===0);
    if(!rows.length&&!explicitZero)warnings.push('Нет распознанных работ');
    return {index:index+1,col:triple.col,countCol:sourceColumn(1),amountCol:sourceColumn(2),headerRow:triple.headerRow,rows,warnings,issues,hasMismatch,totals,...(explicitZero?{explicitZero:true}:{}),
      count:round(byCount,6),amount:byAmount===null?null:round(byAmount,2),organizations:[...organizations]};
  });
}

// Shared daily matrix importer: no report arithmetic is inferred from names or empty cells.
function reportToday(){const date=new Date();return String(date.getFullYear()).padStart(4,'0')+'-'+String(date.getMonth()+1).padStart(2,'0')+'-'+String(date.getDate()).padStart(2,'0');}
function dailyBlank(value){return value===null||value===undefined||String(value).trim()==='';}
function dailyMergedCells(sheet){
  if(sheet['!dailyMerges'])return sheet['!dailyMerges'];
  return sheet['!dailyMerges']=(sheet['!merges']||[]).map(ref=>{
    const match=/^([A-Z]+)(\d+):([A-Z]+)(\d+)$/.exec(ref);if(!match)return null;
    return {c:excelColumnIndex(match[1]),r:Number(match[2])-1,endCol:excelColumnIndex(match[3]),endRow:Number(match[4])-1};
  }).filter(x=>x&&x.c!==null&&x.endCol!==null);
}
function dailyHeaderCell(sheet,row,col,local=false){
  const value=sheet[row]?.[col];
  const merge=dailyMergedCells(sheet).find(m=>row>=m.r&&row<=m.endRow&&col>=m.c&&col<=m.endCol);
  if(local&&merge&&merge.endCol-merge.c>1)return null;
  return !dailyBlank(value)?value:merge?sheet[merge.r]?.[merge.c]:null;
}
function dailyHeaderInfo(sheet,mapping=null){
  if(mapping){
    const {workCol,headerRow,firstDayCol}=mapping;
    if(![workCol,headerRow,firstDayCol].every(Number.isInteger)||workCol<0||firstDayCol<0||workCol>=2048||firstDayCol>=2048||headerRow<0||headerRow>=sheet.length)
      throw Error('Проверьте ручные столбцы и строку заголовков.');
    if(mapping.totalAmountCol!=null&&mapping.totalCountCol==null)throw Error('Укажите столбец итогового количества вместе с итоговой суммой.');
    if([mapping.totalCountCol,mapping.totalAmountCol].some(col=>col!=null&&(!Number.isInteger(col)||col<0||col>=2048)))
      throw Error('Итоговые столбцы должны быть в пределах листа Excel.');
    const width=sheet.reduce((n,row)=>Math.max(n,row?.length||0),0),end=mapping.totalCountCol??width;
    const pairs=[];for(let c=firstDayCol;c+1<end;c+=2)pairs.push({countCol:c,amountCol:c+1});
    const totals=mapping.totalCountCol==null?null:{countCol:mapping.totalCountCol,amountCol:mapping.totalAmountCol??mapping.totalCountCol+1};
    const columns=[workCol,...pairs.flatMap(pair=>[pair.countCol,pair.amountCol])];
    if(totals)columns.push(totals.countCol,totals.amountCol);
    if(!pairs.length||pairs.length>1024||columns.some(col=>!Number.isInteger(col)||col<0||col>=2048)||new Set(columns).size!==columns.length)
      throw Error('Проверьте столбцы ручной разметки: работа, дневные значения и итоги должны занимать разные столбцы.');
    return {workCol,headerRow,pairs,totals};
  }
  for(let r=0;r<sheet.length;r++){
    const row=sheet[r]||[],pairs=[];
    for(let c=0;c+1<row.length;c++)if(/количеств|кол[\s.-]*во|^кол\.?$|объ[её]м/.test(normalized(row[c]))&&/сумм|стоимост|выручк/.test(normalized(row[c+1]))){pairs.push({countCol:c,amountCol:c+1});c++;}
    if(pairs.length<2)continue;
    const workCols=[];
    const workCandidates=[...new Set([...Array(pairs[0].countCol).keys(),...pairs.map(pair=>pair.countCol-1)])];
    for(const c of workCandidates){const label=normalized(dailyHeaderCell(sheet,r,c));if(/наименован|работ|услуг/.test(label)&&!/количеств|кол[\s.-]*во|сумм|стоимост/.test(label))workCols.push(c);}
    if(workCols.length>1)continue; // Existing horizontal triples have a separate work column for every period.
    let workCol=workCols[0];
    if(workCol===undefined){
      for(let ri=r+1;ri<sheet.length&&workCol===undefined;ri++)for(let c=0;c<pairs[0].countCol;c++)if(orgName(sheet[ri]?.[c])){workCol=c;break;}
    }
    if(workCol===undefined||workCol>=pairs[0].countCol)continue;
    const organizationColumns=new Set();
    for(let ri=r+1;ri<sheet.length;ri++)for(const col of workCandidates){
      const value=sheet[ri]?.[col];if(typeof value==='string'&&orgName(value))organizationColumns.add(col);
      if(organizationColumns.size>1)return null;
    }
    return {workCol,headerRow:r,pairs,totals:null};
  }
  return null;
}
function findDailySheets(workbook){return workbook.SheetNames.filter(name=>!!dailyHeaderInfo(workbook.Sheets[name]));}
function typedExcelDate(value){
  // Excel dates belong to the workbook calendar, including when its timestamp carries an offset.
  const match=/^(\d{4}-\d{2}-\d{2})(?:T(?:[01]\d|2[0-3]):[0-5]\d(?::[0-5]\d(?:\.\d+)?)?(?:Z|[+-](?:[01]\d|2[0-3]):[0-5]\d)?)?$/.exec(value);
  return match&&validReportDate(match[1])?match[1]:null;
}
function dailyDateParts(value,date1904=false,forceSerial=false){
  if(value instanceof Date&&!Number.isNaN(value.getTime()))return {year:value.getUTCFullYear(),month:value.getUTCMonth()+1,day:value.getUTCDate()};
  if(typeof value==='number'&&value>=(date1904?0:1)&&value<2958466&&(forceSerial||value>=20000)){
    const n=Math.floor(value);if(!date1904&&n===60)throw Error('Несуществующая дата Excel 29.02.1900.');
    const base=Date.UTC(date1904?1904:1899,date1904?0:11,date1904?1:n<60?31:30);
    const date=new Date(base+n*86400000);return {year:date.getUTCFullYear(),month:date.getUTCMonth()+1,day:date.getUTCDate()};
  }
  if(typeof value!=='string')return null;
  if(forceSerial){
    const date=typedExcelDate(value);if(!date)return null;
    return {year:+date.slice(0,4),month:+date.slice(5,7),day:+date.slice(8)};
  }
  const text=value.trim().toLowerCase().replace(/^(?:количество|кол[.-]?во|сумма)\s*[:;,·—-]?\s*/,'').replace(/[\s,:;·—-]*(?:количество|кол[.-]?во|сумма)$/,'').replace(/\s+г\.?$/,'');
  let m=/^(\d{4})-(\d{1,2})-(\d{1,2})(?:[t ]00:00(?::00)?)?$/.exec(text);
  if(m)return {year:+m[1],month:+m[2],day:+m[3]};
  m=/^(\d{1,2})[./-](\d{1,2})(?:[./-](\d{4}|\d{2}))?(?:\s*\((?:пн|вт|ср|чт|пт|сб|вс)\))?$/.exec(text);
  if(m)return {year:m[3]?.length===4?Number(m[3]):null,yearSuffix:m[3]?.length===2?Number(m[3]):null,month:+m[2],day:+m[1]};
  const months=['январ','феврал','март','апрел','ма[йя]','июн','июл','август','сентябр','октябр','ноябр','декабр'];
  m=/^(\d{1,2})\s+([а-яё]+)\.?\s*(\d{4})?$/.exec(text);
  if(m){const month=months.findIndex(pattern=>new RegExp('^'+pattern).test(m[2]));if(month>=0)return {year:m[3]?+m[3]:null,month:month+1,day:+m[1]};}
  return null;
}
function dailyColumnDate(sheet,info,col){
  for(let row=info.headerRow;row>=0;row--){
    const merge=dailyMergedCells(sheet).find(m=>row>=m.r&&row<=m.endRow&&col>=m.c&&col<=m.endCol);
    const styled=sheet['!dateCells']?.has(row+':'+col)||merge&&sheet['!dateCells']?.has(merge.r+':'+merge.c);
    const parts=dailyDateParts(dailyHeaderCell(sheet,row,col,true),sheet['!date1904'],styled);
    if(parts)return {parts,row,col};
  }
  for(let row=info.headerRow-1;row>=0;row--){
    const day=dailyHeaderCell(sheet,row,col,true);if(!/^\d{1,2}$/.test(String(day??'')))continue;
    for(let higher=row-1;higher>=0;higher--){
      const parts=dailyDateParts(day+' '+String(dailyHeaderCell(sheet,higher,col)||''));
      if(parts)return {parts,row,col};
    }
  }
  return null;
}
function dailyHeaderDate(sheet,info,pair){
  const candidates=[pair.countCol,pair.amountCol].map(col=>dailyColumnDate(sheet,info,col)).filter(Boolean);
  if(!candidates.length)return null;
  const first=candidates[0];
  for(const next of candidates.slice(1)){
    const a=first.parts,b=next.parts;
    if(a.day!==b.day||a.month!==b.month||(a.year&&b.year&&a.year!==b.year)||
      (a.year&&b.yearSuffix!=null&&a.year%100!==b.yearSuffix)||(b.year&&a.yearSuffix!=null&&b.year%100!==a.yearSuffix)||
      (a.yearSuffix!=null&&b.yearSuffix!=null&&a.yearSuffix!==b.yearSuffix))
      throw Error('Даты количества и суммы различаются: '+excelCellRef(first.col,first.row+1)+' / '+excelCellRef(next.col,next.row+1)+'. Проверьте шапку.');
    if(!a.year&&b.year)a.year=b.year;
    if(a.yearSuffix==null&&b.yearSuffix!=null)a.yearSuffix=b.yearSuffix;
  }
  return first;
}
function dailyPeriodCoverage(sheetName,headerText,year,dates){
  const text=(sheetName+' '+headerText).toLowerCase();
  let m=/(?:^|[^a-z0-9])(?:q\s*|кв\.?\s*)([1-4])(?:[^a-z0-9]|$)/i.exec(text)||/([1-4])\s*кв(?:артал|\.)?/i.exec(text);
  if(!m){const roman=/(?:^|\s)(iv|iii|ii|i)\s*(?:квартал|кв\.?)/i.exec(text);if(roman)m=[roman[0],String({i:1,ii:2,iii:3,iv:4}[roman[1].toLowerCase()])];}
  if(m){const month=(+m[1]-1)*3;return {start:year+'-'+String(month+1).padStart(2,'0')+'-01',end:new Date(Date.UTC(year,month+3,0)).toISOString().slice(0,10)};}
  if(/годов|за\s+\d{4}\s*год|year|annual/i.test(text)||dates.length>=364)return {start:year+'-01-01',end:year+'-12-31'};
  return {start:dates.slice().sort()[0],end:dates.slice().sort().at(-1)};
}
function parseDailyWorkbook(workbook,options={}){
  const mappings=new Map(Object.entries(options.mappings||{}));
  const names=options.sheets?.length?options.sheets:workbook.SheetNames.filter(name=>mappings.has(name)||dailyHeaderInfo(workbook.Sheets[name]));
  for(const name of mappings.keys())if(!names.includes(name))throw Error('Лист «'+name+'» из ручной настройки отсутствует среди листов для загрузки. Проверьте книгу и правило.');
  if(!names.length)throw Error('Не найдены листы с общим столбцом работ и дневными парами. Выберите лист и ручную настройку.');
  if(names.length>12||new Set(names).size!==names.length)throw Error('Выберите не более 12 разных листов.');
  const reports=[],sheets=[],seenDates=new Map();
  for(const name of names){
    const sheet=workbook.Sheets[name];if(!sheet)throw Error('Лист «'+name+'» отсутствует в книге.');
    try{
      const info=dailyHeaderInfo(sheet,mappings.get(name));
      if(!info)throw Error('Не найдены дневные пары. Укажите столбцы и строку заголовков вручную.');
      const headerText=sheet.slice(0,info.headerRow+1).map(row=>(row||[]).filter(value=>typeof value==='string').join(' ')).join(' ');
      const pairs=[],totalPairs=[];
      for(const pair of info.pairs){
        let isTotal=false,metricTotal=false;
        for(let ri=0;ri<=info.headerRow;ri++)if(/итог|всего|общ(?:ее|ая|ий)|total/i.test(String(dailyHeaderCell(sheet,ri,pair.countCol,true)||''))){if(ri<info.headerRow)isTotal=true;else metricTotal=true;}
        if(isTotal){totalPairs.push(pair);continue;}
        const date=dailyHeaderDate(sheet,info,pair);
        if(!date&&metricTotal){totalPairs.push(pair);continue;}
        if(!date)throw Error('Не определена дата над '+excelColumnName(pair.countCol)+' / '+excelColumnName(pair.amountCol)+'. Укажите год и проверьте шапку; итоговые столбцы задайте вручную.');
        pairs.push({...pair,...date});
      }
      if(!pairs.length)throw Error('Нет распознанных дневных столбцов.');
      if(totalPairs.length>1&&!info.totals)throw Error('Несколько пар итоговых столбцов. Укажите нужные итоги вручную.');
      const totals=info.totals||totalPairs[0]||null;
      const years=new Set(pairs.map(pair=>pair.parts.year).filter(Boolean));
      if(options.year!==undefined&&options.year!==null&&options.year!==''){
        if(!Number.isInteger(Number(options.year))||+options.year<1900||+options.year>9999)throw Error('Год должен быть от 1900 до 9999.');
        if([...years].some(year=>year!==+options.year))throw Error('Указанный год не совпадает с полными датами шапки.');
      }
      if(!years.size){
        for(const value of [name,headerText])for(const match of value.matchAll(/(?:^|[^\d])(19\d{2}|20\d{2}|21\d{2})(?=[^\d]|$)/g))years.add(+match[1]);
        for(const row of sheet.slice(0,info.headerRow))for(const value of row||[])if(Number.isInteger(value)&&value>=1900&&value<=9999)years.add(value);
      }
      const year=options.year?+options.year:years.size===1?[...years][0]:null;
      if(!year)throw Error('Год не определён однозначно. Выберите его перед сохранением.');
      const dates=pairs.map(pair=>{
        if(pair.parts.yearSuffix!==null&&pair.parts.yearSuffix!==undefined&&year%100!==pair.parts.yearSuffix)throw Error('Выбранный год не совпадает с сокращёнными датами шапки.');
        const date=String(pair.parts.year||year).padStart(4,'0')+'-'+String(pair.parts.month).padStart(2,'0')+'-'+String(pair.parts.day).padStart(2,'0');
        if(!validReportDate(date))throw Error('Некорректная дата '+date+' в '+excelCellRef(pair.col,pair.row+1)+'.');
        if(seenDates.has(date))throw Error('Повторный день '+displayDay(date)+' на листах «'+seenDates.get(date)+'» и «'+name+'».');
        seenDates.set(date,name);return date;
      });
      const coverage=dailyPeriodCoverage(name,headerText,year,dates);
      const sourceIssues=[],sheetReports=[];
      for(let i=0;i<pairs.length;i++){
        const pair=pairs[i],start=dates[i];
        let any=false;
        for(let ri=info.headerRow+1;ri<sheet.length;ri++)if(!dailyBlank(sheet[ri]?.[pair.countCol])||!dailyBlank(sheet[ri]?.[pair.amountCol])){any=true;break;}
        if(!any){sourceIssues.push({type:'missing-day',reason:'Дневные столбцы '+displayDay(start)+' пусты; отчёт не создан, пропуск не заменён нулём.',date:start,row:null,cells:[excelCellRef(pair.col,pair.row+1)],scope:'source-period'});continue;}
        const parsed=parseSheet(sheet,[{col:info.workCol,countCol:pair.countCol,amountCol:pair.amountCol,headerRow:info.headerRow}],{dailyWide:true})[0];
        const report={...parsed,id:uuid(),type:'day',start,end:start,fileName:options.fileName||'',sheetName:name,sourceBlock:i+1,sourceCol:info.workCol,sourceCountCol:pair.countCol,sourceAmountCol:pair.amountCol,sourceCoverage:coverage,sourceFormat:'daily-wide',importedAt:new Date().toISOString()};
        // No detail values can be manufactured from non-zero control totals.
        if(!report.rows.length&&!report.explicitZero)report.warnings.push('Нет достоверной детализации дня: проверьте строки и подразделения.');
        sheetReports.push(report);
      }
      if(totals){
        for(let ri=info.headerRow+1;ri<sheet.length;ri++){
          const row=sheet[ri]||[],label=String(row[info.workCol]??'').trim();if(!label)continue;
          const expected={count:number(row[totals.countCol]),amount:number(row[totals.amountCol])};
          const raw=[row[info.workCol]??null,row[totals.countCol]??null,row[totals.amountCol]??null];
          if(raw.slice(1).every(dailyBlank))continue;
          const actual={count:0,amount:0};for(const pair of pairs){actual.count+=number(row[pair.countCol])??0;actual.amount+=number(row[pair.amountCol])??0;}
          const invalid=expected.count===null||expected.amount===null;
          if(invalid||Math.abs(actual.count-expected.count)>0.001||Math.abs(actual.amount-expected.amount)>0.03){
            sourceIssues.push({type:invalid?'invalid':'mismatch',reason:(invalid?'Некорректные итоговые значения':'Сумма дневных значений не совпадает с итогом квартала/года')+' — '+label+'.',row:ri+1,raw,expected,actual,organization:orgName(label),cells:[excelCellRef(totals.countCol,ri+1),excelCellRef(totals.amountCol,ri+1)],scope:'source-period'});
          }
        }
      }
      const expectedDates=new Set(dates),today=reportToday();
      for(let date=coverage.start;date&&date<=coverage.end&&date<=today;date=shiftPeriod('day',date,1))if(!expectedDates.has(date))sourceIssues.push({type:'missing-day',reason:'В шапке отсутствует день '+displayDay(date)+'. Нулевой отчёт не создан.',date,row:info.headerRow+1,cells:[],scope:'source-period'});
      // Blank future dates are expected in an accumulating quarterly/yearly workbook.
      const relevant=sourceIssues.filter(issue=>!issue.date||issue.date<=today);
      if(!sheetReports.length&&relevant.length)throw Error('Выбранный лист не содержит дневных отчётов, но имеет замечания или непустые итоги. Проверьте лист либо явно снимите его выбор. '+relevant.slice(0,3).map(issue=>issue.reason).join('; '));
      if(sheetReports.length&&relevant.length){const first=sheetReports[0];first.issues.push(...relevant);first.warnings.push(...relevant.map(issue=>issue.reason));if(relevant.some(issue=>issue.type==='mismatch'))first.hasMismatch=true;}
      if(relevant.length)for(const report of sheetReports)report.sourceControlDate=sheetReports[0]?.start;
      reports.push(...sheetReports);sheets.push({name,year,days:sheetReports.length,columns:pairs.length,coverage,issues:sourceIssues,totals});
    }catch(err){throw Error('Файл «'+(options.fileName||'Excel')+'», лист «'+name+'»: '+err.message);}
  }
  if(!reports.length)throw Error('В выбранных листах нет заполненных дневных данных. Пустые пары не считаются нулями.');
  return {reports,sheets,days:reports.length};
}

function excelColumnIndex(text){
  const value=String(text||'').trim().toUpperCase();
  if(!/^[A-Z]{1,3}$/.test(value))return null;
  let col=0;for(const letter of value)col=col*26+letter.charCodeAt(0)-64;
  return col<=2048?col-1:null;
}
function addImportMapping(cols=null){
  const root=$('importColumnMappings');
  if(root.children.length>=12)throw Error('За один импорт можно настроить не более 12 наборов столбцов.');
  const index=root.children.length,block=elem('fieldset',null,'import-column-row'),legend=elem('legend','Набор '+(index+1));
  block.append(legend);
  const fields=[['Работа','work',cols?excelColumnName(cols.col):'A'],['Количество','count',cols?excelColumnName(cols.countCol??cols.col+1):'B'],['Сумма','amount',cols?excelColumnName(cols.amountCol??cols.col+2):'C'],['Строка заголовка','header',String(cols?cols.headerRow+1:2)]];
  for(const [title,role,value]of fields){
    const label=elem('label',title),input=elem('input');
    input.type=role==='header'?'number':'text';input.value=value;
    input.dataset.role=role;input.required=true;
    if(role==='header'){input.min='1';input.max='60000';input.step='1';}
    else {input.maxLength=3;input.autocomplete='off';input.spellcheck=false;}
    input.addEventListener('change',()=>{state.pending=[];$('saveImport').disabled=true;renderImportDateFields();});
    label.append(input);block.append(label);
  }
  const remove=elem('button','Удалить набор','button secondary');remove.type='button';
  remove.addEventListener('click',()=>{
    block.remove();
    [...root.children].forEach((row,i)=>row.querySelector('legend').textContent='Набор '+(i+1));
    state.pending=[];$('saveImport').disabled=true;renderImportDateFields();
  });
  block.append(remove);root.append(block);
}
function manualImportMappings(){
  const blocks=[...$('importColumnMappings').children];
  if(!blocks.length)throw Error('Добавьте хотя бы один набор столбцов.');
  const used=new Set();
  return blocks.map((block,i)=>{
    const value=role=>block.querySelector('[data-role="'+role+'"]')?.value;
    const columns=['work','count','amount'].map(role=>excelColumnIndex(value(role)));
    if(columns.some(col=>col===null))throw Error('Набор '+(i+1)+': укажите корректные буквы столбцов Excel (A–SF).');
    if(new Set(columns).size!==3)throw Error('Набор '+(i+1)+': работа, количество и сумма должны быть в разных столбцах.');
    for(const col of columns){if(used.has(col))throw Error('Столбец '+excelColumnName(col)+' указан в нескольких наборах.');used.add(col);}
    const header=Number(value('header'));
    if(!Number.isInteger(header)||header<1||header>60000)throw Error('Набор '+(i+1)+': строка заголовка должна быть от 1 до 60000.');
    return {col:columns[0],countCol:columns[1],amountCol:columns[2],headerRow:header-1};
  });
}
// Explicit ordinary-period evidence: only labelled first-block headers; never filenames.
function ordinaryDateToken(value,type){
  let date=null;
  if(value instanceof Date&&Number.isFinite(value.getTime()))date=value.toISOString().slice(0,10);
  else if(typeof value==='string'){
    const text=value.trim();let m;
    if(/^\d{4}-\d{2}-\d{2}$/.test(text))date=text;
    else if((m=/^(\d{1,2})[./](\d{1,2})[./](\d{4})$/.exec(text)))date=m[3]+'-'+m[2].padStart(2,'0')+'-'+m[1].padStart(2,'0');
    else if(type==='month'&&/^\d{4}-\d{2}$/.test(text))date=text+'-01';
  }
  return validReportDate(date)&&date>='1900-01-01'&&(type!=='month'||date.endsWith('-01'))?date:null;
}
function ordinaryDateEvidence(matrix,mappings,type){
  const result={candidates:[],conflict:false,truncated:false};
  const first=mappings?.[0];if(!first)return result;
  const columns=m=>[m.col,m.countCol??m.col+1,m.amountCol??m.col+2];
  const firstColumns=columns(first),begin=Math.min(...firstColumns);
  const end=Math.max(...firstColumns)+1;
  const otherRanges=mappings.slice(1).map(columns).map(cols=>[Math.min(...cols),Math.max(...cols)]);
  const lastRow=Math.min(first.headerRow,63),lastCol=Math.min(end,begin+64);
  result.truncated=first.headerRow>63||end>begin+64;
  const allowed=new Set();
  for(let col=begin;col<lastCol;col++)if(firstColumns.includes(col)||!otherRanges.some(([lo,hi])=>col>=lo&&col<=hi))allowed.add(col);
  const add=(raw,label,row,col,dateCol)=>{
    if(matrix['!dateCells']?.has(row+':'+dateCol)){
      if(typeof raw==='number'){
        const date1904=!!matrix['!date1904'];if(!date1904&&Math.floor(raw)===60)return;
        const parts=dailyDateParts(raw,date1904,true);if(!parts)return;
        raw=String(parts.year)+'-'+String(parts.month).padStart(2,'0')+'-'+String(parts.day).padStart(2,'0');
      }else if(typeof raw==='string')raw=typedExcelDate(raw);
    }
    const date=ordinaryDateToken(raw,type);if(!date)return;
    if(result.candidates.length===16){result.truncated=true;return;}
    result.candidates.push({date,labelCell:excelCellRef(col,row+1),dateCell:excelCellRef(dateCol,row+1),label:label.slice(0,160)});
  };
  const kinds={недели:'week',месяца:'month',дня:'day'};
  for(let r=0;r<=lastRow;r++)for(const c of allowed){
    const value=matrix[r]?.[c];if(typeof value!=='string')continue;
    if(value.length>4096){result.truncated=true;continue;}
    const text=value.trim();
    const label=/^(?:дата\s+)?начал[оа]\s+(?:(?:отч[её]тного|первого|первой)\s+)?(периода|недели|месяца|дня)(?:\s*[:=—-]\s*(.*))?$/iu.exec(text);
    if(label){
      if(kinds[label[1].toLocaleLowerCase('ru-RU')]&&kinds[label[1].toLocaleLowerCase('ru-RU')]!==type)continue;
      const inline=label[2]?.trim();
      if(inline)add(inline,text,r,c,c);
      else if(allowed.has(c+1))add(matrix[r]?.[c+1],text,r,c,c+1);
      continue;
    }
    const range=/^(?:(?:отч[её]тный\s+)?период)\s*(?:[:=—-]\s*)?с\s+(\d{4}-\d{2}-\d{2}|\d{2}[./]\d{2}[./]\d{4})\s+по\s+(\d{4}-\d{2}-\d{2}|\d{2}[./]\d{2}[./]\d{4})$/iu.exec(text);
    if(range){
      const date=ordinaryDateToken(range[1],type),endDate=ordinaryDateToken(range[2],'day');
      if(date&&endDate===periodEnd(date,type))add(date,text,r,c,c);
    }
  }
  result.conflict=new Set(result.candidates.map(x=>x.date)).size>1;
  return result;
}
function currentOrdinaryDateEvidence(){
  if(!state.workbook||$('importFormat').value==='daily-wide')return {candidates:[],conflict:false,truncated:false};
  return ordinaryDateEvidence(state.workbook.Sheets[$('sheetSelect').value]||[],importBlockMappings(),$('importType').value);
}
function ordinaryChosenDate(){
  const type=$('importType').value,first=$('importPeriodDates').querySelector('[data-import-date="0"]');
  const raw=first?.dataset.manual==='1'?first.value:$(type==='month'?'importMonth':'importWeek').value;
  return type==='month'&&raw?raw+'-01':raw;
}
function ordinaryDateNeedsConfirmation(evidence,date){
  return evidence.conflict||evidence.truncated||evidence.candidates.some(x=>x.date!==date);
}
function ordinaryDateConfirmationKey(evidence,date){
  return JSON.stringify([state.fileName,$('sheetSelect').value,$('importType').value,importBlockMappings(),date,evidence]);
}
function renderOrdinaryDateEvidence(){
  const root=$('importDateEvidence');root.replaceChildren();
  if(!state.workbook||$('importFormat').value==='daily-wide')return;
  let evidence;try{evidence=currentOrdinaryDateEvidence();}catch{return;}
  if(evidence.conflict)root.append(elem('p','В Excel найдены противоречивые даты начала. Выберите дату явно и подтвердите её перед проверкой.','warn small'));
  if(evidence.truncated)root.append(elem('p','Проверена только ограниченная область заголовка первого набора. Дату нужно подтвердить вручную.','warn small'));
  if(!evidence.candidates.length){root.append(elem('p','Достоверная дата начала в заголовке первого набора не найдена. Укажите её по исходному Excel.'));return;}
  for(const candidate of evidence.candidates){
    const line=elem('p','Найдена дата начала '+displayDay(candidate.date)+': лист «'+$('sheetSelect').value+'», '+candidate.dateCell+'; подпись '+candidate.labelCell+' «'+candidate.label+'». ');
    const button=elem('button','Выбрать '+displayDay(candidate.date),'button secondary');button.type='button';
    button.addEventListener('click',async()=>{
      const previous=ordinaryChosenDate(),book=state.workbook,binding=ordinaryDateConfirmationKey(evidence,previous);
      if((evidence.conflict||evidence.truncated||validReportDate(previous)&&previous!==candidate.date)&&!await confirm('Выбрать начало '+displayDay(candidate.date)+' из '+candidate.dateCell+'? Проверьте другие даты и ранее указанный период.'))return;
      if(state.workbook!==book||ordinaryDateConfirmationKey(currentOrdinaryDateEvidence(),ordinaryChosenDate())!==binding){notice('Файл или настройки изменились. Повторите выбор даты.',true);return;}
      const type=$('importType').value,value=type==='month'?candidate.date.slice(0,7):candidate.date;
      $(type==='month'?'importMonth':'importWeek').value=value;
      const first=$('importPeriodDates').querySelector('[data-import-date="0"]');if(first?.dataset.manual==='1')first.value=value;
      state.pending=[];$('saveImport').disabled=true;renderImportDateFields();
      state.importDateConfirmation=ordinaryDateConfirmationKey(currentOrdinaryDateEvidence(),ordinaryChosenDate());
    });
    line.append(button);root.append(line);
  }
}
async function confirmOrdinaryDateEvidence(){
  if($('importFormat').value==='daily-wide')return true;
  importStart();
  const evidence=currentOrdinaryDateEvidence(),date=ordinaryChosenDate(),key=ordinaryDateConfirmationKey(evidence,date),book=state.workbook;
  if(!ordinaryDateNeedsConfirmation(evidence,date)||state.importDateConfirmation===key)return true;
  if(!await confirm('Начало '+displayDay(date)+' не согласуется однозначно с заголовком Excel. Найденные даты: '+(evidence.candidates.map(x=>displayDay(x.date)+' ('+x.dateCell+')').join(', ')||'не определены')+'. Подтвердить выбранную дату?'))return false;
  if(state.workbook!==book||ordinaryDateConfirmationKey(currentOrdinaryDateEvidence(),ordinaryChosenDate())!==key){notice('Файл или настройки изменились. Повторите проверку даты.',true);return false;}
  state.importDateConfirmation=key;return true;
}
function importBlockMappings(){
  if(!state.workbook)return [];
  const sheet=state.workbook.Sheets[$('sheetSelect').value];
  if(!sheet)return [];
  return $('importMappingMode').value==='manual'?manualImportMappings():readTripleColumns(sheet);
}
function renderImportDateFields(){
  renderOrdinaryDateEvidence();
  const root=$('importPeriodDates');
  if($('importFormat')?.value==='daily-wide'){root.replaceChildren();return;}
  const previous=[...root.querySelectorAll('[data-import-date]')].map(el=>({value:el.value,manual:el.dataset.manual==='1'}));
  root.replaceChildren();
  if(!state.workbook){root.append(elem('p','Выберите Excel-файл для настройки дат.','muted small'));return;}
  let blocks;
  try{blocks=importBlockMappings();}catch(err){root.append(elem('p',err.message,'warn small'));return;}
  if(!blocks.length){root.append(elem('p','Наборы столбцов не найдены. Включите ручное распознавание.','warn small'));return;}
  const type=$('importType').value,isMonth=type==='month';
  const rawStart=isMonth?$('importMonth').value:$('importWeek').value;
  const first=isMonth?(/^\d{4}-\d{2}$/.test(rawStart)?rawStart+'-01':null):validReportDate(rawStart)?rawStart:null;
  for(let i=0;i<blocks.length;i++){
    const block=blocks[i],label=elem('label','Набор '+(i+1)+' · '+excelColumnName(block.col)+' / '+excelColumnName(block.countCol??block.col+1)+' / '+excelColumnName(block.amountCol??block.col+2));
    const input=elem('input');input.type=isMonth?'month':'date';input.dataset.importDate=String(i);
    const prior=previous[i],defaultDate=first?shiftPeriod(type,first,i):'';
    input.value=prior?.manual?prior.value:(defaultDate?(isMonth?defaultDate.slice(0,7):defaultDate):'');
    input.dataset.manual=prior?.manual?'1':'0';
    input.addEventListener('change',()=>{input.dataset.manual='1';state.pending=[];$('saveImport').disabled=true;});
    label.append(input);root.append(label);
  }
}
function enableManualImport(){
  const manual=$('importMappingMode').value==='manual';
  $('importManualWrap').hidden=!manual;
  if(manual&&!$('importColumnMappings').children.length){
    const sheet=state.workbook?.Sheets[$('sheetSelect').value];
    const auto=sheet?readTripleColumns(sheet):[];
    for(const mapping of auto.slice(0,12))addImportMapping(mapping);
    if(!auto.length)addImportMapping();
  }
  $('importPeriodDates').replaceChildren();
  renderImportDateFields();
  state.pending=[];$('saveImport').disabled=true;
}

function importStart() {
  if($('importType').value==='month') {
    const month=$('importMonth').value;
    if(!/^\d{4}-\d{2}$/.test(month)) throw Error('Укажите первый месяц для импорта');
    return month+'-01';
  }
  const date=$('importWeek').value;
  if(!validReportDate(date))throw Error($('importType').value==='day'?'Укажите дату первого дневного отчёта':'Укажите дату начала первой недели');
  return date;
}
function dailyStableKey(value){
  const ordered=input=>Array.isArray(input)?input.map(ordered):input&&typeof input==='object'?Object.fromEntries(Object.keys(input).sort().filter(key=>input[key]!==null&&input[key]!==undefined).map(key=>[key,ordered(key==='sheets'&&Array.isArray(input[key])?input[key].slice().sort():input[key])])):input;
  return JSON.stringify(ordered(value));
}
function importRuleKey(rule){return rule?.format==='daily-wide'?dailyStableKey(rule):JSON.stringify(rule);}
function folderImportMetadata(type,date,index,sheet,manual){
  const source=state.folderImport,rule=source?.rule;
  if(rule?.format==='daily-wide'){
    const options=dailyImportOptions();
    if(JSON.stringify(options.sheets.slice().sort())!==JSON.stringify((rule.sheets?.length?rule.sheets:findDailySheets(state.workbook)).slice().sort())||
      (options.year??null)!==(rule.year??null)||dailyStableKey(options.mappings||{})!==dailyStableKey(rule.mappings||{}))return {};
    return {desktopSource:source.name,desktopFolder:source.folder,desktopSignature:source.signature,desktopHash:source.sha256,desktopRule:importRuleKey(rule)};
  }
  if(!rule||manual||type!==rule.type||sheet!==source.sheet||
    date!==shiftPeriod(rule.type,rule.start,index)||(rule.sheet&&rule.sheet!==sheet))return {};
  return {desktopSource:source.name,desktopFolder:source.folder,desktopSignature:source.signature,
    desktopHash:source.sha256,desktopRule:importRuleKey(rule)};
}
async function checkFolderImport(){
  const source=state.folderImport;if(!source)return;
  const listing=await window.desktopAPI.list();
  if(listing.folder!==source.folder||importRuleKey(listing.rules[source.name])!==importRuleKey(source.rule)||
    !await window.desktopAPI.checkExcel(source.name,source.signature))
    throw Error('Файл, папка или правило импорта изменились. Откройте новую проверку из «Папка Excel».');
}
function renderDailyImportOptions(options={}){
  const root=$('dailySheetChoices');if(!root||!state.workbook)return;
  const candidates=findDailySheets(state.workbook),selected=options.sheets?.length?options.sheets:candidates.length?candidates:state.workbook.SheetNames;
  root.replaceChildren();
  for(const name of state.workbook.SheetNames){
    const card=elem('div',null,'daily-sheet-option');
    const label=elem('label',null,'checkline'),check=elem('input');check.type='checkbox';check.dataset.dailySheet=name;check.checked=selected.includes(name);label.append(check,document.createTextNode(name));card.append(label);
    const details=elem('details',null,'quick-help');details.append(elem('summary','Ручная настройка листа'));
    const map=options.mappings?.[name],enabledLabel=elem('label',null,'checkline'),enabled=elem('input');enabled.type='checkbox';enabled.dataset.dailyManual=name;enabled.checked=!!map;enabledLabel.append(enabled,document.createTextNode('Указать столбцы и строку заголовков'));details.append(enabledLabel);
    const fields=elem('div',null,'import-date-grid');
    for(const [key,text,def] of [['workCol','Столбец работ','A'],['headerRow','Строка «Количество / Сумма»',''],['firstDayCol','Первый дневной столбец количества','B'],['totalCountCol','Итоговое количество (столбец)',''],['totalAmountCol','Итоговая сумма (столбец)','']]){
      const l=elem('label',text),input=elem('input');input.type=key==='headerRow'?'number':'text';input.dataset.dailyField=key;input.dataset.dailySheetName=name;
      input.value=map?.[key]!==undefined&&map[key]!==null?(key==='headerRow'?map[key]+1:excelColumnName(map[key])):def;
      if(key==='headerRow'){input.min='1';input.max='60000';}input.disabled=!enabled.checked;l.append(input);fields.append(l);
    }
    enabled.addEventListener('change',()=>fields.querySelectorAll('input').forEach(input=>input.disabled=!enabled.checked));
    details.append(fields);card.append(details);root.append(card);
  }
  root.onchange=()=>{state.pending=[];$('saveImport').disabled=true;};
}
function configureDailyImport(options={}){
  $('importFormat').value='daily-wide';
  $('dailyYear').value=options.year??'';
  renderDailyImportOptions(options);syncImportFormat();
}
function dailyImportOptions(){
  const sheets=[...$('dailySheetChoices').querySelectorAll('[data-daily-sheet]:checked')].map(input=>input.dataset.dailySheet);
  if(!sheets.length)throw Error('Выберите хотя бы один лист с дневными данными.');
  const rawYear=$('dailyYear').value,year=rawYear?Number(rawYear):undefined;
  if(rawYear&&(!Number.isInteger(year)||year<1900||year>9999))throw Error('Укажите корректный год (1900–9999).');
  const mappings=Object.create(null);
  for(const enabled of $('dailySheetChoices').querySelectorAll('[data-daily-manual]:checked')){
    const name=enabled.dataset.dailyManual;if(!sheets.includes(name))continue;
    const map={};
    for(const input of enabled.closest('.daily-sheet-option').querySelectorAll('[data-daily-field]')){
      const key=input.dataset.dailyField,text=input.value.trim();
      if(!text&&key.startsWith('total'))continue;
      const value=key==='headerRow'?Number(text)-1:excelColumnIndex(text);
      if(value===null||!Number.isInteger(value)||value<0||(key==='headerRow'?value>=60000:value>=2048))throw Error('Лист «'+name+'»: проверьте '+input.closest('label').textContent+'.');
      map[key]=value;
    }
    if((map.totalCountCol===undefined)!==(map.totalAmountCol===undefined))throw Error('Лист «'+name+'»: укажите оба итоговых столбца либо оставьте оба пустыми.');
    mappings[name]=map;
  }
  return {year,sheets,mappings,fileName:state.fileName};
}
function syncImportFormat(){
  const wide=$('importFormat').value==='daily-wide';
  $('dailyWideOptions').hidden=!wide;
  $('ordinaryImportHint').hidden=wide;
  $('importType').closest('label').hidden=wide;
  $('weekStartLabel').hidden=wide||$('importType').value==='month';
  $('monthStartLabel').hidden=wide||$('importType').value!=='month';
  $('sheetSelect').closest('label').hidden=wide;
  $('importAdvanced').hidden=wide;
  if(wide)$('importType').value='day';
  state.pending=[];$('saveImport').disabled=true;
  if(wide&&!$('dailySheetChoices').children.length)renderDailyImportOptions();
  renderImportDateFields();
}

function buildPending() {
  if(!state.workbook)throw Error('Сначала выберите файл');
  if($('importFormat').value==='daily-wide'){
    const result=parseDailyWorkbook(state.workbook,dailyImportOptions());state.dailyImportSummary=result.sheets;
    return result.reports.map((report,index)=>({...report,...folderImportMetadata('day',report.start,index,report.sheetName,false)}));
  }
  const type=$('importType').value,start=importStart(),sheetName=$('sheetSelect').value;
  const manual=$('importMappingMode').value==='manual';
  const sheets=parseSheet(state.workbook.Sheets[sheetName],manual?manualImportMappings():null);
  const dates=[...$('importPeriodDates').querySelectorAll('[data-import-date]')];
  if(dates.length!==sheets.length)renderImportDateFields();
  const inputs=[...$('importPeriodDates').querySelectorAll('[data-import-date]')];
  const seen=new Set();
  return sheets.map((x,i)=>{
    const suggested=shiftPeriod(type,start,i);
    const raw=inputs[i]?.value;
    const date=raw?(type==='month'?raw+'-01':raw):suggested;
    if(!validReportDate(date))throw Error('Набор '+(i+1)+': укажите корректную дату периода.');
    const end=periodEnd(date,type);
    if(!end)throw Error('Набор '+(i+1)+': конец периода выходит за пределы календаря.');
    for(const previous of seen){
      const [a,b]=previous.split('|');
      if(a<=end&&b>=date)throw Error('Даты наборов пересекаются. Проверьте период '+(i+1)+'.');
    }
    seen.add(date+'|'+end);
    return {id:uuid(),type,start:date,end,fileName:state.fileName,
      ...folderImportMetadata(type,date,i,sheetName,manual),
      sheetName,sourceBlock:x.index,sourceCol:x.col,sourceCountCol:x.countCol,sourceAmountCol:x.amountCol,rows:x.rows,warnings:x.warnings,issues:x.issues,totals:x.totals,
      count:x.count,amount:x.amount,hasMismatch:x.hasMismatch,organizations:x.organizations,importedAt:new Date().toISOString()};
  });
}
function renderPreview(pending) {
  const root=$('importPreview');root.replaceChildren();
  root.append(elem('strong','Найдено отчётных периодов: '+pending.length));
  if(state.dailyImportSummary?.length){
    for(const sheet of state.dailyImportSummary)root.append(elem('p','Лист «'+sheet.name+'»: '+sheet.days+' '+ruPlural(sheet.days,'день','дня','дней')+' из '+sheet.columns+' дневных пар; '+sheet.coverage.start+' — '+sheet.coverage.end+'.','muted small'));
  }
  const visible=pending.slice(0,31);
  if(pending.length>visible.length)root.append(elem('p','Показаны первые '+visible.length+' из '+pending.length+' дней. Все замечания доступны в контроле качества ниже.','muted small'));
  const grid=elem('div',null,'import-preview-grid');
  visible.forEach(r=>{
    const card=elem('div',null,'import-preview-card');
    card.append(elem('strong','Период '+r.sourceBlock+' — '+displayPeriod(r)));
    card.append(elem('div',r.rows.length+' строк работ, '+r.organizations.join(', ')));
    card.append(elem('small','Столбцы: '+excelColumnName(r.sourceCol)+' / '+
      excelColumnName(r.sourceCountCol??r.sourceCol+1)+' / '+excelColumnName(r.sourceAmountCol??r.sourceCol+2)));
    card.append(elem('small','Количество: '+fmtNumber(r.count,'count')+' · Сумма: '+fmtNumber(r.amount,'amount')));
    r.warnings.slice(0,8).forEach(w=>card.append(elem('p',w,'warn small')));
    if(r.warnings.length>8)card.append(elem('p','Ещё замечаний: '+(r.warnings.length-8)+'. Полный список — в контроле качества.','warn small'));
    grid.append(card);
  });
  root.append(grid);
  const catalogPreview=state.catalogPreview.filter(entry=>!($('importFormat').value==='daily-wide'?dailyImportOptions().sheets:[$('sheetSelect').value]).includes(entry.sheet));
  if(catalogPreview.length)root.append(elem('p','На других листах найдены записи справочника услуг: '+catalogPreview.length+'. Справочник будет сохранён вместе с отчётами.','muted small'));
  root.append(elem('p','Проверьте дату первого периода и предупреждения. Совпадающие периоды не будут дублироваться.','muted small'));
}
/* Справочник со второго и последующих листов: форматы
   «подразделение / услуга» построчно, блоки по вертикали, параллельные колонки. */
function parseCatalogSheet(sheet, sheetName='') {
  const matrix=window.XLSX.utils.sheet_to_json(sheet,{header:1,raw:true,defval:null,blankrows:true});
  if(readTripleColumns(matrix).length)return [];
  const cleanName=value=>typeof value==='string'?value.trim():'';
  const recognizeOrg=value=>orgName(cleanName(value).replace(/[:：]\s*$/,''));
  const workOK=value=>{
    if(typeof value!=='string')return false;
    const v=value.trim();
    const header=normalized(v);
    return v.length>=3 && v.length<=240 &&
      !/^(?:итого|всего)(?:\s|$)/i.test(header) &&
      !/^(?:подразделение|организация|работа|услуга|услуги|список услуг|наименование|наименование работы|наименование услуг|название услуги|количество|на сумму|код|артикул|№|номер)$/i.test(header) &&
      !/^работа\s*,?\s*№\s*по\s*каталогу/i.test(v);
  };
  const output=[],seen=new Set();
  const add=(organization,work)=>{
    if(!organization||!workOK(work))return;
    work=work.trim();
    const key=normalized(organization)+'\u0000'+normalized(work);
    if(!seen.has(key)){seen.add(key);output.push({organization,work});}
  };
  const headers=/(?:^|\s)(?:подразделени[ея]|организаци[яи]|отдел)(?:\s|$)/i;
  const jobs=/^(?:услуг[аии]|работа|вид работ|наименование|название услуги|наименование услуг)(?:\s|$)/i;
  // 1) Табличная структура, одна услуга в строке.
  for(let ri=0;ri<Math.min(16,matrix.length);ri++){
    const row=matrix[ri]||[];
    const orgCol=row.findIndex(v=>headers.test(cleanName(v)));
    const workCol=row.findIndex(v=>jobs.test(cleanName(v)));
    if(orgCol>=0&&workCol>=0&&orgCol!==workCol){
      let active=null;
      for(let i=ri+1;i<matrix.length;i++){
        const values=matrix[i]||[];
        active=recognizeOrg(values[orgCol])||active;
        add(active,values[workCol]);
      }
      if(output.length)return output;
    }
  }
  // 2) Отдельная колонка на подразделение.
  const maxCols=Math.min(80,Math.max(0,...matrix.slice(0,20).map(row=>(row||[]).length)));
  let bestHeader=null;
  for(let ri=0;ri<Math.min(20,matrix.length);ri++){
    const hits=[];
    for(let c=0;c<maxCols;c++){
      const org=recognizeOrg((matrix[ri]||[])[c]);
      if(org)hits.push({c,org});
    }
    if(hits.length>=2&&(!bestHeader||hits.length>bestHeader.hits.length))bestHeader={ri,hits};
  }
  if(bestHeader){
    const active=new Map(bestHeader.hits.map(x=>[x.c,x.org]));
    for(let i=bestHeader.ri+1;i<matrix.length;i++){
      const row=matrix[i]||[];
      for(const col of bestHeader.hits){
        const candidate=row[col.c];
        const newOrg=recognizeOrg(candidate);
        if(newOrg){active.set(col.c,newOrg);continue;}
        add(active.get(col.c),candidate);
      }
    }
    if(output.length)return output;
  }
  // 3) Последовательные вертикальные блоки подразделений.
  const candidates=[];
  for(let col=0;col<maxCols;col++){
    const found=[];let active=null,heads=0;
    for(const row of matrix){
      const value=(row||[])[col],org=recognizeOrg(value);
      if(org){active=org;heads++;continue;}
      if(active&&workOK(value))found.push({organization:active,work:value.trim()});
    }
    if(heads>=1&&found.length>=2)candidates.push({heads,found});
  }
  if(candidates.length){
    candidates.sort((a,b)=>b.heads-a.heads||b.found.length-a.found.length);
    candidates[0].found.forEach(x=>add(x.organization,x.work));
    if(output.length)return output;
  }
  // 4) Отдельный лист назван по подразделению, внутри — один столбец услуг.
  const sheetOrg=recognizeOrg(sheetName);
  if(sheetOrg){
    const colValues=[];
    for(let c=0;c<maxCols;c++){
      const vals=matrix.flatMap(row=>{const v=(row||[])[c];return workOK(v)?[v]:[]});
      if(vals.length>colValues.length)colValues.splice(0,colValues.length,...vals);
    }
    colValues.forEach(work=>add(sheetOrg,work));
  }
  return output;
}
function detectCatalogWorkbook(workbook) {
  const output=[],seen=new Set();
  workbook.SheetNames.forEach(name=>{
    if(dailyHeaderInfo(workbook.Sheets[name]))return;
    const entries=parseCatalogSheet(workbook.Sheets[name],name);
    entries.forEach(x=>{
      const key=normalized(x.organization)+'\u0000'+normalized(x.work);
      if(!seen.has(key)){seen.add(key);output.push({...x,sheet:name});}
    });
  });
  return output;
}
function catalogWithEntries(before,entries){
  const keys=new Set(before.map(x=>normalized(x.organization)+'\u0000'+normalized(x.work)));
  const merged=before.slice();
  for(const entry of entries){
    const key=normalized(entry.organization)+'\u0000'+normalized(entry.work);
    if(!keys.has(key)){keys.add(key);merged.push({organization:entry.organization,work:entry.work});}
  }
  return merged;
}
async function withExcelImport(action){
  if(state.appUpdating)throw Error('Дождитесь завершения обновления программы.');
  state.excelImports=(state.excelImports||0)+1;
  try{return await action();}finally{state.excelImports--;}
}
async function importCatalogFile(file) {
  return withExcelImport(async()=>{
  if(!file)return;
  const workbook=window.XLSX.read(await file.arrayBuffer(),{type:'array'});
  const entries=detectCatalogWorkbook(workbook);
  if(!entries.length)throw Error('Не удалось распознать справочник услуг. Укажите названия подразделений в заголовках и услуги под ними.');
  const before=state.settings.catalog||[],catalog=catalogWithEntries(before,entries),added=catalog.length-before.length;
  await saveSettings({...state.settings,catalog});renderAll();
  notice('Справочник загружен: '+entries.length+' услуг, новых '+added+'. Создавайте группы вручную в разделе «Группы работ».');
  });
}

function resetWorkbookSelection(){
  state.importDateConfirmation=null;
  if(state.workbook||state.fileName){$('importWeek').value='';$('importMonth').value='';}
  state.folderImport=null;
  state.workbook=null;state.fileName='';state.pending=[];state.catalogPreview=[];
  const select=$('sheetSelect');
  select.replaceChildren(elem('option','Сначала выберите файл'));
  select.disabled=true;
  $('inspectFile').disabled=true;
  $('saveImport').disabled=true;
  $('importPreview').textContent='Выберите файл и проверьте структуру перед сохранением.';
  $('dailySheetChoices').replaceChildren();state.dailyImportSummary=null;
  $('importColumnMappings').replaceChildren();renderImportDateFields();
  $('excelFileStatus').textContent='Выберите файл';
  $('excelFileStatus').title='';
  $('excelFile').title='';
}
async function selectWorkbook(buffer,fileName) {
  state.importDateConfirmation=null;
  if(state.workbook){$('importWeek').value='';$('importMonth').value='';}
  state.folderImport=null;$('saveDailyFolderRule').hidden=true;
  if(!window.XLSX)throw Error('Модуль чтения Excel недоступен');
  const workbook=window.XLSX.read(buffer,{type:'array',cellDates:true});
  state.workbook=workbook;state.fileName=fileName;state.pending=[];state.dailyImportSummary=null;
  $('dailySheetChoices').replaceChildren();
  state.catalogPreview=detectCatalogWorkbook(workbook);
  const select=$('sheetSelect');select.replaceChildren();
  workbook.SheetNames.forEach(name=>{const option=elem('option',name);option.value=name;select.append(option);});
  select.disabled=false;$('inspectFile').disabled=false;$('saveImport').disabled=true;
  $('importMappingMode').value='auto';$('importManualWrap').hidden=true;
  $('importColumnMappings').replaceChildren();
  renderImportDateFields();
  const daily=findDailySheets(workbook);
  $('importFormat').value=daily.length?'daily-wide':'legacy';
  if(daily.length)configureDailyImport({sheets:daily});else syncImportFormat();
  $('importPreview').textContent='Файл загружен. Проверьте настройки и нажмите «Проверить Excel».';
  document.querySelector('[data-view="upload"]').click();
}
async function inspectImport() {
  if(!await confirmOrdinaryDateEvidence()){state.pending=[];$('saveImport').disabled=true;return false;}
  const pending=buildPending();state.pending=pending;$('saveDailyFolderRule').hidden=!state.folderImport||$('importFormat').value!=='daily-wide';renderPreview(pending);$('qualitySource').value='pending';renderQuality();
  $('saveImport').disabled=!pending.length||pending.some(x=>!x.rows.length&&!x.explicitZero);
}
// browser-only begin import
async function saveImport() {
  return withExcelImport(async()=>{
  if(await inspectImport()===false)return;
  const pending=state.pending;
  if(!pending.length)return;
  if(pending.some(x=>!x.rows.length&&!x.explicitZero))throw Error('Пустые отчёты без подтверждённых нулей не сохраняются.');
  const replacing=$('replaceExisting').checked;
  const source=state.folderImport,sameSource=report=>source&&report.desktopSource===source.name&&(!report.desktopFolder||report.desktopFolder===source.folder),wholeSource=source&&pending.every(sameSource);
  if(wholeSource&&!replacing&&state.reports.some(sameSource))throw Error('Для атомарного обновления файла включите замену сохранённых периодов.');
  const next=wholeSource&&replacing?state.reports.filter(report=>!sameSource(report)):state.reports.slice();
  const conflicts=[];
  for(const item of pending) {
    const indexes=next.map((x,i)=>(x.type===item.type && x.start===item.start)?i:-1).filter(x=>x>=0);
    if(indexes.length && !replacing)conflicts.push(displayPeriod(item));
    else if(indexes.length)for(const index of indexes.reverse())next.splice(index,1);
    next.push(item);
  }
  if(conflicts.length)throw Error('Эти периоды уже загружены: '+conflicts.join('; ')+'. Чтобы заменить их, установите флажок замены.');
  let overlaps=0;
  pending.forEach(item=>{overlaps+=state.reports.filter(x=>x.type!==item.type && x.start<=item.end && x.end>=item.start).length;});
  if(pending.some(x=>x.warnings.length||x.issues?.length||x.hasMismatch) && !await confirm('Обнаружены неполные строки или расхождения с итогами Excel. Сохранение таких отчётов может исказить аналитику. Сначала проверьте предупреждения в предпросмотре. Сохранить с ошибками?'))return;
  if(overlaps && !await confirm('У новых отчётов есть пересечения с отчётами другого типа периода. Дневные, недельные и месячные отчёты в аналитике учитываются раздельно. Сохранить?'))return;
  await checkFolderImport();
  const oldCatalog=state.settings.catalog||[];
  const catalog=catalogWithEntries(oldCatalog,state.catalogPreview.filter(entry=>!($('importFormat').value==='daily-wide'?dailyImportOptions().sheets:[$('sheetSelect').value]).includes(entry.sheet)));
  const catalogAdded=catalog.length-oldCatalog.length;
  if(catalogAdded)await storeAllData(next,{...state.settings,catalog});
  else await storeReports(next);
  state.folderImport=null;
  state.selectionInitialized=false;$('qualitySource').value='saved';renderAll();
  notice('Сохранено периодов: '+pending.length+'. Добавлено услуг в справочник: '+catalogAdded+
    (window.desktopAPI?'. Данные сохранены на диске компьютера.':'. Данные находятся только в этом браузере.'));
  });
}
// browser-only end import
function currentTypeReports() {
  return state.reports.filter(r=>r.type===$('periodType').value).slice().sort((a,b)=>a.start.localeCompare(b.start));
}
function selectFill(id,items,desired,fallback) {
  const node=$(id);node.replaceChildren();
  items.forEach(x=>{const opt=elem('option',x.label);opt.value=x.value;node.append(opt);});
  if(!items.length){const opt=elem('option','Нет отчётов');opt.value='';node.append(opt);}
  node.value=items.some(x=>x.value===desired)?desired:(fallback||items[0]?.value||'');
}
function syncPeriods() {
  const periods=currentTypeReports(),opts=periods.map(r=>({value:r.start,label:displayPeriod(r)}));
  const prev={base:$('basePeriod').value,current:$('currentPeriod').value,from:$('rangeStart').value,to:$('rangeEnd').value,overview:$('overviewPeriod').value};
  selectFill('basePeriod',opts,prev.base,opts.length>1?opts[opts.length-2].value:opts.at(-1)?.value);
  selectFill('currentPeriod',opts,prev.current,opts.at(-1)?.value);
  const split=Math.max(1,Math.floor(opts.length/2));
  for(const [id,fallback] of [['baseRangeStart',opts[0]?.value],['baseRangeEnd',opts[split-1]?.value],['currentRangeStart',opts[split]?.value||opts.at(-1)?.value],['currentRangeEnd',opts.at(-1)?.value]])
    selectFill(id,opts,$(id).value,fallback);
  selectFill('rangeStart',opts,prev.from,opts[0]?.value);
  selectFill('rangeEnd',opts,prev.to,opts.at(-1)?.value);
  selectFill('overviewPeriod',opts,prev.overview,opts.at(-1)?.value);
  if($('overviewMode').value==='single'&&opts.length){
    $('rangeStart').value=$('overviewPeriod').value;
    $('rangeEnd').value=$('overviewPeriod').value;
  }
  toggleOverviewDates();
  selectFill('comparisonPeriod',opts,$('comparisonPeriod').value,opts.at(-1)?.value);
  selectFill('comparisonRangeStart',opts,$('comparisonRangeStart').value,opts[0]?.value);
  selectFill('comparisonRangeEnd',opts,$('comparisonRangeEnd').value,opts.at(-1)?.value);
  selectFill('structureBase',opts,$('structureBase').value,opts.length>1?opts[opts.length-2].value:opts[0]?.value);
  selectFill('structureCurrent',opts,$('structureCurrent').value,opts.at(-1)?.value);
  selectFill('usualPeriod',opts,$('usualPeriod').value,opts.at(-1)?.value);
  selectFill('groupAuditFrom',opts,$('groupAuditFrom').value,$('rangeStart').value);
  selectFill('groupAuditTo',opts,$('groupAuditTo').value,$('rangeEnd').value);
}
function categoryOf(work) {
  const found=state.settings.groups.find(g=>g.works.includes(work));
  return found?found.name:work;
}
function chosenMetrics(){return ['amount','count'].filter(x=>state.selectedMetrics.has(x));}
function rankMetric(){return state.selectedMetrics.has('amount')?'amount':'count';}
function groupDisplayName(name){return '▦ '+name+' (группа)';}
function categoryDisplayName(name){return state.settings.groups.some(group=>group.name===name)?groupDisplayName(name):name;}
function groupingCoverage(){
  const grouped=new Set(state.settings.groups.flatMap(group=>group.works)),all=new Set([...distinctWorks(),...grouped]);
  return {grouped:grouped.size,total:all.size,ungrouped:all.size-grouped.size};
}
function renderMultiFilter(id,items,selected,onChange,{inline=false}={}) {
  const root=$(id),wasOpen=!!root.querySelector('details[open]');root.replaceChildren();
  const menu=inline?root:elem('div',null,'multi-menu');
  let heading,selectedLabel;
  if(!inline){
    const dropdown=elem('details',null,'multi-dropdown');dropdown.open=wasOpen;
    heading=elem('summary');selectedLabel=elem('span',null,'multi-selected-label');heading.append(selectedLabel);
    dropdown.append(heading,menu);root.append(dropdown);
  }
  const update=()=>{
    if(inline)return;
    const labels=items.filter(([key])=>selected.has(key)).map(([,label])=>label);
    selectedLabel.textContent=id==='changesOrganizations'&&labels.length===items.length?'Все подразделения':labels.join(', ');
    heading.title=labels.join(', ');
  };
  items.forEach(([key,label])=>{
    const row=elem('label',null,inline?'multi-choice':'filter-choice'),box=elem('input');box.type='checkbox';box.value=key;box.checked=selected.has(key);
    box.addEventListener('change',()=>{
      if(!box.checked&&selected.size===1){box.checked=true;return;}
      if(box.checked)selected.add(key);else selected.delete(key);
      update();onChange();
    });
    row.append(box,elem('span',label));menu.append(row);
  });
  update();
}
function renderAnalysisFilters() {
  const orgs=state.settings.orgNames;
  if(!state.orgSelectionInitialized){state.selectedOrganizations=new Set(orgs);state.orgSelectionInitialized=true;}
  else {
    state.selectedOrganizations=new Set(orgs.filter(x=>state.selectedOrganizations.has(x)));
    if(!state.selectedOrganizations.size)state.selectedOrganizations.add(orgs[0]);
  }
  renderMultiFilter('orgFilter',orgs.map(x=>[x,x]),state.selectedOrganizations,()=>renderDashboard(false));
  renderMultiFilter('metric',[['amount','Сумма'],['count','Количество']],state.selectedMetrics,()=>renderDashboard(false));
  renderMultiFilter('chartMetrics',[['amount','Сумма'],['count','Количество'],['average',METRIC_CAPTIONS.average]],state.chartMetrics,()=>renderDashboard(false));
}
function summary(report,orgs) {
  const by=new Map();let count=0,amount=0,rows=0;
  if(!report)return {by,count,amount,rows};
  for(const item of report.rows){
    if(!orgs.has(item.organization))continue;
    rows++;count+=item.count;amount=addAmount(amount,item.amount);
    const key=categoryOf(item.work),old=by.get(key)||{count:0,amount:0};
    old.count+=item.count;mergeAmounts(old,item);by.set(key,old);
  }
  return {by,count,amount,rows};
}
function categoryOrder(periods,orgs,metric){
  const map=new Map();
  periods.forEach(r=>summary(r,orgs).by.forEach((v,k)=>map.set(k,(map.get(k)||0)+v[metric])));
  return [...map].sort((a,b)=>Math.abs(b[1])-Math.abs(a[1])).map(x=>x[0]);
}
function setCategories(periods) {
  const available=categoryOrder(periods,new Set(state.settings.orgNames),rankMetric());
  const arr=[...new Set([...available,...state.selectedCategories])];
  if(!state.selectionInitialized && periods.length){
    state.selectedCategories=new Set(available.slice(0,8));state.selectionInitialized=true;
  }
  const root=$('categories'),search=normalized($('categorySearch').value);
  root.replaceChildren();
  const shown=searchNames(arr,search);
  shown.forEach(name=>{
    const row=elem('label',null,'category-row'),box=elem('input');box.type='checkbox';
    box.checked=state.selectedCategories.has(name);
    box.addEventListener('change',()=>{
      if(box.checked)state.selectedCategories.add(name);else state.selectedCategories.delete(name);
      renderDashboard(false);
    });
    row.append(box,elem('span',categoryDisplayName(name)));root.append(row);
  });
  if(!shown.length)root.append(elem('p','Совпадений нет','muted small'));
  $('categoryCount').textContent=state.selectedCategories.size+' из '+arr.length;
}
function svgEl(tag,attrs,text) {
  const node=document.createElementNS('http://www.w3.org/2000/svg',tag);
  Object.entries(attrs||{}).forEach(([k,v])=>node.setAttribute(k,String(v)));
  if(text!==undefined)node.textContent=String(text);
  return node;
}
function reportHasOrganizations(report,orgs) {
  if(!report||!orgs.size)return false;
  const available=new Set(report.organizations||report.rows.map(x=>x.organization));
  return [...orgs].every(x=>available.has(x));
}
function selectedSummary(report,orgs) {
  const result=summary(report,orgs);
  return {...result,...valueTotals(result.by,state.selectedCategories)};
}
const chartRenders=new WeakMap(),chartViewports=new WeakMap();
function chartViewport(plot){
  return plot.clientWidth+':'+(window.matchMedia?.('(max-width:740px)').matches||false);
}
function redrawCharts(root=document,resizeOnly=false){
  for(const plot of root.querySelectorAll('.metric-plot')){
    if(plot.clientWidth>0&&(!resizeOnly||chartViewports.get(plot)!==chartViewport(plot)))chartRenders.get(plot)?.();
  }
}
function drawChartPeriodLabels(svg,periods,xAt,step,y,labels,relative=false){
  const axis=svgEl('g',{'class':'chart-period-labels',fill:'var(--plot-label)','text-anchor':'middle'});
  const captions=periods.map((period,i)=>labels?.[i]||plotPeriodLabel(period));
  const years=relative?[]:periods.map(period=>period.start.slice(0,4));
  const measure=svgEl('g',{visibility:'hidden','aria-hidden':'true'});
  for(const caption of new Set(captions))measure.append(svgEl('text',{'font-size':11},caption));
  for(const year of new Set(years))measure.append(svgEl('text',{'font-size':10},year));
  axis.append(measure);
  const fixedAxis=svg.querySelector?.('[data-plot-axis="left"]');
  if(fixedAxis)fixedAxis.before(axis);else svg.append(axis);
  // Center the probes on the same point to get the widest label in one SVG layout read.
  const widest=measure.getBBox?.().width||0;
  axis.replaceChildren();
  const stride=Math.max(1,Math.ceil((widest+8)/step));
  // Start far enough from the fixed left axis to keep the first label readable.
  const first=Math.max(0,Math.min(periods.length-1,Math.ceil((widest/step-1)/2)));
  for(let i=first;i<periods.length;i+=stride){
    const tick=svgEl('g'),x=xAt(i);
    const label=svgEl('text',{x,y,'font-size':11},captions[i]);
    label.append(svgEl('title',{},relative?captions[i]:displayPeriod(periods[i])));
    tick.append(label);
    if(!relative)tick.append(svgEl('text',{x,y:y+17,'font-size':10},years[i]));
    axis.append(tick);
  }
  for(const notice of svg.querySelectorAll('[data-period-notice]')){
    const index=Number(notice.dataset.periodNotice);
    if(index<first||(index-first)%stride!==0)notice.remove();
  }
}
// Записи соседних точек могут относиться к несмежным дням, неделям или месяцам.
// Разрыв нельзя изображать непрерывной линией (отсутствующий период не равен нулю).
function chartTimelineGaps(periods){
  const gaps=[];
  for(let i=1;i<periods.length;i++){
    const previous=periods[i-1],current=periods[i];
    if(!previous?.start||!current?.start||previous.type!==current.type)continue;
    const first=shiftPeriod(previous.type,previous.start,1);
    if(first<current.start)
      gaps.push({nextIndex:i,first,last:shiftPeriod(current.type,current.start,-1)});
  }
  return gaps;
}
// Шкала не должна уходить в отрицательные числа при неотрицательных данных.
// Подбираем шаг 1/2/2,5/5/10 * 10^n, сохраняя настоящие отрицательные значения.
function chartNiceScale(values){
  const finite=values.filter(Number.isFinite);
  const minimum=Math.min(0,...finite),maximum=Math.max(0,...finite);
  if(!finite.length||(minimum===0&&maximum===0))
    return {min:0,max:1,step:.25,ticks:[0,.25,.5,.75,1]};
  const target=(maximum-minimum)/4,unit=10**Math.floor(Math.log10(target));
  const factor=[1,2,2.5,5,10].find(value=>value*unit>=target)||10;
  const step=factor*unit;
  const min=minimum<0?Math.floor(minimum/step)*step:0;
  const max=maximum>0?Math.ceil(maximum/step)*step:0;
  const count=Math.round((max-min)/step);
  return {min,max,step,ticks:Array.from({length:count+1},(_,i)=>Number((min+i*step).toPrecision(12)))};
}
function chartTickLabel(value,step){
  const exponent=Math.floor(Math.log10(step)),base=10**exponent;
  const hasHalf=Math.abs(step/base-2.5)<1e-7;
  const digits=Math.min(9,Math.max(0,-exponent+(hasHalf?1:0)));
  return new Intl.NumberFormat('ru-RU',{maximumFractionDigits:digits}).format(value);
}
function separateCoincidentChartPoints(data,shown,metric){
  const spacing=5;
  let previous=new Map(),inset=0;
  const offsets=data.map(points=>{
    const byValue=new Map(),groups=new Map(),position=new Map();
    for(const name of shown){
      const value=points?.get(name)?.[metric];
      if(!Number.isFinite(value))continue;
      if(!byValue.has(value))byValue.set(value,[]);
      byValue.get(value).push(name);
    }
    for(const names of byValue.values()){
      if(names.length<2)continue;
      const preceding=previous.get(names[0]);
      // When a coincident line ends, keep the remaining lines in their lanes.
      const group=preceding&&names.every(name=>previous.get(name)===preceding)?preceding:
        new Map(names.map((name,i)=>[name,(i-(names.length-1)/2)*spacing]));
      for(const name of names){
        const offset=group.get(name);
        groups.set(name,group);position.set(name,offset);
        inset=Math.max(inset,Math.abs(offset)+spacing/2);
      }
    }
    previous=groups;
    return position;
  });
  return inset?{offsets,inset}:null;
}
// Один период — это сравнение величин, а не динамика: показываем рейтинг.
const defaultHideZeroRankingRows=false;
function averageQuantityReason(count) {
  return count===0?'количество равно нулю':Number.isFinite(count)&&count<0?'отрицательное количество':'';
}
function chartPointNotice(point,shown,metric,options,index) {
  const supplied=options.pointNotice?.(index,shown);
  const notices=typeof supplied==='string'&&supplied.trim()?[supplied]:[];
  if(point&&metric==='average'){
    const unavailable=new Map();
    for(const key of shown){
      const item=point.get(key),reason=averageQuantityReason(item?.count);
      if(!reason||Number.isFinite(item.average))continue;
      if(!unavailable.has(reason))unavailable.set(reason,[]);
      unavailable.get(reason).push(options.label?options.label(key):key);
    }
    for(const [reason,labels] of unavailable)notices.push('Средняя недоступна ('+reason+'): '+labels.join(', ')+'.');
  }
  return notices.join(' ');
}
function renderSinglePeriodRanking(root,period,shown,data,metric,options,seriesColor){
  if(!data){empty(root,'Нет полного отчёта за выбранный период. Отсутствующие данные не считаются нулём.');return;}
  const available=shown.map(name=>{
    const item=data.get(name),value=item?item[metric]:0;
    return {name,label:options.label?options.label(name):name,value};
  }).filter(item=>Number.isFinite(item.value));
  const reason=chartPointNotice(data,shown,metric,options,0);
  if(!available.length){
    empty(root,'Нет доступных значений за выбранный период.'+(reason?' '+reason:''));
    return;
  }
  const hideZero=options.hideZeroRankingRows??defaultHideZeroRankingRows;
  const rows=available.filter(row=>!hideZero||row.value!==0).sort((a,b)=>b.value-a.value||a.label.localeCompare(b.label,'ru'));
  if(!rows.length){
    const missing=reason?' '+reason:available.length<shown.length?' Остальные значения недоступны.':'';
    empty(root,'Нет ненулевых значений за выбранный период. Нулевые строки рейтинга скрыты.'+missing);
    return;
  }
  const actualStart=period.actualStart||period.start;
  const interval=period.end&&period.end!==actualStart?displayDay(actualStart)+' — '+displayDay(period.end):displayDay(actualStart);
  root.append(elem('p','Рейтинг за '+interval+' ('+metricTitle(metric)+'). Для динамики выберите несколько периодов.','muted small'));
  if(reason)root.append(elem('p',reason,'muted small'));
  if(rows.some(row=>row.value<0))
    root.append(elem('p','Длина столбца показывает модуль значения; знак указан рядом с числом.','muted small'));
  const largest=Math.max(0,...rows.map(row=>Math.abs(row.value)));
  const list=elem('div',null,'chart-ranking');list.setAttribute('role','list');
  list.setAttribute('aria-label','Рейтинг за '+interval+' ('+metricTitle(metric)+')');
  const requestedHeight=options.chartHeight?.();
  if(requestedHeight>0){list.style.maxHeight=requestedHeight+'px';list.style.overflowY='auto';}
  rows.forEach(row=>{
    const line=elem('div',null,'chart-ranking-row'),name=elem('span',row.label,'chart-ranking-name');
    name.title=row.label;
    const track=elem('div',null,'chart-ranking-track'),fill=elem('div',null,'chart-ranking-fill');
    fill.style.setProperty('--rank-color',seriesColor(row.name));
    fill.style.setProperty('--rank-share',largest?Math.abs(row.value)/largest*100+'%':'0%');
    track.append(fill);
    const amount=elem('strong',fmtNumber(row.value,metric),'chart-ranking-value');
    line.setAttribute('role','listitem');
    line.dataset.chartTooltip=row.label+' · '+interval+' · '+metricTitle(metric)+': '+fmtNumber(row.value,metric);
    line.setAttribute('aria-label',line.dataset.chartTooltip);line.setAttribute('tabindex','0');
    line.append(name,track,amount);list.append(line);
  });
  root.append(list);
}
function drawChart(periods,orgs,metric,root,options={}) {
  chartViewports.set(root,chartViewport(root));
  chartRenders.set(root,()=>drawChart(periods,orgs,metric,root,options));
  const restoreSeriesFocus=root.contains(document.activeElement)&&document.activeElement?.matches('.chart-series-control select');
  root.replaceChildren();
  const groups=options.categories||[...state.selectedCategories];
  if(!periods.length||!groups.length){empty(root,!periods.length?'Нет отчётов в выбранном диапазоне':'Выберите хотя бы одну работу или группу');return;}
  const limit=options.limit||8,pages=Math.ceil(groups.length/limit);
  const page=Math.max(0,Math.min(pages-1,options.seriesPage||0)),shown=groups.slice(page*limit,(page+1)*limit),bar=(options.chart||state.chart)==='bar';
  if(pages>1){
    const control=elem('label',null,'chart-series-control');
    control.append(elem('span','Отображается '+shown.length+' из '+groups.length+' серий. Видимые серии'));
    const select=elem('select');select.setAttribute('aria-label','Видимые серии графика');
    for(let i=0;i<pages;i++){const option=elem('option',(i*limit+1)+'–'+Math.min((i+1)*limit,groups.length));option.value=String(i);select.append(option);}
    select.value=String(page);select.addEventListener('change',()=>{options.seriesPage=Number(select.value);drawChart(periods,orgs,metric,root,options);root.querySelector('select')?.focus();});
    control.append(select);root.append(control);if(restoreSeriesFocus)select.focus({preventScroll:true});
  }
  const seriesColor=options.seriesStyle?name=>options.seriesStyle(name).color:
    options.seriesType==='organizations'?visibleDepartmentColors(shown):visibleWorkColors(shown);
  const seriesNumbers=!options.seriesStyle&&(options.continuous||options.seriesType==='organizations')&&groups.length>COLORS.length?
    new Map(shown.map((name,i)=>[name,page*limit+i+1])):null;
  const data=options.data||periods.map(p=>reportHasOrganizations(p,orgs)?summary(p,orgs).by:null);
  if(periods.length===1){
    if(!options.relativeAxis){
      renderSinglePeriodRanking(root,periods[0],shown,data[0],metric,options,seriesColor);
      if(groups.length>shown.length)
        root.append(elem('p','Показаны серии '+(page*limit+1)+'–'+(page*limit+shown.length)+'. Все выбранные работы доступны в таблице.','muted small'));
      return;
    }
  }
  const phone=window.matchMedia?.('(max-width:740px)').matches||false;
  const requestedHeight=options.chartHeight?.();
  const left=phone?(metric==='count'?64:94):85,right=phone?14:35,top=25,bottom=80;
  const height=requestedHeight||(phone?310:350);
  const periodWidth=!options.data&&periods.some(p=>!reportHasOrganizations(p,orgs))?150:74;
  const spacing=options.periodSpacing?.(),barWidth=bar?options.barWidth?.():0;
  const fixedWidth=barWidth>0?Math.max(root.clientWidth,left+right+periods.length*Math.max(64,(barWidth+4)*shown.length/.8)):
    spacing>0?left+right+periods.length*Math.max(spacing,bar?shown.length*(phone?14:18):0):0;
  const width=fixedWidth||(phone?Math.max(root.clientWidth||Math.max(240,innerWidth-64),left+right+periods.length*Math.max(periodWidth,bar?shown.length*14:0)):
    Math.max(760,periods.length*Math.max(110,bar?shown.length*18:110)));
  const usableW=width-left-right,usableH=height-top-bottom;
  const overlap=!bar&&options.separateCoincident?separateCoincidentChartPoints(data,shown,metric):null;
  const inset=overlap?.inset??0;
  const svg=svgEl('svg',{viewBox:'0 0 '+width+' '+height,role:'img','aria-label':'Динамика по периодам'});
  svg.style.minWidth=width+'px';
  if(fixedWidth)svg.style.width=width+'px';
  if(requestedHeight>0)svg.style.height=height+'px';
  const hasValue=value=>options.missingWorkAsZero===false?Number.isFinite(value):value!==null;
  const values=shown.flatMap(k=>data.filter(Boolean).flatMap(m=>{const value=(m.get(k)||{})[metric];return hasValue(value)?[value||0]:[];}));
  const scale=chartNiceScale(values),min=scale.min,ymax=scale.max;
  const py=v=>top+usableH-inset-(v-min)/(ymax-min)*(usableH-2*inset);
  for(const val of scale.ticks){
    const y=py(val);
    svg.append(svgEl('line',{x1:left,y1:y,x2:width-right,y2:y,stroke:'var(--grid)'}));
    svg.append(svgEl('text',{x:left-9,y:y+4,'text-anchor':'end',fill:'var(--plot-label)','font-size':11},chartTickLabel(val,scale.step)));
  }
  svg.append(svgEl('line',{x1:left,y1:py(0),x2:width-right,y2:py(0),stroke:'var(--axis)'}));
  const step=usableW/periods.length,px=i=>left+step*(i+.5);
  const barSlot=barWidth>0?barWidth+4:step*.8/shown.length;
  const barCenter=(i,index)=>px(i)+(index-(shown.length-1)/2)*barSlot;
  const breaks=chartTimelineGaps(periods),gapStarts=new Set(breaks.map(gap=>gap.nextIndex));
  const missingRanges=[];
  breaks.forEach(({nextIndex,first,last})=>{
    const hidden=(options.hiddenPeriods||[]).filter(p=>p.start>=first&&p.start<=last);
    const current=periods[nextIndex];
    const missing=chartTimelineGaps([periods[nextIndex-1],...hidden,current]);
    const ranges=missing.map(gap=>displayDay(gap.first)+' — '+displayDay(periodEnd(gap.last,current.type)));
    missingRanges.push(...ranges);
    const x=(px(nextIndex-1)+px(nextIndex))/2;
    const label=missing.length?'Пропуск':hidden.length===1?'Скрыт ноль':'Скрыты нули';
    const notice=svgEl('text',{x,y:top+15,'text-anchor':'middle',fill:'var(--warning)','font-size':11},label);
    const details=[];
    if(ranges.length)details.push('Нет данных за '+ranges.join('; ')+'.');
    if(hidden.length)details.push('Скрыты подтверждённые нулевые периоды: '+hidden.map(p=>displayPeriod(p)).join(', ')+'.');
    notice.append(svgEl('title',{},details.join(' ')+(bar?'':' Линия разорвана.')));
    svg.append(notice);
  });
  const pointNotices=[];
  periods.forEach((p,i)=>{
    const customNotice=chartPointNotice(data[i],shown,metric,options,i);
    if(!data[i]||customNotice){
      const present=new Set(p.organizations||p.rows?.map(row=>row.organization)||[]);
      const available=[...orgs].filter(org=>present.has(org)).length;
      const message=customNotice||(available?'Неполные данные: '+available+' из '+orgs.size+' подразделений':'Нет отчёта');
      pointNotices[i]=message;
      const note=svgEl('text',{x:px(i),y:top+20,'text-anchor':'middle',fill:'var(--warning)','font-size':10});
      if(!customNotice&&available){note.append(svgEl('tspan',{x:px(i)},'Неполные данные: '),svgEl('tspan',{x:px(i),dy:13},available+' из '+orgs.size+' подразделений'));}
      else note.textContent=data[i]&&message.length>25?'Есть недоступные значения':message;
      if(customNotice&&data[i]){
        note.dataset.chartTooltip=message;note.setAttribute('tabindex','0');note.setAttribute('aria-label',message);note.setAttribute('aria-describedby','chartTooltip');
      }
      note.append(svgEl('title',{},customNotice||message+'. Общий итог не построен: нужны отчёты всех выбранных подразделений.'));svg.append(note);
    }
  });
  const periodCursor=options.continuous&&typeof window.unifiedPeriodCursor==='function';
  const compactLine=!bar&&periodCursor&&options.compactLine!==false;
  // Large continuous charts can share one path per series and one focus marker.
  const compactBars=bar&&periodCursor&&periods.length*shown.length>1000;
  const cursorPoints=compactLine||compactBars?[]:null;
  const periodLabels=periods.map(displayPeriod);
  const coincidentTooltips=bar||compactLine?null:periods.map((_,i)=>{
    const points=data[i];
    if(!points)return null;
    const byValue=new Map();
    for(const name of shown){
      const point=points.get(name),value=point?point[metric]:0;
      if(value===null||value===undefined||Number.isNaN(value))continue;
      if(!byValue.has(value))byValue.set(value,[]);
      byValue.get(value).push(options.label?options.label(name):name);
    }
    for(const [value,labels] of byValue)
      byValue.set(value,labels.join(', ')+' · '+periodLabels[i]+': '+fmtNumber(value,metric));
    return byValue;
  });
  const numberMarks=[];
  shown.forEach((name,index)=>{
    let segment=[],number=seriesNumbers?.get(name);
    const subpaths=[];
    const role=options.seriesStyle?.(name).role;
    const attrs=role?{'data-period-role':role,'stroke-dasharray':role==='before'?'6 4':'none'}:{};
    const markPeriod=(x,y)=>{
      if(role==='before')svg.append(svgEl('rect',{x:x-3,y:y-3,width:6,height:6,fill:'var(--surface)',stroke:seriesColor(name),transform:'rotate(45 '+x+' '+y+')','data-period-point':role}));
      else svg.append(svgEl('circle',{cx:x,cy:y,r:3,fill:seriesColor(name),'data-period-point':role}));
    };
    const flush=()=>{
      if(role&&segment.length===1)markPeriod(...segment[0]);
      else if(compactLine&&segment.length)subpaths.push('M'+segment.join(' ')+(segment.length===1?'h0':''));
      else if(segment.length>1)svg.append(svgEl('polyline',{points:segment.map(p=>p.join(',')).join(' '),fill:'none',stroke:seriesColor(name),'stroke-width':2.5,'class':'chart-series',...attrs}));
      segment=[];
    };
    periods.forEach((_,i)=>{
      if(gapStarts.has(i))flush();
      if(!data[i]){flush();return;}
      const raw=(data[i].get(name)||{})[metric];if(!hasValue(raw)){flush();return;}const value=raw||0;
      const y=py(value)+(overlap?.offsets[i].get(name)??0);
      let mark;
      if(bar){
        const w=barWidth||Math.max(1,barSlot-2);
        const rect={x:barCenter(i,index)-w/2,y:Math.min(y,py(0)),width:w,height:Math.max(1,Math.abs(y-py(0)))};
        if(compactBars){
          subpaths.push(`M${rect.x} ${rect.y}h${rect.width}v${rect.height}h${-rect.width}Z`);
          cursorPoints.push({index:i,name,value,...rect});
        }else mark=svgEl('rect',{...rect,fill:seriesColor(name)});
      }else{
        const x=px(i);
        const partial=options.partialPoint?.(i,name);
        if(partial&&role){flush();markPeriod(x,y);}
        else segment.push([x,y]);
        if(compactLine)cursorPoints.push({index:i,x,y,name,value});
        else mark=svgEl('circle',{cx:x,cy:y,r:4,fill:seriesColor(name)});
      }
      if(number){
        const x=bar?barCenter(i,index):px(i);
        numberMarks.push(departmentNumber(number,x,Math.max(12,y-7)));number=null;
      }
      if(!mark)return;
      const label=bar?(options.label?options.label(name):name):'';
      mark.dataset.chartTooltip=options.describePoint?.(i,name)??coincidentTooltips?.[i].get(value)
        ?? (label??'')+' · '+periodLabels[i]+': '+fmtNumber(value,metric);
      mark.setAttribute('tabindex','0');mark.setAttribute('aria-label',mark.dataset.chartTooltip);mark.setAttribute('aria-describedby','chartTooltip');svg.append(mark);
    });flush();
    if(subpaths.length)svg.append(svgEl('path',compactBars?{d:subpaths.join(' '),fill:seriesColor(name),'class':'chart-bar-series'}:
      {d:subpaths.join(' '),fill:'none',stroke:seriesColor(name),'stroke-width':2.5,'stroke-linecap':'round','class':'chart-series',...attrs}));
  });
  if(periodCursor)window.unifiedPeriodCursor(svg,{
    left,step,top,bottom:height-bottom,periodCount:periods.length,points:cursorPoints,bars:compactBars,seriesColor,
    labelAt:index=>options.tooltipLabel?.(index)??periodLabels[index],
    noticeAt:index=>pointNotices[index],
    roleAt:options.seriesStyle?name=>options.seriesStyle(name).role:null,
    rowsAt:index=>options.tooltipRows?.(index,shown)??shown.map(name=>({label:options.label?options.label(name):name,
      value:fmtNumber(data[index]?.get(name)?.[metric],metric),color:seriesColor(name)})),
    describe:point=>{
      if(options.describePoint)return options.describePoint(point.index,point.name);
      if(compactBars)return (options.label?options.label(point.name):point.name)+' · '+periodLabels[point.index]+': '+fmtNumber(point.value,metric);
      const labels=shown.filter(name=>data[point.index]?.get(name)?.[metric]===point.value)
        .map(name=>options.label?options.label(name):name);
      return labels.join(', ')+' · '+periodLabels[point.index]+': '+fmtNumber(point.value,metric);
    }
  });
  svg.append(...numberMarks);root.append(svg);
  drawChartPeriodLabels(svg,periods,px,step,height-49,options.periodLabels,options.relativeAxis);
  const legend=elem('div',null,'chart-legend');
  shown.forEach(name=>{
    const label=options.label?options.label(name):name;
    const tag=elem('span',seriesNumbers?seriesNumbers.get(name)+' · '+label:label);
    tag.title=label;tag.style.setProperty('--series',seriesColor(name));
    if(options.seriesStyle)tag.dataset.periodRole=options.seriesStyle(name).role;
    legend.append(tag);
  });root.append(legend);
  if(missingRanges.length){
    root.append(elem('p','Между показанными точками нет отчётов за: '+missingRanges.slice(0,3).join('; ')+
      (missingRanges.length>3?'; и ещё '+(missingRanges.length-3)+' промежутков':'')+
      '. Линии через пропуски не соединяются.','warn small'));
  }
  if(overlap)root.append(elem('p','Совпадающие линии разнесены для читаемости. Точные значения — в подсказке и таблице.','muted small'));
  if(groups.length>shown.length)root.append(elem('p','Показаны серии '+(page*limit+1)+'–'+(page*limit+shown.length)+'. '+(options.selectionLabel||'Все выбранные работы доступны в таблице.'),'muted small'));
}
function makeTable(root,metric,caption,headers,rows,options={}) {
  const section=elem('section',null,'metric-table');section.append(elem('h3',options.title||metricTitle(metric)));
  if(metric==='average')section.append(elem('p','Средняя сумма = общая сумма / суммарное количество. Сравнивайте только работы с сопоставимыми единицами количества.','muted small'));
  const scroll=elem('div',null,'table-scroll'),table=elem('table',null,'table '+(options.tableClass||''));
  scroll.tabIndex=0;scroll.setAttribute('role','region');scroll.setAttribute('aria-label',(options.title||metricTitle(metric))+' — таблица, можно прокручивать');
  table.append(elem('caption',caption));
  const head=elem('thead'),tr=elem('tr');
  const headerHelp=Array.isArray(options.headerHelp)?options.headerHelp:[];
  let helpNote=null;
  if(headerHelp.some(Boolean)){
    helpNote=elem('p',null,'table-header-help muted small');
    helpNote.hidden=true;helpNote.setAttribute('role','status');section.append(helpNote);
  }
  headers.forEach((label,i)=>{
    const th=elem('th',label);th.scope='col';
    if(headerHelp[i]){
      const help=elem('button','?','table-help-button');help.type='button';
      help.title=headerHelp[i];help.setAttribute('aria-label','Пояснение: '+label);
      help.addEventListener('click',()=>{helpNote.textContent=label+'. '+headerHelp[i];helpNote.hidden=false;});
      th.append(help);
    }
    tr.append(th);
  });head.append(tr);table.append(head);
  const body=elem('tbody');
  rows.forEach((values,i)=>{const row=elem('tr',null,i===0&&options.totalRow!==false?'total-row':'');values.forEach(value=>{const cell=elem('td');if(value?.nodeType)cell.append(value);else cell.textContent=String(value??'—');row.append(cell);});body.append(row);});
  table.append(body);scroll.append(table);section.append(scroll);
  tableCsvButton(section,options.title||metricTitle(metric),options.csvMetric||metric,caption,options.csvHeaders||headers,options.csvRows||rows,options.csvContext,options.csvUnit);root.append(section);
}
function renderPeriodTables(root,periods,renderPage){
  const pageSize=24;
  if(periods.length<=pageSize){renderPage(root,periods,0);return;}
  const control=elem('label',null,'chart-series-control');
  const select=elem('select'),tables=elem('div');
  control.append(elem('span','Периоды таблицы'),select);
  for(let offset=0;offset<periods.length;offset+=pageSize){
    const option=elem('option',(offset+1)+'–'+Math.min(offset+pageSize,periods.length)+' из '+periods.length);
    option.value=String(offset);select.append(option);
  }
  const draw=offset=>{
    tables.replaceChildren();
    renderPage(tables,periods.slice(offset,offset+pageSize),offset);
  };
  select.addEventListener('change',()=>draw(Number(select.value)));
  root.append(control,tables);
  draw(0);
}
function renderTable(orgs,metrics) {
  const root=$('dataTable');root.replaceChildren();
  const periods=currentTypeReports().filter(r=>r.start>=$('rangeStart').value&&r.start<=$('rangeEnd').value);
  if(!periods.length||!state.selectedCategories.size){empty(root,!periods.length?'Нет отчётов в выбранном диапазоне':'Выберите работы');return;}
  const names=[...state.selectedCategories];
  const series=page=>page.map(r=>reportHasOrganizations(r,orgs)?selectedSummary(r,orgs):null);
  const headers=page=>['Работа / группа',...page.map(displayPeriod)];
  const values=(data,metric)=>[
    ['Итого по выбранным работам',...data.map(item=>item?.[metric]??null)],
    ...names.map(name=>[name,...data.map(item=>item?(item.by.has(name)?item.by.get(name)[metric]:0):null)])
  ];
  const csvHeaders=headers(periods);
  renderPeriodTables(root,periods,(tables,page)=>{
    const data=series(page);
    for(const metric of metrics){
      const rows=values(data,metric).map(([name,...cells],row)=>[name,
        ...cells.map((value,index)=>row===0?formatTotal(data[index],metric):fmtNumber(value,metric))]);
      makeTable(tables,metric,[...orgs].join(', ')+'. Прочерк — нет отчёта или значения показателя.',
        headers(page),rows,{csvHeaders,csvRows:()=>values(series(periods),metric),
          csvContext:metric==='amount'?[['Подразделения',[...orgs].join(', ')],['Сумма',PARTIAL_AMOUNT_NOTE]]:null});
    }
  });
}
function renderKpis(now,base,orgs,metrics) {
  const root=$('kpis');root.replaceChildren();
  for(const metric of metrics){
    const current=comparableTotal(now.total,metric),previous=comparableTotal(base.total,metric);
    const card=elem('div',null,'kpi');card.append(elem('span',metricTitle(metric)+' · второй интервал'),elem('strong',formatTotal(now.total,metric)),elem('small',rangeCaption(now)));root.append(card);
    const change=elem('div',null,'kpi'),difference=differenceCells(current,previous,metric);
    const changeStyle=current===null||previous===null?'':numericChangeClass(current-previous);
    change.append(elem('span','Изменение · '+metricTitle(metric).toLowerCase()),elem('strong',difference[0],changeStyle),elem('small',difference[1]==='—'?'Нет сопоставимой ненулевой базы':difference[1]+' относительно первого интервала',changeStyle));root.append(change);
  }
}
const extendedState={workPage:0,usualPage:0,regularityPage:0,groupAuditPage:0,usualMetrics:new Set(['count','amount','average']),qualityPage:0,contributionPage:0,comparisonMetrics:new Set(['amount']),customMetrics:false};
function metricTitle(metric){return {count:'Количество',amount:'Сумма',average:METRIC_CAPTIONS.perWork}[metric]||metric;}
function formatMetric(value,metric){return value===null||value===undefined?'—':fmtNumber(value,metric);}
const PARTIAL_AMOUNT_NOTE='Частичные суммы включают заполненные значения. Среднее, разница и доли по ним не рассчитываются.';
function formatTotal(total,metric){
  const value=formatMetric(total?.[metric],metric);
  return metric==='amount'&&total?.amountPartial?value+' (частично)':value;
}
function comparableTotal(total,metric){
  return metric==='amount'&&total?.amountPartial?null:total?.[metric]??null;
}
function differenceCells(now,base,metric){
  if(now===null||base===null)return ['—','—'];
  const measure=changeMeasure(base,now,0,0);return [formatMetric(measure.delta,metric),measure.percent===null?'—':fmtNumber(measure.percent,'count')+'%'];
}
function analyticsIndex(){return buildReportIndex(state.reports,state.settings.groups,{type:$('periodType').value,organizations:[...state.selectedOrganizations]});}
function rangeCaption(range){return range.periods.length===1&&range.periods[0].type==='day'?displayDay(range.periods[0].start):range.periods.length?displayDay(range.periods[0].start)+' — '+displayDay(range.periods.at(-1).end):'Некорректный диапазон';}
function serviceButton(index,entry,orgs,before,after,metrics=chosenMetrics()){
  const button=elem('button',entry.name+(entry.kind==='group'?' (группа)':''),'text-button service-open');
  button.addEventListener('click',()=>openAnalyticsHistory(index,entry,orgs,before,after,metrics));return button;
}
const pagerJumps=new Map();
function updatePager(prefix,page,count,size=25){
  const pages=Math.max(1,Math.ceil(count/size)),safe=Math.max(0,Math.min(page,pages-1));
  $(prefix+'Page').textContent=(safe+1)+' / '+pages+' · записей: '+count;
  $(prefix+'Prev').disabled=safe===0;$(prefix+'Next').disabled=safe>=pages-1;
  let select=$(prefix+'PageSelect');
  if(!select){
    const label=elem('label','Страница','page-jump');select=elem('select');select.id=prefix+'PageSelect';
    const title={quality:'Контроль качества',contribution:'Вклад работ',usual:'Отклонения от среднего',regularity:'Частота работ',groupAudit:'Проверка групп',changes:'Анализ изменений',work:'Выбор работ'}[prefix]||prefix;
    select.setAttribute('aria-label','Страница: '+title);
    select.addEventListener('change',()=>pagerJumps.get(prefix)?.(Number(select.value)-1));
    label.append(select);$(prefix+'Page').after(label);
  }
  if(select.options.length!==pages){select.replaceChildren();for(let i=0;i<pages;i++){const option=elem('option',String(i+1));option.value=String(i+1);select.append(option);}}
  select.value=String(safe+1);select.disabled=pages===1;return safe;
}
function qualityCellLabel(issue){
  const cells=Array.isArray(issue.cells)?issue.cells.filter(cell=>typeof cell==='string'&&/^[A-Z]{1,3}[1-9]\d{0,5}$/.test(cell)):[];
  if(!cells.length)return '—';
  const sheet=issue.report?.sheetName;
  if(typeof sheet!=='string'||!sheet.trim())return cells.join(', ');
  const name=/^[A-Za-zА-Яа-яЁё0-9_]+$/.test(sheet)?sheet:"'"+sheet.replace(/'/g,"''")+"'";
  return cells.map(cell=>name+'!'+cell).join(', ');
}
function qualityRepairHint(issue){
  if(issue.type==='empty-name')return 'Откройте исходный Excel и заполните название работы в указанной ячейке. Затем повторно проверьте файл: временное название не следует считать постоянным.';
  if(issue.type==='invalid')return 'Проверьте значения количества и суммы в указанных ячейках: числа, разделитель дробной части, формулы и пустые поля. Если ячейки не указаны, найдите строку или контрольный итог в исходном файле.';
  if(issue.type==='skipped')return 'Проверьте название работы и ближайший заголовок подразделения в этом наборе столбцов. Строка не была включена в расчёт.';
  if(issue.type==='mismatch')return 'Сравните контрольные количество и сумму с детализацией подразделения или всего набора. Указанные ячейки — точки сверки; расхождение может быть вызвано пропущенными работами выше по листу. Не подгоняйте итоги вручную.';
  if(issue.type==='missing')return 'Проверьте, существует ли отчёт за этот период и выбранное подразделение; загрузите недостающий файл. Отсутствие отчёта нельзя заменять нулём.';
  if(issue.type==='duplicate'||issue.type==='overlap')return 'Сверьте даты отчётных периодов. Уберите дубликат или повторите импорт с правильными датами; проверьте данные до подтверждения замены.';
  return 'Проверьте исходный лист Excel и предупреждения импорта. После исправления повторно загрузите и проверьте файл перед сохранением.';
}
function renderQuality(sync=true){
  const reports=$('qualitySource').value==='pending'?state.pending:state.reports;
  const issues=collectQualityIssues(reports,state.settings.orgNames);
  if(sync){
    const periods=new Map();for(const report of reports)if(validReportDate(report.start))periods.set(report.type+':'+report.start,report);
    for(const issue of issues)if(issue.period&&validReportDate(issue.period.start))periods.set(issue.period.type+':'+issue.period.start,issue.period);
    selectFill('qualityPeriod',[{value:'all',label:'Все периоды'},...[...periods].sort((a,b)=>a[1].start.localeCompare(b[1].start)).map(([value,p])=>({value,label:periodTitle(p.type)+': '+displayPeriod(p)}))],$('qualityPeriod').value,'all');
    selectFill('qualityOrg',[{value:'all',label:'Все подразделения'},...state.settings.orgNames.map(x=>({value:x,label:x}))],$('qualityOrg').value,'all');
    selectFill('qualityType',[{value:'all',label:'Все проблемы'},...Object.entries(QUALITY_TYPES).map(([value,label])=>({value,label}))],$('qualityType').value,'all');
  }
  const period=$('qualityPeriod').value,org=$('qualityOrg').value,type=$('qualityType').value;
  const filtered=issues.filter(x=>(period==='all'||x.period?.type+':'+x.period?.start===period)&&(org==='all'||x.organization===org)&&
    (type==='all'||x.type===type||(type==='skipped'&&x.skipped)));
  extendedState.qualityPage=updatePager('quality',extendedState.qualityPage,filtered.length);
  const qualitySummary=$('qualitySummary');
  qualitySummary.replaceChildren(
    elem('span','Отчётов: '+reports.length+' · '),
    elem('strong','Зафиксировано проблем: '+issues.length,
      !reports.length?'':issues.length?'quality-bad':'quality-good'),
    elem('span',' · По фильтру: '+filtered.length)
  );
  const root=$('qualityTable');root.replaceChildren();
  if(!filtered.length){
    const message=reports.length?'По выбранным условиям зафиксированных проблем нет.':'Нет отчётов для проверки.';
    empty(root,message);
    return;
  }
  const rows=filtered.slice(extendedState.qualityPage*25,(extendedState.qualityPage+1)*25).map(issue=>{
    const p=issue.period,periodText=p&&validReportDate(p.start)&&validReportDate(p.end)?displayPeriod(p):'Даты не сохранены или некорректны';
    const source=issue.report?[issue.report.fileName||'Имя файла не сохранено',issue.report.sheetName||'Лист не сохранён',
      issue.report.sourceBlock?'Блок '+issue.report.sourceBlock:null].filter(Boolean).join(' · '):'Отчёт отсутствует';
    const reason=elem('div',issue.reason);
    if(issue.expected&&issue.actual)reason.append(elem('small','Количество: факт '+fmtNumber(issue.actual.count,'count')+' / итог Excel '+fmtNumber(issue.expected.count,'count')+
      '; сумма: факт '+fmtNumber(issue.actual.amount,'amount')+' / итог Excel '+fmtNumber(issue.expected.amount,'amount')));
    if(issue.raw)reason.append(elem('small','Значения при чтении: '+issue.raw.map(x=>x===null?'[нет значения]':String(x)).join(' | ')));
    const advice=elem('details',null,'quality-advice'),summary=elem('summary','Как проверить и исправить');
    advice.append(summary,elem('p',qualityRepairHint(issue)));
    const address=qualityCellLabel(issue);
    if(address!=='—'){
      const copy=elem('button','Скопировать адрес ячейки','text-button');copy.type='button';
      copy.addEventListener('click',async()=>{
        try{
          if(!navigator.clipboard?.writeText)throw Error('Нет доступа к буферу обмена');
          await navigator.clipboard.writeText(address);
          copy.textContent='Адрес скопирован';
        }catch(err){notice('Копирование недоступно в этом браузере. Выделите адрес в столбце «Ячейка Excel» и скопируйте вручную.',true);}
      });
      advice.append(copy);
    }
    reason.append(advice);
    return [periodText,issue.organization||'Не указано / общий итог',QUALITY_TYPES[issue.type]||'Замечание',
      source,issue.row||'—',qualityCellLabel(issue),reason];
  });
  makeTable(root,'count','Ячейки указаны, если координаты сохранены при импорте. Для старых отчётов может быть известна только строка. При расхождении итогов показаны контрольные ячейки — причина расхождения может находиться в других строках.',
    ['Период','Подразделение','Проблема','Источник','Строка Excel','Ячейка Excel','Причина'],rows,{
      title:'Проблемы отчётов',totalRow:false,tableClass:'quality-table',csvMetric:'Контроль качества',csvUnit:'номера строк и адреса ячеек Excel; текст',
      headerHelp:[null,null,null,null,'Номер строки в исходном файле, если он сохранён.','Лист и адрес конкретной ячейки. Для расхождений итогов это контрольные ячейки, а не доказанное место ошибки в детализации.',null],
      csvContext:[['Источник проверки',$('qualitySource').selectedOptions[0].textContent],['Подразделение',org],['Период',period],['Тип проблемы',type]],
      csvRows:filtered.map(issue=>[issue.period&&validReportDate(issue.period.start)&&validReportDate(issue.period.end)?displayPeriod(issue.period):'Даты не сохранены',issue.organization||'Не указано / общий итог',QUALITY_TYPES[issue.type]||'Замечание',
        issue.report?[issue.report.fileName,issue.report.sheetName,issue.report.sourceBlock?'Блок '+issue.report.sourceBlock:null].filter(Boolean).join(' · '):'Отчёт отсутствует',issue.row||null,qualityCellLabel(issue)==='—'?null:qualityCellLabel(issue),
        issue.reason+(issue.raw?' | Значения при чтении: '+issue.raw.map(x=>x??'[нет значения]').join(' | '):'')+(issue.expected&&issue.actual?' | Итог Excel: '+JSON.stringify(issue.expected)+' | Факт: '+JSON.stringify(issue.actual):'')])});
}
function periodComparisonRanges(index,organizations,names=null){
  const ranges=$('periodComparisonScope').value==='range';
  const before=aggregateReportRange(index,{from:$(ranges?'baseRangeStart':'basePeriod').value,to:$(ranges?'baseRangeEnd':'basePeriod').value,organizations,names});
  const after=aggregateReportRange(index,{from:$(ranges?'currentRangeStart':'currentPeriod').value,to:$(ranges?'currentRangeEnd':'currentPeriod').value,organizations,names});
  return {before,after};
}
function renderContributions(index,orgs,metrics){
  const root=$('contributionResults');root.replaceChildren();$('contributionCheck').replaceChildren();
  if($('comparisonMode').value!=='periods'){$('contributions').hidden=true;return;}$('contributions').hidden=false;
  const {before,after}=periodComparisonRanges(index,orgs);
  const result=analyzeContributions(before,after);
  if(!result.complete){empty(root,'Нет полного набора отчётов выбранных подразделений для обоих интервалов. Причины общего изменения не рассчитываются.');updatePager('contribution',0,0);return;}
  const changed=result.rows.filter(row=>metrics.some(metric=>Number.isFinite(row[metric].delta)&&row[metric].delta!==0)).sort((a,b)=>Math.abs(b[rankMetric()].delta)-Math.abs(a[rankMetric()].delta));
  extendedState.contributionPage=updatePager('contribution',extendedState.contributionPage,changed.length);
  for(const metric of metrics){
    const check=result[metric];
    if(check.delta===null){$('contributionCheck').append(elem('p','Вклады по сумме недоступны из-за незаполненных значений.','warn small'));continue;}
    $('contributionCheck').append(elem('p','Сумма вкладов · '+metricTitle(metric).toLowerCase()+': '+formatMetric(check.sum,metric)+
      '; общее изменение: '+formatMetric(check.delta,metric)+' — '+(check.reconciled?'совпадает':'НЕ совпадает, расхождение '+formatMetric(check.residual,metric)),check.reconciled?'positive small':'negative small'));
    const top=sign=>changed.filter(row=>sign*row[metric].delta>0).sort((a,b)=>Math.abs(b[metric].delta)-Math.abs(a[metric].delta)).slice(0,3)
      .map(row=>row.name+' ('+(row[metric].delta>0?'+':'')+formatMetric(row[metric].delta,metric)+')').join('; ')||'нет';
    root.append(elem('p',metricTitle(metric)+'. Рост: '+top(1)+'. Снижение: '+top(-1)+'.','small'));
    const rows=changed.slice(extendedState.contributionPage*25,(extendedState.contributionPage+1)*25).map(row=>{
      const value=row[metric];return [serviceButton(index,row,orgs,before,after),formatMetric(value.base,metric),formatMetric(value.current,metric),
        (value.delta>0?'+':'')+formatMetric(value.delta,metric),value.percent===null?'—':fmtNumber(value.percent,'count')+'%',
        check.delta===0?'—':fmtNumber(value.delta/check.delta*100,'count')+'%'];
    });
    if(rows.length)makeTable(root,metric,rangeCaption(before)+' / '+rangeCaption(after),['Услуга / группа','Значение раньше','Значение сейчас','Изменение значения','Изменение, %','Вклад в общее изменение, %'],rows,{totalRow:false,
      headerHelp:[
        'Название услуги или группы, которая повлияла на общий итог.',
        'Значение услуги в выбранном базовом периоде.',
        'Значение услуги в анализируемом периоде.',
        'Значение сейчас минус значение раньше. Положительное число увеличило общий итог, отрицательное уменьшило.',
        '(Сейчас − раньше) / модуль прежнего значения × 100%. При нулевой базе процент не рассчитывается.',
        'Изменение этой услуги / изменение общего результата × 100%. Может быть больше 100% или отрицательным, если другие услуги компенсировали изменение. При нулевом общем изменении не рассчитывается.'
      ],
      csvRows:changed.map(row=>[row.name+(row.kind==='group'?' (группа)':''),row[metric].base,row[metric].current,row[metric].delta,row[metric].percent,check.delta===0?null:row[metric].delta/check.delta*100])});
  }
  if(!changed.length&&metrics.some(metric=>result[metric].delta!==null))empty(root,'Общие итоги не изменились. Вклады по всем работам равны нулю.');
}
function renderStructure(index){
  const root=$('structureResults');root.replaceChildren();const metric=$('structureMetric').value,orgs=[...state.selectedOrganizations];
  const onlySelected=$('structureScope').value!=='all',names=onlySelected?state.selectedCategories:null;
  if(onlySelected&&!names.size){empty(root,'Нет отмеченных работ. Отметьте услуги или группы в списке выше либо переключите «Какие работы учитывать» на «Все выполненные работы».');return;}
  const before=aggregateReportRange(index,{from:$('structureBase').value,to:$('structureBase').value,organizations:orgs,names});
  const after=aggregateReportRange(index,{from:$('structureCurrent').value,to:$('structureCurrent').value,organizations:orgs,names});
  const structure=analyzeStructure(before,after,metric,Number($('structureLimit').value));
  if(!structure.complete){empty(root,'Не у всех выбранных подразделений есть отчёт за анализируемый период. Доли не рассчитываются.');return;}
  root.append(elem('p',(onlySelected?'Итог по отмеченным работам и группам':'Итог по всем выполненным работам')+' выбранных подразделений: '+formatTotal(after.total,metric),'small'));
  if(metric==='amount'&&(before.total.amountPartial||after.total.amountPartial))root.append(elem('p',PARTIAL_AMOUNT_NOTE,'warn small'));
  if(!structure.sharesValid)root.append(elem('p','Для расчёта долей и накопленных процентов нужны заполненные неотрицательные значения и положительный итог.','warn small'));
  if(!before.complete)root.append(elem('p','Базовый период неполон: изменение долей недоступно.','warn small'));
  root.append(elem('p','Доля услуги считается от итога '+(onlySelected?'отмеченных работ и групп':'всех выполненных работ')+' выбранных подразделений за соответствующий период. Накопленная доля складывает строки сверху вниз. Изменение доли — разница в процентных пунктах (п. п.). Даже если значение услуги не изменилось, её доля может измениться из-за других услуг. Нажмите ? в заголовке для формулы.','muted small'));
  const percent=value=>value===null?'—':fmtNumber(value,'count')+'%';
  const rows=structure.rows.map(row=>[row.other?row.name:serviceButton(index,row,orgs,before,after,[metric]),formatMetric(row.base,metric),formatMetric(row.current,metric),
    percent(row.baseShare),percent(row.share),percent(row.cumulative),row.shareChange===null?'—':fmtNumber(row.shareChange,'count')+' п. п.']);
  if(!rows.length){empty(root,'В отчёте нет выполненных услуг.');return;}
  makeTable(root,metric,rangeCaption(before)+' / '+rangeCaption(after),['Услуга / группа','Значение раньше','Значение сейчас','Доля раньше','Доля сейчас','Накопленная доля','Изменение доли'],rows,{totalRow:false,
    headerHelp:[
      'Название выполненной услуги или общей группы. Одна работа входит максимум в одну группу.',
      'Количество или сумма этой услуги за базовый (предыдущий) период, выбранный выше.',
      'Количество или сумма этой услуги за анализируемый (текущий) период.',
      'Значение услуги в базовом периоде / общий результат всех услуг базового периода × 100%.',
      'Значение услуги в анализируемом периоде / общий результат всех услуг анализируемого периода × 100%.',
      'Сумма текущих долей всех показанных строк от первой до этой включительно. Последняя строка «Остальные услуги» учитывает оставшиеся работы.',
      'Доля сейчас минус доля раньше. Единица — процентные пункты (п. п.), а не проценты изменения самой услуги.'
    ],
    csvContext:metric==='amount'&&(before.total.amountPartial||after.total.amountPartial)
      ?[['Подразделения',orgs.join(', ')],['Суммы',PARTIAL_AMOUNT_NOTE]]:null,
    csvRows:structure.rows.map(row=>[row.name+(row.kind==='group'?' (группа)':''),row.base,row.current,row.baseShare,row.share,row.cumulative,row.shareChange])});
  const plot=elem('div',null,'metric-plot');root.append(plot);
  drawChart([{type:after.type,start:after.from,end:after.periods.at(-1).end}],new Set(orgs),metric,plot,
    {chart:'bar',categories:structure.rows.map(x=>x.key||'others'),limit:structure.rows.length,
      data:[new Map(structure.rows.map(x=>[x.key||'others',{[metric]:x.current}]))],label:key=>structure.rows.find(x=>(x.key||'others')===key).name});
}
function openAnalyticsHistory(index,entry,organizations,before,after,metrics=chosenMetrics()){
  const root=$('analyticsDetails'),content=$('analyticsDetailContent');content.replaceChildren();root.hidden=false;
  $('analyticsDetailTitle').textContent=entry.name+' · '+organizations.join(', ');
  content.append(elem('p','Выбранные интервалы: '+rangeCaption(before)+' / '+rangeCaption(after),'muted small'));
  const periods=[],data=[];
  index.periods.forEach((period,i)=>{
    const previous=index.periods[i-1];
    if(previous&&addDays(previous.end,1)!==period.start){const start=addDays(previous.end,1);periods.push({type:index.type,start,end:periodEnd(start,index.type)});data.push(null);}
    const totals=aggregateReportRange(index,{from:period.start,to:period.start,organizations});periods.push(period);
    data.push(totals.complete?new Map([[entry.key,totals.by.get(entry.key)||{count:0,amount:0}]]):null);
  });
  content.append(elem('p','Динамика выбранной услуги по доступным периодам. Группа включает свои работы ровно один раз; пропуски показаны разрывами.','muted small'));
  for(const metric of metrics){
    const section=elem('section',null,'metric-chart');section.append(elem('h3',metricTitle(metric)));const plot=elem('div',null,'metric-plot');section.append(plot);content.append(section);
    drawChart(periods,new Set(organizations),metric,plot,{chart:'line',categories:[entry.key],data,label:()=>entry.name});
  }
  $('analyticsDetailTitle').focus({preventScroll:true});root.scrollIntoView({block:'nearest',behavior:'smooth'});
}
function comparisonEntries(ranges,names){
  const map=new Map(),represented=new Set();
  for(const range of ranges)for(const value of range.by.values()){if(names.has(value.name)){map.set(value.key,value);represented.add(value.name);}}
  for(const name of names)if(!represented.has(name))map.set('absent:'+name,{key:'absent:'+name,name,kind:'work'});
  return [null,...map.values()];
}
function renderDepartmentComparison(index,orgs){
  const root=$('comparisonTable'),charts=$('comparisonCharts'),dynamics=$('comparisonDynamicsPlots');root.replaceChildren();charts.replaceChildren();dynamics.replaceChildren();
  if(!extendedState.customMetrics)extendedState.comparisonMetrics=new Set(chosenMetrics());
  renderMultiFilter('comparisonMetrics',[['count','Количество'],['amount','Сумма'],['average',METRIC_CAPTIONS.average]],extendedState.comparisonMetrics,()=>{extendedState.customMetrics=true;renderDashboard(false);});
  const metrics=[...extendedState.comparisonMetrics],isRange=$('comparisonScope').value==='range';
  $('comparisonPeriodLabel').hidden=isRange;$('comparisonRangeGroup').hidden=!isRange;
  const from=isRange?$('comparisonRangeStart').value:$('comparisonPeriod').value,to=isRange?$('comparisonRangeEnd').value:from;
  if(!state.selectedCategories.size){$('comparisonCoverage').replaceChildren();empty(root,'Выберите работы для сравнения.');return;}
  const all=aggregateReportRange(index,{from,to,organizations:orgs,names:state.selectedCategories}),baseOrg=$('comparisonBaseOrg').value;
  const entries=comparisonEntries([all],state.selectedCategories);
  const coverage=$('comparisonCoverage');coverage.replaceChildren();
  for(const org of orgs){const item=all.orgs.get(org);coverage.append(elem('p',org+': '+(item.complete?'Полные данные':'Неполные данные')+' · '+item.available.length+'/'+all.periods.length+' периодов'+
    (item.missing.length?' · отсутствуют: '+item.missing.map(displayDay).join(', '):''),item.complete?'muted small':'warn small'));}
  const partialAmount=[...all.orgs.values()].some(item=>item.amountPartial);
  if(metrics.includes('amount')&&partialAmount)coverage.append(elem('p',PARTIAL_AMOUNT_NOTE,'warn small'));
  if(!all.periods.length){empty(root,'Выберите корректный общий диапазон непересекающихся дней, недель или месяцев.');return;}
  const title=rangeCaption(all)+' · разница относительно '+baseOrg;
  for(const metric of metrics){
    const rows=entries.map(entry=>{
      const key=entry?.key??null,base=rangeMetric(all,baseOrg,key,metric,true),row=[entry?entry.name+(entry.kind==='group'?' (группа)':''):'Итого по выбранным работам'];
      for(const org of orgs){
        row.push(entry?formatMetric(rangeMetric(all,org,key,metric),metric):formatTotal(all.orgs.get(org),metric));
        if(org!==baseOrg)row.push(...differenceCells(rangeMetric(all,org,key,metric,true),base,metric));
      }return row;
    });
    makeTable(root,metric,title,['Работа / группа',...orgs.flatMap(org=>org===baseOrg?[org]:[org,org+' · разница',org+' · %'])],rows,{
      csvContext:metric==='amount'&&partialAmount?[['Подразделения',orgs.join(', ')],['Суммы',PARTIAL_AMOUNT_NOTE]]:null,
      csvRows:entries.map(entry=>{
      const key=entry?.key??null,base=rangeMetric(all,baseOrg,key,metric,true);return [entry?entry.name+(entry.kind==='group'?' (группа)':''):'Итого по выбранным работам',
        ...orgs.flatMap(org=>{const value=rangeMetric(all,org,key,metric);return org===baseOrg?[value]:[value,...csvDifferences(rangeMetric(all,org,key,metric,true),base)];})];
    })});
    const valid=orgs.filter(org=>rangeMetric(all,org,null,metric,true)!==null),section=elem('section',null,'metric-chart');
    section.append(elem('h3',metricTitle(metric)+' · общие итоги выбранных работ'));const plot=elem('div',null,'metric-plot');section.append(plot);charts.append(section);
    if(valid.length)drawChart([{type:index.type,start:from,end:all.periods.at(-1).end}],new Set(valid),metric,plot,{chart:'bar',seriesType:'organizations',categories:valid,
      data:[new Map(valid.map(org=>[org,{[metric]:rangeMetric(all,org,null,metric,true)}]))]});else empty(plot,'Нет сопоставимых значений.');
    if(valid.length!==orgs.length)section.append(elem('p','Прочерк / отсутствие столбца означает неполные данные или отсутствие среднего при количестве ≤ 0.','warn small'));
    const points=all.periods.map(period=>{
      const range=aggregateReportRange(index,{from:period.start,to:period.start,organizations:orgs,names:state.selectedCategories});
      return new Map(orgs.map(org=>[org,{[metric]:rangeMetric(range,org,null,metric,true)}]));
    });
    const dynamic=elem('section',null,'metric-chart');dynamic.append(elem('h3',metricTitle(metric)));const dynamicPlot=elem('div',null,'metric-plot');dynamic.append(dynamicPlot);dynamics.append(dynamic);
    drawChart(all.periods,new Set(orgs),metric,dynamicPlot,{chart:'line',seriesType:'organizations',categories:orgs,data:points});
  }
}
const REGULARITY_LABELS={frequent:'Часто',rare:'Редко',rarer:'Заметно реже',disappeared:'Перестала встречаться',new:'Впервые в загруженной истории',dormant:'Долго без выполнений',occasional:'Встречается',absent:'Нет выполнений',uncertain:'Нет в доступных отчётах; есть пропуски',unknown:'Нет сопоставимых отчётов'};
const USUAL_LABELS={normal:'Обычный уровень',high:'Необычно выше',low:'Необычно ниже',insufficient:'Недостаточно данных'};
function analysisCoverage(root,index,organizations,text,missing=[]){
  root.replaceChildren(elem('p',text,'small'));
  if(missing.length)root.append(elem('p','Пропуски или исключённые конфликты: '+missing.map(displayDay).join(', ')+'. Нулём не считаются.','warn small'));
  if(index.issues.length)root.append(elem('p','Есть исключённые некорректные, повторные или пересекающиеся отчёты. Подробности — в контроле качества.','warn small'));
  root.append(elem('p','Подразделения: '+organizations.join(', ')+'. Период: '+periodScale(index.type)+'. Полнота означает наличие отчётов; замечания импорта — в контроле качества.','muted small'));
}
// Синий/фиолетовый — направление числа; красный/зелёный — только качество данных.
function numericChangeClass(delta){
  if(!Number.isFinite(delta)||delta===0)return '';
  return delta>0?'numeric-rise':'numeric-fall';
}
function usualStatusClass(status){
  return status==='high'?'numeric-rise':status==='low'?'numeric-fall':status==='insufficient'?'muted':'';
}
function renderUsual(index=analyticsIndex()){
  const root=$('usualResults');root.replaceChildren();
  const orgs=[...state.selectedOrganizations],period=$('usualPeriod').value,windowSize=Number($('usualWindow').value),percent=Number($('usualPercent').value);
  if(!period||!Number.isFinite(percent)||percent<0){empty(root,'Выберите период и неотрицательный порог отклонения.');$('usualCoverage').replaceChildren();return;}
  const result=analyzeUsual(index,{period,window:windowSize,organizations:orgs,names:state.selectedCategories,percent,groups:state.settings.groups});
  const current=aggregateReportRange(index,{from:period,to:period,organizations:orgs});
  analysisCoverage($('usualCoverage'),index,orgs,'Среднее основано на '+result.used+' из '+windowSize+' предыдущих периодов.'+
    (result.used<windowSize?' Недостаточно данных для полного окна.':'')+(!current.complete?' Анализируемый период неполон.':''),result.missing);
  if(!state.selectedCategories.size){empty(root,'Отметьте услуги или группы в списке работ выше.');updatePager('usual',0,0);return;}
  if(!current.periods.length){empty(root,'Некорректные границы анализируемого периода. Проверьте контроль качества.');return;}
  const entries=result.rows.slice(1);extendedState.usualPage=updatePager('usual',extendedState.usualPage,entries.length);
  const page=[result.rows[0],...entries.slice(extendedState.usualPage*25,(extendedState.usualPage+1)*25)];
  const from=result.baselineFrom,to=shiftPeriod(index.type,period,-1),baseRange=aggregateReportRange(index,{from,to,organizations:orgs});
  const caption='Среднее: '+rangeCaption(baseRange)+'; анализ: '+displayPeriod(current.periods[0])+'; порог '+percent+'%; фактических периодов '+result.used+'/'+windowSize+'.';
  for(const metric of extendedState.usualMetrics){
    const values=row=>{const x=row[metric];return [row.name+(row.kind==='group'?' (группа)':''),x.base,x.current,x.delta,x.percent,USUAL_LABELS[x.status]];};
    const rows=page.map(row=>{const x=row[metric],valuesForRow=values(row);return [row.key===null?row.name:serviceButton(index,row,orgs,baseRange,current,[metric]),
      ...valuesForRow.slice(1,4).map(value=>formatMetric(value,metric)),x.percent===null?'—':fmtNumber(x.percent,'count')+'%',
      elem('span',USUAL_LABELS[x.status],usualStatusClass(x.status))];});
    makeTable(root,metric,caption,['Услуга / группа','Среднее раньше','Сейчас','Отклонение','Отклонение, %','Оценка'],rows,{
      headerHelp:[
        'Отмеченная услуга, группа работ или общий итог по отмеченным работам.',
        'Для количества и суммы — среднее за полные предыдущие 4 или 8 периодов. Для средней суммы на работу — суммарная стоимость / суммарное количество за эти периоды.',
        'Фактическое значение услуги в анализируемом периоде. Прочерк означает отсутствие сопоставимого полного отчёта.',
        'Значение сейчас минус среднее раньше. Положительное отклонение — рост показателя, отрицательное — снижение.',
        '(Сейчас − среднее раньше) / модуль среднего раньше × 100%. При нулевой базе процент не рассчитывается.',
        '«Необычно выше» или «Необычно ниже», если отклонение достигает заданного порога; при нулевой базе любое ненулевое изменение также отмечается. При менее чем двух предыдущих полных периодах оценка недоступна.'
      ],
      csvRows:result.rows.map(values),csvContext:[['Подразделения',orgs.join(', ')],['Пропуски среднего',result.missing.map(displayDay).join(', ')],['Полнота анализируемого периода',current.complete?'Полный':'Неполный']]});
  }
}
function renderRegularity(index=analyticsIndex()){
  const root=$('regularityResults');root.replaceChildren();const orgs=[...state.selectedOrganizations],from=$('rangeStart').value,to=$('rangeEnd').value;
  const result=analyzeRegularity(index,{from,to,organizations:orgs,names:state.selectedCategories,longGap:Number($('regularityGap').value),groups:state.settings.groups});
  analysisCoverage($('regularityCoverage'),index,orgs,'Фактических периодов: '+result.used+' из '+result.expected+'. В предыдущем равном календарном диапазоне: '+result.previousUsed+'.'+
    (result.used<2?' Недостаточно данных для оценки частоты.':''),result.missing);
  const search=normalized($('regularitySearch').value),status=$('regularityStatus').value;
  const rows=searchNames(result.rows.filter(row=>status==='all'||row.statuses.includes(status)),search,row=>row.name);
  if(!state.selectedCategories.size){empty(root,'Ни одна услуга не отмечена. Выберите работы или группы в списке выше.');updatePager('regularity',0,0);return;}
  const summary=elem('p',null,'muted small');
  summary.textContent='В текущем диапазоне полных периодов: '+result.used+' из '+result.expected+
    '; в предыдущем: '+result.previousUsed+'. Отмеченных услуг: '+result.rows.length+
    '; часто: '+result.rows.filter(x=>x.statuses.includes('frequent')).length+
    '; редко: '+result.rows.filter(x=>x.statuses.includes('rare')).length+
    '; исчезли: '+result.rows.filter(x=>x.statuses.includes('disappeared')).length+'.';
  root.append(summary);
  if(result.used<4)root.append(elem('p','Для вывода «Редко» нужно минимум 4 полных периода; сейчас доступно '+result.used+'. До накопления истории это не ошибка.','muted small'));
  if(result.previousUsed<2)root.append(elem('p','Для сравнения частоты с прошлым диапазоном пока недостаточно полных предыдущих периодов.','muted small'));
  extendedState.regularityPage=updatePager('regularity',extendedState.regularityPage,rows.length);
  if(!rows.length){empty(root,'Нет услуг по выбранным фильтрам. Проверьте отметки работ выше.');return;}
  const labels=row=>row.statuses.map(x=>REGULARITY_LABELS[x]).join('; '),date=value=>value?displayDay(value):'—';
  const raw=row=>[row.name+(row.kind==='group'?' (группа)':''),result.used?row.hits:null,row.frequency,result.previousUsed?row.previousHits:null,row.previousFrequency,
    row.frequency===null||row.previousFrequency===null?null:row.frequency-row.previousFrequency,row.first?displayDay(row.first):null,row.last?displayDay(row.last):null,row.trailing,labels(row)];
  const page=rows.slice(extendedState.regularityPage*25,(extendedState.regularityPage+1)*25).map(row=>{
    const values=raw(row);return [values[0],values[1]??'—',values[2]===null?'—':fmtNumber(values[2],'count')+'%',values[3]??'—',values[4]===null?'—':fmtNumber(values[4],'count')+'%',
      values[5]===null?'—':fmtNumber(values[5],'count')+' п. п.',date(row.first),date(row.last),row.trailing??'—',labels(row)];
  });
  const caption=rangeCaption({periods:rangePeriods(index.type,from,to)})+'; фактических периодов '+result.used+'/'+result.expected+'; предыдущих '+result.previousUsed+'. Частота — доля фактических периодов, не число строк.';
  makeTable(root,'count',caption,['Услуга / группа','Была в периодах','Частота сейчас, %','Была раньше','Частота раньше, %','Разница частоты, п. п.','Впервые в истории','Последний раз','Подряд без активности','Что это значит'],page,
    {title:'Как часто выполнялись услуги',totalRow:false,
      headerHelp:[
        'Название отмеченной услуги или группы. Одна группа считается как единая услуга.',
        'Количество полных дней, недель или месяцев в выбранном диапазоне, в которых была ненулевая активность этой услуги.',
        'Количество периодов с активностью / количество всех полных периодов выбранного диапазона × 100%.',
        'Количество полных периодов с активностью в непосредственно предыдущем равном диапазоне.',
        'Частота активности в предыдущем диапазоне, рассчитанная только по полным отчётам.',
        'Частота сейчас минус частота раньше. Отрицательное значение показывает снижение частоты в процентных пунктах.',
        'Первое появление в загруженных отчётах (не дата первого выполнения в реальности).',
        'Последнее появление в загруженных отчётах.',
        'Число полных дней, недель или месяцев подряд без активности с момента последнего появления. Пропуск отчёта прерывает подсчёт.',
        'Простой вывод по частоте: часто, редко, заметно реже, перестала встречаться и другие признаки. Один случай может соответствовать нескольким признакам.'
      ],
      csvRows:rows.map(raw),csvMetric:'Регулярность услуг',csvUnit:'периоды; частоты — проценты; даты',csvContext:[['Подразделения',orgs.join(', ')],['Пропуски',result.missing.map(displayDay).join(', ')],['Фильтр признака',status==='all'?'Все':REGULARITY_LABELS[status]],['Поиск',$('regularitySearch').value],['Долгое отсутствие, периодов',$('regularityGap').value]]});
}
function workGroupSelect(work,groupId){
  const select=elem('select');select.setAttribute('aria-label','Группа для работы '+work);const none=elem('option','Без группы');none.value='';select.append(none);
  for(const group of state.settings.groups){const option=elem('option',groupDisplayName(group.name));option.value=group.id;select.append(option);}select.value=groupId;
  select.addEventListener('change',async()=>{select.disabled=true;try{await moveWork(work,select.value);}catch(err){select.disabled=false;select.value=groupId;notice(err.message,true);}});return select;
}
function renderGroupAudit(index=analyticsIndex()){
  if(!$('groupAuditPanel').open)return;
  const root=$('groupAuditResults');root.replaceChildren();const orgs=[...state.selectedOrganizations],from=$('groupAuditFrom').value,to=$('groupAuditTo').value;
  $('groupAuditScope').textContent=periodTitle(index.type)+' · '+orgs.join(', ');
  const result=analyzeGroupAudit(index,state.settings.groups,distinctWorks(),{from,to,organizations:orgs});
  analysisCoverage($('groupAuditCoverage'),index,orgs,(result.periods?'Период: '+displayDay(from)+' — '+displayDay(periodEnd(to,index.type))+'. ':'Выберите корректный диапазон. ')+
    'Без группы: '+result.works.filter(x=>!x.group).length+'. '+(result.complete?'Отчёты полные.':'Есть пропуски: отсутствие группы во всех выбранных периодах не подтверждено.'),[...new Set(result.missing.map(x=>x.period.start))]);
  const mode=$('groupAuditMode').value,search=normalized($('groupAuditSearch').value),groupName=id=>state.settings.groups.find(x=>x.id===id)?.name||'Без группы';
  const context=[['Подразделения в проверке выполнения',orgs.join(', ')],['Полнота отчётов',result.complete?'Полные':'Есть пропуски или нет периодов'],['Поиск',$('groupAuditSearch').value],['Режим',$('groupAuditMode').selectedOptions[0].textContent]];
  const caption=(from&&to?displayDay(from)+' — '+displayDay(periodEnd(to,index.type)):'Нет выбранных периодов')+'. Группы общие для всех подразделений.';
  if(mode==='unused'){
    const groups=searchNames(result.groups.filter(g=>g.absent),search,g=>g.name,g=>g.works);
    extendedState.groupAuditPage=updatePager('groupAudit',extendedState.groupAuditPage,groups.length);
    if(!groups.length){empty(root,'Таких групп по выбранным условиям нет.');return;}
    const status=result.complete?'Нет выполнений в выбранных отчётах':'Не встречается в доступных; есть пропуски';
    const rows=groups.slice(extendedState.groupAuditPage*25,(extendedState.groupAuditPage+1)*25).map(group=>{
      const button=elem('button',group.name,'text-button group-audit-open');button.addEventListener('click',()=>{
        if($('groupSearch').value){$('groupSearch').value='';renderGroups();}
        const details=[...$('groupList').querySelectorAll('details[data-group]')].find(x=>x.dataset.group===group.id);if(details){details.open=true;details.querySelector('summary').focus();details.scrollIntoView({block:'nearest',behavior:'smooth'});}
      });return [button,group.works.length,status];
    });
    makeTable(root,'count',caption,['Группа — открыть состав','Названий работ','Результат проверки'],rows,{title:'Группы без наблюдаемой активности',totalRow:false,csvMetric:'Состав групп',csvUnit:'число названий работ',csvRows:groups.map(g=>[g.name,g.works.length,status]),csvContext:context});
  }else{
    const works=searchNames(result.works.filter(work=>mode!=='ungrouped'||!work.group),search,work=>work.name,work=>[groupName(work.group)]);
    extendedState.groupAuditPage=updatePager('groupAudit',extendedState.groupAuditPage,works.length);
    if(!works.length){empty(root,'Названия по выбранным условиям не найдены.');return;}
    const rows=works.slice(extendedState.groupAuditPage*25,(extendedState.groupAuditPage+1)*25).map(work=>[work.name,workGroupSelect(work.name,work.group)]);
    makeTable(root,'count',caption,['Название услуги','Группа — ручной перенос'],rows,{title:'Проверка названий',totalRow:false,tableClass:'work-audit-table',csvMetric:'Состав групп',csvUnit:'названия услуг и групп',csvRows:works.map(x=>[x.name,groupName(x.group)]),csvContext:context});
  }
}

function wireExtendedAnalytics(){
  for(const id of ['categorySearch','workSearch','groupSearch','groupAuditSearch','regularitySearch','changesSearch']){
    $(id).title='Сначала начало названия, затем совпадения внутри, по алфавиту — при любой длине запроса.';
    $(id).setAttribute('aria-describedby','nameSearchHelp');
  }
  for(const [prefix,render] of [['usual',renderUsual],['regularity',renderRegularity],['groupAudit',renderGroupAudit],['work',renderWorkList],['quality',()=>renderQuality(false)],['contribution',()=>renderDashboard(false)],['changes',()=>renderChanges(false)]])
    pagerJumps.set(prefix,page=>{if(prefix==='changes')changeState.page=page;else extendedState[prefix+'Page']=page;render();});
  renderMultiFilter('usualMetrics',[['count','Количество'],['amount','Сумма'],['average',METRIC_CAPTIONS.average]],extendedState.usualMetrics,()=>renderUsual());
  for(const [panel,render] of [['usualPanel',renderUsual],['regularityPanel',renderRegularity],['groupAuditPanel',renderGroupAudit]])
    $(panel).addEventListener('toggle',()=>{if($(panel).open)render();});
  for(const [ids,render,field] of [[['usualPeriod','usualWindow','usualPercent'],renderUsual,'usualPage'],[['regularityStatus','regularityGap'],renderRegularity,'regularityPage'],[['groupAuditFrom','groupAuditTo','groupAuditMode'],renderGroupAudit,'groupAuditPage']])
    for(const id of ids)$(id).addEventListener('change',()=>{extendedState[field]=0;render();});
  for(const [id,render,field] of [['regularitySearch',renderRegularity,'regularityPage'],['groupAuditSearch',renderGroupAudit,'groupAuditPage']])
    $(id).addEventListener('input',()=>{extendedState[field]=0;render();});
  for(const [prefix,render] of [['usual',renderUsual],['regularity',renderRegularity],['groupAudit',renderGroupAudit],['work',renderWorkList]])
    for(const [suffix,delta] of [['Prev',-1],['Next',1]])$(prefix+suffix).addEventListener('click',()=>{extendedState[prefix+'Page']+=delta;render();});
  for(const id of ['comparisonScope','comparisonRangeStart','comparisonRangeEnd','structureBase','structureCurrent','structureMetric','structureLimit','structureScope'])
    $(id).addEventListener('change',()=>{
      if(id==='comparisonRangeStart'||id==='comparisonRangeEnd')clampDatePair('comparisonRangeStart','comparisonRangeEnd',id);
      extendedState.contributionPage=0;renderDashboard(false);
    });
  for(const id of ['qualitySource','qualityPeriod','qualityOrg','qualityType'])$(id).addEventListener('change',()=>{extendedState.qualityPage=0;renderQuality(id==='qualitySource');});
  for(const [prefix,field,render] of [['quality','qualityPage',()=>renderQuality(false)],['contribution','contributionPage',()=>renderDashboard(false)]]){
    $(prefix+'Prev').addEventListener('click',()=>{extendedState[field]--;render();});$(prefix+'Next').addEventListener('click',()=>{extendedState[field]++;render();});
  }
  $('closeAnalyticsDetails').addEventListener('click',()=>{$('analyticsDetails').hidden=true;});
}

function renderComparison(index=analyticsIndex()) {
  const orgMode=$('comparisonMode').value==='organizations',orgs=[...state.selectedOrganizations],metrics=chosenMetrics();
  $('periodComparisonFilters').hidden=orgMode;$('orgComparisonFilters').hidden=!orgMode;$('kpis').hidden=orgMode;
  $('comparisonCharts').hidden=!orgMode;$('comparisonDynamics').hidden=!orgMode;$('comparisonCoverage').hidden=false;
  const ranges=$('periodComparisonScope').value==='range';
  $('periodComparisonSingle').hidden=ranges;$('periodComparisonRanges').hidden=!ranges;
  selectFill('comparisonBaseOrg',orgs.map(x=>({value:x,label:x})),$('comparisonBaseOrg').value);
  renderContributions(index,orgs,metrics);
  $('analyticsDetails').hidden=true;
  if(orgMode){
    $('comparisonHelp').textContent='Общий интервал для всех подразделений. Разница относительно '+$('comparisonBaseOrg').value+
      '; процент — от модуля базы. При базе 0 процент не рассчитывается. Среднее = общая сумма / общее количество. Неполные данные — прочерк.';
    renderDepartmentComparison(index,orgs);return;
  }
  $('comparisonHelp').textContent='Второй интервал сравнивается с первым по суммарным показателям отмеченных работ. Даты общие для выбранных подразделений. Прочерк — неполные данные; при нулевой базе процент не рассчитывается.';
  const root=$('comparisonTable');root.replaceChildren();$('comparisonCharts').replaceChildren();$('comparisonCoverage').replaceChildren();
  const {before,after}=periodComparisonRanges(index,orgs,state.selectedCategories);
  const coverage=$('comparisonCoverage');
  const partialAmount=before.total.amountPartial||after.total.amountPartial;
  if(metrics.includes('amount')&&partialAmount)coverage.append(elem('p',PARTIAL_AMOUNT_NOTE,'warn small'));
  if(ranges||!before.complete||!after.complete){
    for(const [label,range] of [['Первый интервал',before],['Второй интервал',after]]){
      const n=range.periods.length,unit=periodUnit(index.type,n);
      coverage.append(elem('p',label+': '+rangeCaption(range)+' · '+n+' '+unit,'muted small'));
      for(const [org,item] of range.orgs)if(!item.complete)coverage.append(elem('p',label+' · '+org+': нет полного отчёта'+(item.missing.length?' за '+item.missing.map(displayDay).join(', '):'')+'. Пропуски не считаются нулём.','warn small'));
    }
    if(before.periods.length!==after.periods.length)coverage.append(elem('p','Интервалы разной длительности. Сравниваются общие суммы и количества, без пересчёта на один период.','warn small'));
    if(before.periods.length&&after.periods.length&&before.from<=after.periods.at(-1).end&&after.from<=before.periods.at(-1).end)
      coverage.append(elem('p','Интервалы пересекаются: общие отчётные периоды входят в каждый из сравниваемых итогов один раз.','warn small'));
  }
  renderKpis(after,before,new Set(orgs),metrics);
  if(!state.selectedCategories.size||!before.periods.length||!after.periods.length){empty(root,'Выберите периоды и работы для сравнения.');return;}
  const entries=comparisonEntries([before,after],state.selectedCategories);
  for(const metric of metrics){
    const rows=entries.map(entry=>{
      const key=entry?.key??null,old=rangeMetric(before,null,key,metric,true),now=rangeMetric(after,null,key,metric,true);
      return [entry?entry.name+(entry.kind==='group'?' (группа)':''):'Итого по выбранным работам',
        entry?formatMetric(old,metric):formatTotal(before.total,metric),entry?formatMetric(now,metric):formatTotal(after.total,metric),...differenceCells(now,old,metric)];
    });
    makeTable(root,metric,orgs.join(', '),['Работа / группа',rangeCaption(before),rangeCaption(after),'Разница','Изменение, %'],rows,{csvContext:[['Подразделения',orgs.join(', ')],['Первый интервал',rangeCaption(before)],['Второй интервал',rangeCaption(after)],['Число периодов',before.periods.length+' / '+after.periods.length],
      ...(metric==='amount'&&partialAmount?[['Суммы',PARTIAL_AMOUNT_NOTE]]:[])],csvRows:entries.map(entry=>{
      const key=entry?.key??null,old=rangeMetric(before,null,key,metric),now=rangeMetric(after,null,key,metric);
      return [entry?entry.name+(entry.kind==='group'?' (группа)':''):'Итого по выбранным работам',old,now,
        ...csvDifferences(rangeMetric(after,null,key,metric,true),rangeMetric(before,null,key,metric,true))];
    })});
  }
}
function toggleOverviewDates(){
  const isRange=$('overviewMode').value==='range';
  $('overviewSingle').hidden=isRange;
  $('overviewRange').hidden=!isRange;
}
function clampDatePair(startId,endId,changedId){
  const a=$(startId),b=$(endId);
  if(!a.value||!b.value||a.value<=b.value)return;
  if(changedId===startId)b.value=a.value;else a.value=b.value;
}
function overviewSnapshot(index,from,to,organizations){
  const current=aggregateReportRange(index,{from,to,organizations});
  const n=current.periods.length;
  const previous=n?aggregateReportRange(index,{
    from:shiftPeriod(index.type,from,-n),
    to:shiftPeriod(index.type,from,-1),
    organizations
  }):aggregateReportRange(index,{from:'',to:'',organizations});
  return {current,previous,drivers:current.complete&&previous.complete?analyzeContributions(previous,current):null};
}
function overviewDifference(current,previous,metric){
  if(current===null||previous===null)return 'Нет сопоставимой базы';
  const changed=changeMeasure(previous,current,0,0);
  if(changed.delta===0)return 'Без изменений';
  const direction=changed.delta>0?'▲':'▼';
  const amount=(changed.delta>0?'+':'')+formatMetric(changed.delta,metric);
  const percent=changed.percent===null?'процент не рассчитан':(changed.percent>0?'+':'')+fmtNumber(round(changed.percent,1),'count')+'%';
  return direction+' '+amount+' ('+percent+')';
}
function overviewTrendClass(current,previous){
  if(current===null||previous===null||!Number.isFinite(current)||!Number.isFinite(previous))return '';
  return numericChangeClass(current-previous);
}

function printReportTable(root,title,headings,rows){
  root.append(elem('h2',title));
  const table=elem('table'),thead=elem('thead'),header=elem('tr'),body=elem('tbody');
  for(const text of headings)header.append(elem('th',text));
  thead.append(header);table.append(thead);
  for(const values of rows){
    const tr=elem('tr');for(const value of values)tr.append(elem('td',String(value??'—')));
    body.append(tr);
  }
  table.append(body);root.append(table);
}
function buildPrintReport(){
  const root=$('printReport');root.replaceChildren();
  const index=analyticsIndex(),orgs=[...state.selectedOrganizations];
  const {current,previous,drivers}=overviewSnapshot(index,$('rangeStart').value,$('rangeEnd').value,orgs);
  root.append(elem('h1','Сводка выполненных работ'));
  const period=current.periods.length?(current.periods.length===1?displayPeriod(current.periods[0]):rangeCaption(current)):'Не выбран';
  root.append(elem('p','Период: '+period+' · Тип отчётов: '+periodScale(index.type)));
  root.append(elem('p','Подразделения: '+orgs.join(', ')));
  root.append(elem('p','Дата подготовки: '+new Date().toLocaleDateString('ru-RU')));
  if(!current.periods.length){root.append(elem('p','Нет отчётов за выбранный период.'));return;}
  const measures=[['Сумма работ','amount'],[METRIC_CAPTIONS.count,'count'],[METRIC_CAPTIONS.average,'average']];
  printReportTable(root,'Основные показатели',['Показатель','Текущий результат','Относительно предыдущего интервала'],
    measures.map(([label,key])=>[label,formatTotal(current.total,key),
      previous.complete?overviewDifference(comparableTotal(current.total,key),comparableTotal(previous.total,key),key):'Нет сопоставимого полного периода']));
  if(!current.complete)root.append(elem('p','ВНИМАНИЕ: отчёты некоторых выбранных подразделений неполны. Итоговые значения недоступны или несопоставимы.'));
  if(current.total.amountPartial||previous.total.amountPartial||[...current.orgs.values()].some(item=>item.amountPartial))
    root.append(elem('p',PARTIAL_AMOUNT_NOTE));
  const sourceWarnings=orgs.some(org=>current.orgs.get(org)?.available.some(r=>r.warnings?.length||r.issues?.length));
  if(sourceWarnings)root.append(elem('p','В исходных Excel есть замечания; результаты рассчитаны по распознанной детализации. Перед использованием проверьте раздел «Контроль качества данных».'));
  printReportTable(root,'По подразделениям',['Подразделение','Сумма','Количество'],
    orgs.map(org=>{
      const item=current.orgs.get(org);
      return [org,item?.complete?formatTotal(item,'amount'):'Нет полного отчёта',
        item?.complete?formatMetric(item.count,'count'):'Нет полного отчёта'];
    }));
  if(drivers?.complete){
    for(const [metric,label]of [['amount','Сумма'],['count','Количество']]){
      const entries=drivers.rows.filter(r=>Number.isFinite(r[metric]?.delta)&&r[metric].delta!==0)
        .sort((a,b)=>Math.abs(b[metric].delta)-Math.abs(a[metric].delta)).slice(0,5);
      if(entries.length)printReportTable(root,'Крупнейшие изменения: '+label,
        ['Услуга или группа','Было','Стало','Изменение'],
        entries.map(r=>[r.name+(r.kind==='group'?' (группа)':''),formatMetric(r[metric].base,metric),
          formatMetric(r[metric].current,metric),(r[metric].delta>0?'+':'')+formatMetric(r[metric].delta,metric)]));
    }
  }else root.append(elem('p','Причины изменений не рассчитаны: для сравнения нужны полные текущий и предыдущий интервалы.'));
  root.append(elem('p','Сводка сформирована локально. Группы учитываются без двойного подсчёта. Отсутствие отчёта не считается нулём. Рост показателя сам по себе не означает улучшение эффективности.'));
}

function renderOverview(index){
  const organizations=[...state.selectedOrganizations],
    from=$('rangeStart').value,to=$('rangeEnd').value,
    {current,previous,drivers}=overviewSnapshot(index,from,to,organizations),
    root=$('overviewKpis'),insights=$('overviewInsights'),
    departments=$('overviewOrganizations'),alerts=$('overviewAlerts');
  root.replaceChildren();insights.replaceChildren();departments.replaceChildren();alerts.replaceChildren();
  $('printSummary').disabled=!current.periods.length;
  $('overviewPeriodText').textContent=current.periods.length?
    (current.periods.length===1?displayPeriod(current.periods[0]):rangeCaption(current))+
    ' · '+organizations.join(', '):
    'Для выбранного масштаба пока нет корректных периодов.';
  const makeCard=(title,metric)=>{
    const value=comparableTotal(current.total,metric),previousValue=comparableTotal(previous.total,metric);
    const card=elem('div',null,'kpi');
    card.append(elem('span',title),elem('strong',formatTotal(current.total,metric)));
    card.append(elem('small',overviewDifference(value,previousValue,metric),overviewTrendClass(value,previousValue)));
    root.append(card);
  };
  makeCard('Сумма выполненных работ','amount');
  makeCard(METRIC_CAPTIONS.completed,'count');
  makeCard(METRIC_CAPTIONS.average,'average');
  const count=elem('div',null,'kpi');
  count.append(elem('span','Выбрано подразделений'),elem('strong',String(organizations.length)),
    elem('small','Из '+state.settings.orgNames.length+' подразделений'));
  root.append(count);
  if(!current.periods.length){
    alerts.append(elem('p','Загрузите отчёты и выберите один период или диапазон.','overview-alert warn'));
    insights.append(elem('p','Нет периодов для анализа.','muted small'));
    return;
  }
  for(const org of organizations){
    const item=current.orgs.get(org),line=elem('div',null,'overview-unit');
    line.append(elem('span',org));
    const value=item?.complete?
      formatTotal(item,'amount')+' · '+formatMetric(item.count,'count')+' работ':
      'Нет полного отчёта ('+(item?.available.length||0)+'/'+current.periods.length+')';
    line.append(elem('strong',value,item?.complete?'':'quality-bad'));departments.append(line);
  }
  if(current.total.amountPartial||previous.total.amountPartial||[...current.orgs.values()].some(item=>item.amountPartial))
    alerts.append(elem('p',PARTIAL_AMOUNT_NOTE,'overview-alert warn'));
  if(!current.complete){
    const missing=organizations.flatMap(org=>{
      const item=current.orgs.get(org);
      return (item?.missing||[]).map(start=>org+': '+displayPeriod({type:index.type,start,end:periodEnd(start,index.type)}));
    });
    alerts.append(elem('div','Неполные данные: '+missing.join('; ')+'. Итоги и сравнение не рассчитаны.','overview-alert warn'));
    insights.append(elem('p','Для выводов необходимы полные отчёты выбранных подразделений за весь период.','muted small'));
    return;
  }
  const sourceWarnings=organizations.some(org=>
    current.orgs.get(org)?.available.some(report=>(report.warnings||[]).length||(report.issues||[]).length));
  if(sourceWarnings){
    const warning=elem('div',null,'overview-alert warn');
    warning.append(elem('span','В исходных отчётах есть замечания. Суммы показаны по распознанной детализации; проверьте данные. '));
    const button=elem('button','Проверить данные','text-button');
    button.type='button';button.addEventListener('click',()=>document.querySelector('.tab[data-view="upload"]')?.click());
    warning.append(button);alerts.append(warning);
  }
  if(!previous.complete){
    const missing=organizations.flatMap(org=>(previous.orgs.get(org)?.missing||[]).map(start=>displayPeriod({type:index.type,start,end:periodEnd(start,index.type)})));
    insights.append(elem('p','Предыдущий интервал такой же длительности заполнен не полностью'+(missing.length?': '+[...new Set(missing)].join(', '):'')+'. Процентные изменения не оцениваются.','muted small'));
    return;
  }
  insights.append(elem('p','Сравнение с предыдущим '+(current.periods.length===1?'периодом':'диапазоном той же длительности')+'.','muted small'));
  for(const [metric,label] of [['amount','Сумма работ'],['count',METRIC_CAPTIONS.count]]){
    const val=comparableTotal(current.total,metric),old=comparableTotal(previous.total,metric);
    const line=elem('div',null,'overview-line');
    line.append(elem('strong',label+': '+overviewDifference(val,old,metric),overviewTrendClass(val,old)));
    insights.append(line);
  }
  if(drivers?.complete){
    const metric=state.selectedMetrics.has('amount')?'amount':'count';
    const sorted=drivers.rows.filter(x=>Number.isFinite(x[metric].delta)&&x[metric].delta!==0).sort((a,b)=>Math.abs(b[metric].delta)-Math.abs(a[metric].delta));
    for(const entry of sorted.slice(0,2)){
      const line=elem('div',null,'overview-line');
      const delta=entry[metric].delta;
      line.append(elem('strong',entry.name+(entry.kind==='group'?' (группа)':'')+': '+(delta>0?'+':'')+formatMetric(delta,metric),numericChangeClass(delta)));
      line.append(elem('small','Один из крупнейших вкладов в изменение '+(metric==='amount'?'суммы':'количества')));
      insights.append(line);
    }
  }
  if(!insights.children.length)insights.append(elem('p','Изменений не обнаружено.','muted small'));
}

function departmentTrendData(index,from,to,organizations,names=null){
  const periods=rangePeriods(index.type,from,to);
  const data=periods.map(period=>{
    const range=aggregateReportRange(index,{from:period.start,to:period.start,organizations,names});
    return new Map(organizations.map(org=>[org,{
      amount:rangeMetric(range,org,null,'amount',true),
      count:rangeMetric(range,org,null,'count'),
      average:rangeMetric(range,org,null,'average')
    }]));
  });
  return {periods,data};
}
function departmentMultiSeries(organizations,metrics,data){
  return organizations.flatMap((organization,orgIndex)=>metrics.map((metric,metricIndex)=>({
    organization,metric,metricIndex,orgIndex,
    label:organization+' · '+metricTitle(metric),
    values:data.map(period=>period.get(organization)?.[metric]??null)
  })));
}
function departmentMetricStyle(metric){
  // Значение не зависит от того, какие другие показатели отмечены.
  return {
    amount:{dash:null,barOpacity:1,lineName:'сплошная линия'},
    count:{dash:'8 4',barOpacity:.72,lineName:'штриховая линия'},
    average:{dash:'2 4',barOpacity:.48,lineName:'точечная линия'}
  }[metric]||{dash:null,barOpacity:1,lineName:'сплошная линия'};
}
function workSeriesColor(key){
  // Одно название и его внутренний work:/group: ключ должны иметь один цвет.
  // Группы сопоставляются с id, чтобы их цвет не менялся при переименовании.
  const raw=String(key);
  const group=!raw.startsWith('group:')&&!raw.startsWith('work:')?
    state.settings.groups.find(item=>item.name===raw):null;
  const identity=raw.startsWith('work:')||raw.startsWith('group:')?raw:
    group?'group:'+group.id:'work:'+raw;
  let hash=0;for(const character of identity)hash=(Math.imul(hash,31)+character.codePointAt(0))>>>0;
  return COLORS[(hash+4)%COLORS.length];
}
function visibleWorkColors(names){
  const assigned=new Map(),used=new Set();
  for(const name of [...names].sort()){
    let index=COLORS.indexOf(workSeriesColor(name));
    if(used.size<COLORS.length)while(used.has(COLORS[index]))index=(index+1)%COLORS.length;
    const color=COLORS[index];assigned.set(name,color);used.add(color);
  }
  return name=>assigned.get(name);
}
function chartCount(n,one,few,many){
  const v=n%100,last=n%10;
  return n+' '+(v>=11&&v<=14?many:last===1?one:last>=2&&last<=4?few:many);
}
function departmentChartTitle(organizations,metrics){
  return chartCount(organizations,'подразделение','подразделения','подразделений')+' · '+
    chartCount(metrics,'показатель','показателя','показателей')+' (% от максимума каждого показателя)';
}
function visibleDepartmentColors(organizations){
  const assigned=new Map(),used=new Set(),catalog=state.settings.orgNames;
  const position=name=>{const index=catalog.indexOf(name);return index<0?catalog.length+organizations.indexOf(name):index;};
  for(const name of [...organizations].sort((a,b)=>position(a)-position(b))){
    if(used.size===COLORS.length)used.clear();
    let index=position(name)%COLORS.length;
    while(used.has(index))index=(index+1)%COLORS.length;
    used.add(index);assigned.set(name,COLORS[index]);
  }
  return name=>assigned.get(name);
}
function departmentNumber(number,x,y){
  return svgEl('text',{x,y,'text-anchor':'middle',fill:'var(--text)',stroke:'var(--surface)','stroke-width':3,
    'paint-order':'stroke','pointer-events':'none','font-size':11,'font-weight':700},String(number));
}
let metricPatternId=0;
function metricMarker(metric,x,y,color){
  if(metric==='count')return svgEl('polygon',{points:[[x,y-5],[x+5,y+4],[x-5,y+4]].map(p=>p.join(',')).join(' '),fill:color});
  if(metric==='average')return svgEl('polygon',{points:[[x,y-5],[x+5,y],[x,y+5],[x-5,y]].map(p=>p.join(',')).join(' '),fill:color});
  return svgEl('circle',{cx:x,cy:y,r:4,fill:color});
}
function metricBarFill(svg,metric,color){
  if(metric==='amount')return color;
  const id='metric-pattern-'+(++metricPatternId),defs=svgEl('defs'),pattern=svgEl('pattern',{id,width:6,height:6,patternUnits:'userSpaceOnUse'});
  pattern.append(svgEl('rect',{width:6,height:6,fill:'var(--surface)'}));
  pattern.append(metric==='count'?svgEl('path',{d:'M-1 1L1 -1M0 6L6 0M5 7L7 5',stroke:color,'stroke-width':2}):svgEl('circle',{cx:3,cy:3,r:1.8,fill:color}));
  defs.append(pattern);svg.append(defs);return 'url(#'+id+')';
}
function departmentLegendSample(metric,color,bar,fill,number){
  const style=departmentMetricStyle(metric);
  const width=number?60:38;
  const svg=svgEl('svg',{viewBox:'0 0 '+width+' 16',width,height:16,'aria-hidden':'true',focusable:'false'});
  if(bar)svg.append(svgEl('rect',{x:3,y:2,width:30,height:12,fill:fill||color,stroke:color,'stroke-width':1}));
  else{
    const attrs={x1:1,y1:8,x2:37,y2:8,stroke:color,'stroke-width':3,'stroke-linecap':'butt'};
    if(style.dash)attrs['stroke-dasharray']=style.dash;
    svg.append(svgEl('line',attrs),metricMarker(metric,19,8,color));
  }
  if(number)svg.append(departmentNumber(number,49,12));
  return svg;
}
function departmentScaleMax(series){
  const result=new Map();
  for(const entry of series){
    let maximum=result.get(entry.metric)||0;
    for(const value of entry.values)if(Number.isFinite(value))maximum=Math.max(maximum,Math.abs(value));
    result.set(entry.metric,maximum);
  }
  return result;
}
// Разные единицы не наносятся на одну абсолютную ось: каждый показатель
// нормируется по своему максимальному по модулю значению; исходные числа сохраняются.
function drawDepartmentMultiChart(periods,organizations,metrics,data,root,options={}){
  chartViewports.set(root,chartViewport(root));
  chartRenders.set(root,()=>drawDepartmentMultiChart(periods,organizations,metrics,data,root,options));
  root.replaceChildren();
  const series=departmentMultiSeries(organizations,metrics,data);
  if(!periods.length||!series.length){empty(root,'Нет выбранных показателей или отчётных периодов');return;}
  const scales=departmentScaleMax(series),bar=state.chart==='bar',horizontal=bar&&options.orientation==='horizontal';
  const pageSize=12,page=horizontal?Math.min(Math.floor((periods.length-1)/pageSize),options.page||0):0;
  const start=page*pageSize,shown=horizontal?periods.slice(start,start+pageSize):periods;
  if(horizontal&&periods.length>pageSize&&window.unifiedChartPager)window.unifiedChartPager(root,'chart-periods',{
    index:page,size:pageSize,count:shown.length,total:periods.length,axis:'x',label:'Периоды горизонтальной диаграммы',
    go:index=>{options.page=index;drawDepartmentMultiChart(periods,organizations,metrics,data,root,options);}
  });
  const phone=window.matchMedia?.('(max-width:740px)').matches||false;
  const requestedHeight=options.chartHeight?.();
  const left=horizontal?155:phone?55:76,right=phone?15:28,top=27,bottom=horizontal?20:80;
  const barWidth=bar?options.barWidth?.():0,barHeight=barWidth||14,barRowHeight=Math.max(18,barHeight+4);
  const rowHeight=series.length*barRowHeight+22;
  const height=horizontal?top+shown.length*rowHeight+bottom:requestedHeight||(phone?325:370);
  const spacing=options.periodSpacing?.();
  const fixedWidth=!horizontal&&barWidth>0?Math.max(root.clientWidth,left+right+shown.length*Math.max(64,(barWidth+4)*series.length/.84)):
    !horizontal&&spacing>0?left+right+shown.length*Math.max(spacing,bar?series.length*(phone?16:19):0):0;
  const width=fixedWidth||(horizontal?Math.max(root.clientWidth||740,640):phone?Math.max(root.clientWidth||Math.max(240,innerWidth-64),left+right+periods.length*Math.max(84,bar?series.length*16:0)):
    Math.max(800,periods.length*Math.max(116,bar?series.length*19:116)));
  const usableW=width-left-right,usableH=height-top-bottom;
  const negative=series.some(entry=>entry.values.some(value=>Number.isFinite(value)&&value<0));
  const min=negative?-100:0,max=100,py=value=>top+usableH-(value-min)/(max-min)*usableH;
  const step=usableW/periods.length,px=i=>left+step*(i+.5);
  const svg=svgEl('svg',{viewBox:'0 0 '+width+' '+height,role:'img',
    'aria-label':'Сравнение подразделений и показателей. Шкала в процентах от максимума по каждому показателю'});
  svg.style.minWidth=width+'px';
  if(fixedWidth)svg.style.width=width+'px';
  if(!horizontal&&requestedHeight>0)svg.style.height=height+'px';
  const hx=value=>left+(value-min)/(max-min)*usableW;
  for(let i=0;i<=4;i++){
    const value=min+(max-min)*i/4,y=py(value),x=hx(value);
    svg.append(svgEl('line',{x1:horizontal?x:left,y1:horizontal?top:y,x2:horizontal?x:width-right,y2:horizontal?height-bottom:y,stroke:value===0?'var(--axis)':'var(--grid)'}));
    svg.append(svgEl('text',{x:horizontal?x:left-8,y:horizontal?16:y+4,'text-anchor':horizontal?'middle':'end',fill:'var(--plot-label)','font-size':11},fmtNumber(value,'count')+'%'));
  }
  const barSlot=barWidth>0?barWidth+4:step*.84/series.length;
  const barCenter=(i,index)=>px(i)+(index-(series.length-1)/2)*barSlot;
  shown.forEach((period,i)=>{
    if(horizontal){
      const label=svgEl('text',{x:8,y:top+i*rowHeight+14,'data-fixed-axis':'left',fill:'var(--plot-label)','font-size':11},displayPeriod(period));
      label.append(svgEl('title',{},displayPeriod(period)));svg.append(label);
    }
    if(series.every(entry=>entry.values[start+i]===null))
      svg.append(svgEl('text',{x:horizontal?left+5:px(i),y:horizontal?top+i*rowHeight+14:top+18,fill:'var(--warning)','font-size':11},'Нет данных'));
  });
  const seriesColor=visibleDepartmentColors(organizations),numbered=organizations.length>COLORS.length;
  const numbers=[],fills=[],gaps=new Set(chartTimelineGaps(periods).map(gap=>gap.nextIndex));
  const compactBars=bar&&options.continuous&&series.length*shown.length>1000&&
    typeof window.unifiedRoundedBarSegment==='function'&&typeof window.unifiedCompactHorizontalBars==='function';
  const cursorPoints=compactBars?[]:null;
  const radius=compactBars&&!horizontal?parseFloat(getComputedStyle(root).getPropertyValue('--radius-control'))||0:0;
  const periodLabels=shown.map(displayPeriod);
  const describe=({series:seriesIndex,index,value,normalized})=>{
    const entry=series[seriesIndex];
    return entry.label+' · '+periodLabels[index]+': '+fmtNumber(value,entry.metric)+
      ' (шкала: '+fmtNumber(normalized,'count')+'% от максимума показателя)';
  };
  series.forEach((entry,index)=>{
    const color=seriesColor(entry.organization),maximum=scales.get(entry.metric)||0;
    const style=departmentMetricStyle(entry.metric),dash=style.dash;
    const fill=bar?metricBarFill(svg,entry.metric,color):color;fills.push(fill);
    const paint={fill,stroke:color,'stroke-width':1},barSegments=[];
    let segment=[],needsNumber=numbered;
    const flush=()=>{
      if(segment.length>1){
        const attrs={points:segment.map(point=>point.join(',')).join(' '),fill:'none',stroke:color,'stroke-width':2.5,'class':'chart-series'};
        if(dash)attrs['stroke-dasharray']=dash;
        svg.append(svgEl('polyline',attrs));
      }
      segment=[];
    };
    shown.forEach((_,i)=>{
      const value=entry.values[start+i];if(gaps.has(start+i))flush();
      if(!Number.isFinite(value)){flush();return;}
      const normalized=maximum?value/maximum*100:0,y=py(normalized);
      let mark;
      if(bar){
        const w=barWidth||Math.max(1,barSlot-2);
        const rect=horizontal?{x:Math.min(hx(0),hx(normalized)),y:top+i*rowHeight+index*barRowHeight+3,
          width:Math.max(1,Math.abs(hx(normalized)-hx(0))),height:barHeight}:
          {x:barCenter(i,index)-w/2,y:Math.min(y,py(0)),width:w,height:Math.max(1,Math.abs(y-py(0)))};
        if(compactBars){
          cursorPoints.push({...rect,index:i,series:index,name:index,value,normalized,paint});
          if(!horizontal)barSegments.push(window.unifiedRoundedBarSegment(rect,radius));
        }else mark=svgEl('rect',{...rect,...paint});
      }else{
        // A small, consistent offset within the date keeps coincident values inspectable.
        const x=px(i)+(index-(series.length-1)/2)*Math.min(10,step*.7/series.length);
        segment.push([x,y]);mark=metricMarker(entry.metric,x,y,color);
      }
      if(needsNumber){
        // Match each series to the numbered legend on its first available mark.
        const x=bar?(horizontal?hx(normalized):barCenter(i,index)):segment.at(-1)[0];
        const tagY=horizontal?top+i*rowHeight+index*barRowHeight+barHeight:Math.max(12,y-7);
        numbers.push(departmentNumber(entry.orgIndex+1,x,tagY));needsNumber=false;
      }
      if(!mark)return;
      mark.dataset.chartTooltip=describe({series:index,index:i,value,normalized});
      mark.setAttribute('tabindex','0');mark.setAttribute('aria-label',mark.dataset.chartTooltip);
      mark.setAttribute('aria-describedby','chartTooltip');svg.append(mark);
    });
    flush();
    if(barSegments.length)svg.append(svgEl('path',{...paint,d:barSegments.join(' '),class:'chart-bar-series'}));
  });
  if(compactBars&&horizontal)window.unifiedCompactHorizontalBars(root,svg,cursorPoints,{left,top,groupHeight:rowHeight,describe});
  if(!horizontal&&options.continuous&&typeof window.unifiedPeriodCursor==='function')window.unifiedPeriodCursor(svg,{
    left,step,top,bottom:height-bottom,periodCount:shown.length,
    points:cursorPoints,bars:compactBars,seriesColor:index=>fills[index],describe,
    labelAt:index=>periodLabels[index],
    rowsAt:index=>series.map(entry=>({label:entry.label,value:fmtNumber(entry.values[start+index],entry.metric),
      color:seriesColor(entry.organization)}))
  });
  svg.append(...numbers);root.append(svg);
  if(!horizontal)drawChartPeriodLabels(svg,shown,px,step,height-49);
  const legend=elem('div',null,'chart-legend chart-legend--departments');
  legend.setAttribute('role','list');
  legend.setAttribute('aria-label','Обозначения подразделений и показателей');
  series.forEach((entry,index)=>{
    const label=entry.label,tag=elem('span');
    tag.title=label;tag.setAttribute('role','listitem');
    tag.append(departmentLegendSample(entry.metric,seriesColor(entry.organization),bar,fills[index],numbered?entry.orgIndex+1:null),elem('span',label));
    legend.append(tag);
  });
  root.append(legend);
  const scaleText=metrics.map(metric=>metricTitle(metric)+': 100% = '+(scales.get(metric)?
    fmtNumber(scales.get(metric),metric):'нет ненулевых значений')).join('; ');
  root.append(elem('p','На совместном графике каждый показатель нормирован отдельно: 100% — максимум по модулю для этого показателя. Это не процент роста. '+scaleText+'. Точные числа — в подсказках и таблице.','muted chart-scale-note'));
}
function renderDepartmentTrend(index,orgs,metrics){
  const charts=$('chartsContainer'),table=$('dataTable'),totals=$('chartOrgTotals');
  const from=$('rangeStart').value,to=$('rangeEnd').value;
  const organizations=[...orgs],selected=$('chartOrgScope').value==='selected';
  const names=selected?state.selectedCategories:null;
  charts.replaceChildren();table.replaceChildren();totals.replaceChildren();
  if(selected&&!names.size){
    empty(state.chart==='table'?table:charts,'Нет отмеченных работ. Выберите работы или группы в верхнем фильтре либо переключите на «Все выполненные работы».');
    return;
  }
  const {periods,data}=departmentTrendData(index,from,to,organizations,names);
  if(!periods.length){
    empty(state.chart==='table'?table:charts,'Выберите корректный диапазон дней, недель или месяцев для сравнения подразделений.');
    return;
  }
  if(state.chart==='table'){
    const series=departmentMultiSeries(organizations,metrics,data);
    const headers=page=>['Подразделение','Показатель',...page.map(displayPeriod)];
    const csvHeaders=headers(periods);
    renderPeriodTables(table,periods,(tables,page,offset)=>{
      const rows=series.map(entry=>[entry.organization,metricTitle(entry.metric),
        ...entry.values.slice(offset,offset+page.length).map(value=>formatMetric(value,entry.metric))]);
      makeTable(tables,'amount','По подразделениям · '+displayPeriod(periods[0])+' — '+displayPeriod(periods.at(-1)),
        headers(page),rows,{
          title:'Все выбранные показатели по подразделениям',totalRow:false,
          csvMetric:'Подразделения и показатели',
          csvUnit:'единицы указаны в столбце «Показатель»; пустое значение — нет полного отчёта',
          csvHeaders,csvRows:()=>series.map(entry=>[entry.organization,metricTitle(entry.metric),...entry.values])
        });
    });
  }else if(metrics.length>1&&$('chartSeriesLayout').value==='combined'){
    const section=elem('section',null,'metric-chart'),plot=elem('div',null,'metric-plot');
    section.append(elem('h3',departmentChartTitle(organizations.length,metrics.length)),plot);
    charts.append(section);drawDepartmentMultiChart(periods,organizations,metrics,data,plot);
  }else{
    for(const metric of metrics){
      const section=elem('section',null,'metric-chart'),plot=elem('div',null,'metric-plot');
      section.append(elem('h3',metricTitle(metric)+' по подразделениям'),plot);
      charts.append(section);
      drawChart(periods,new Set(organizations),metric,plot,{chart:state.chart,seriesType:'organizations',categories:organizations,data});
    }
  }
  const all=aggregateReportRange(index,{from,to,organizations,names});
  makeTable(totals,'amount','Итоги за '+displayPeriod(periods[0])+' — '+displayPeriod(periods.at(-1)),
    ['Подразделение',...metrics.map(metricTitle),'Полных периодов'],organizations.map(org=>{
      const item=all.orgs.get(org);
      return [org,...metrics.map(metric=>formatTotal(item,metric)),
        (item?.available.length||0)+' / '+periods.length];
    }),{
      title:'Итог по подразделениям за диапазон',totalRow:false,
      csvMetric:'Сравнение подразделений',
      csvUnit:'единицы суммы, количества и средней указаны в заголовках; полнота — число периодов',
      csvContext:metrics.includes('amount')&&[...all.orgs.values()].some(item=>item.amountPartial)
        ?[['Подразделения',organizations.join(', ')],['Суммы',PARTIAL_AMOUNT_NOTE]]:null,
      headerHelp:[
        'Название подразделения из верхнего фильтра.',
        ...metrics.map(metric=>'Итоговый показатель «'+metricTitle(metric)+'» по всем выбранным периодам. Если хотя бы один отчёт подразделения отсутствует, показан прочерк.'),
        'Сколько отчётных периодов подразделения загружено из общего выбранного диапазона. Пропуск отчёта не считается нулём.'
      ],
      csvRows:organizations.map(org=>{
        const item=all.orgs.get(org);
        return [org,...metrics.map(metric=>rangeMetric(all,org,null,metric)),(item?.available.length||0)+' / '+periods.length];
      })
    });
}
function renderDashboard(sync=true){
  if(sync)syncPeriods();
  const periods=currentTypeReports(),orgs=state.selectedOrganizations,byDepartments=$('chartBreakdown').value==='organizations';
  const metrics=byDepartments?['amount','count','average'].filter(metric=>state.chartMetrics.has(metric)):chosenMetrics();
  const from=$('rangeStart').value,to=$('rangeEnd').value;
  const filtered=periods.filter(r=>(!from||r.start>=from)&&(!to||r.start<=to));
  setCategories(periods);
  const charts=$('chartsContainer'),table=$('dataTable');
  charts.replaceChildren();table.replaceChildren();$('chartOrgTotals').replaceChildren();
  charts.hidden=state.chart==='table';table.hidden=state.chart!=='table';
  $('chartOrgScopeLabel').hidden=!byDepartments;
  $('chartMetricsWrap').hidden=!byDepartments;
  $('chartSeriesLayoutLabel').hidden=!byDepartments||metrics.length<2;
  const hint=$('chartComparisonHint'),guide=$('chartReadGuide');
  $('chartNotes').hidden=!byDepartments;
  hint.hidden=!byDepartments;
  guide.hidden=!byDepartments||state.chart==='table';
  if(byDepartments){
    const lineMeaning=metrics.map(metric=>metricTitle(metric).toLowerCase()+' — '+departmentMetricStyle(metric).lineName).join('; ');
    hint.replaceChildren(
      elem('strong','Как настроить'),
      elem('span','Подразделения выбираются в фильтре вверху страницы. Показатели этого графика выбираются независимо от фильтра «Показатели обзора и работ».')
    );
    const combined=metrics.length>1&&$('chartSeriesLayout').value==='combined';
    guide.replaceChildren(
      elem('strong',combined?'Как читать общий график: ':'Как читать графики: '),
      elem('span',combined?
        (state.chart==='line'?
          'Цвет обозначает подразделение. Тип линии: '+lineMeaning+'. Образцы линий — в легенде под графиком. Шкала в % от максимума каждого показателя, а не процент изменения.':
          'Цвет обозначает подразделение. Насыщенность столбца обозначает показатель; образец каждого — в легенде. Шкала в % от максимума своего показателя, а не процент изменения.'):
        'У каждого показателя своя шкала в исходных единицах. Цвет линии или столбца обозначает подразделение.')
    );
  }
  $('chartDescription').textContent=byDepartments?
    'Показатели подразделений за общий период. Настройки этого графика — ниже.':
    'Отмеченные работы и группы из общих фильтров.';
  const index=analyticsIndex();
  if(byDepartments)renderDepartmentTrend(index,orgs,metrics);
  else if(state.chart==='table')renderTable(orgs,metrics);
  else metrics.forEach(metric=>{
    const section=elem('section',null,'metric-chart');
    section.append(elem('h3',metric==='amount'?'Сумма по периодам':'Количество по периодам'));
    const plot=elem('div',null,'metric-plot');
    section.append(plot);charts.append(section);drawChart(filtered,orgs,metric,plot);
  });
  renderOverview(index);renderComparison(index);renderStructure(index);
  if($('usualPanel').open)renderUsual(index);
  if($('regularityPanel').open)renderRegularity(index);
  $('chartHelp').textContent=byDepartments?
    'Сравниваются '+orgs.size+' из '+state.settings.orgNames.length+' подразделений. Учитываются '+
      ($('chartOrgScope').value==='all'?'все выполненные работы.':'только отмеченные работы и группы.')+
      ' Прочерк в итогах — нет полного набора отчётов или не рассчитано среднее.':
    'Выбрано подразделений: '+orgs.size+' из '+state.settings.orgNames.length+
      '. '+(metrics.length===2?'Сумма и количество показаны отдельно.':'');
}
function ruPlural(number,one,few,many){
  const value=Math.abs(Math.trunc(number)),lastTwo=value%100,last=value%10;
  if(lastTwo>=11&&lastTwo<=14)return many;
  if(last===1)return one;
  if(last>=2&&last<=4)return few;
  return many;
}
// Monthly calendar: display helpers only; analytics and stored report shapes are unchanged.
let calendarYear=null,calendarSelectedMonth=null;
function calendarOrganizations(report){
  return [...new Set([...(report.organizations||[]),...(report.rows||[]).map(row=>row.organization)].filter(Boolean))];
}
function calendarNotices(report,organizations){
  const issues=collectQualityIssues([report],calendarOrganizations(report));
  if(report.sourceControlDate&&report.sourceControlDate!==report.start)issues.push({type:'source-period',reason:'Есть замечания к исходному кварталу или году. Контроль источника: '+displayDay(report.sourceControlDate)+'.'});
  for(const issue of report.sourceIssues||[])if(issue?.reason&&!issues.some(x=>x.reason===issue.reason))issues.push(issue);
  return issues;
}
function calendarDailyData(reports,organizations){
  const days=new Map(),byOrg=new Map(organizations.map(org=>[org,[]])),conflicts=new Set();
  for(const report of reports.filter(r=>r.type==='day')){
    for(const org of calendarOrganizations(report)){
      if(!byOrg.has(org))byOrg.set(org,[]);
      byOrg.get(org).push(report);
    }
  }
  for(const list of byOrg.values()){
    list.sort((a,b)=>a.start.localeCompare(b.start));
    for(let i=0;i<list.length;i++)for(let j=i+1;j<list.length&&list[j].start<=list[i].end;j++){
      conflicts.add(list[i]);conflicts.add(list[j]);
    }
  }
  for(const report of reports.filter(r=>r.type==='day')){
    if(!days.has(report.start))days.set(report.start,{date:report.start,reports:[],organizations:new Set(),count:0,amount:0,available:0,issues:[],conflict:false,complete:false});
    const day=days.get(report.start);day.reports.push(report);
    const orgs=calendarOrganizations(report);orgs.forEach(org=>day.organizations.add(org));
    day.issues.push(...calendarNotices(report,organizations));
    const valid=report.end===report.start&&Array.isArray(report.rows)&&report.rows.every(row=>Number.isFinite(row.count)&&(row.amount===null||Number.isFinite(row.amount)));
    if(!valid)day.issues.push({type:'invalid',reason:'Некорректная дата или значения дневного отчёта.'});
    if(conflicts.has(report)){day.conflict=true;continue;}
    if(!valid)continue;
    day.available++;for(const row of report.rows){day.count+=row.count;day.amount=addAmount(day.amount,row.amount);}
  }
  for(const day of days.values()){
    day.missingOrganizations=organizations.filter(org=>!day.organizations.has(org));
    day.error=day.conflict||day.missingOrganizations.length>0||day.issues.some(calendarSeriousIssue);
    day.complete=organizations.length>0&&!day.error&&day.available===day.reports.length;
    day.kind=day.error?'error':day.complete&&!day.issues.length?'complete':'warn';
  }
  return days;
}
function calendarSeriousIssue(issue){return issue.severity==='error'||['mismatch','invalid','skipped','empty-name','duplicate','overlap','missing'].includes(issue.type);}
function calendarMonthModel(reports,year,month,organizations,today=reportToday()){
  const start=String(year).padStart(4,'0')+'-'+String(month+1).padStart(2,'0')+'-01',end=lastDayOfMonth(start);
  const sources=reports.filter(r=>validReportDate(r.start)&&validReportDate(r.end)&&r.start<=end&&r.end>=start);
  const daily=calendarDailyData(sources,organizations),allDaily=reports.filter(r=>r.type==='day'&&validReportDate(r.start)&&validReportDate(r.end));
  const spans=[],legacySources=new Map();
  for(const report of allDaily){
    const span=report.sourceCoverage;
    if(span&&validReportDate(span.start)&&validReportDate(span.end)&&span.start<=report.start&&span.end>=report.end){spans.push(span);continue;}
    // Without declared coverage, infer internal gaps only within one identifiable source snapshot and sheet.
    const name=report.desktopSource||report.fileName;
    if(!name)continue;
    const key=JSON.stringify([report.desktopFolder||'',name,report.sheetName||'',report.desktopHash||report.desktopSignature||'',report.desktopRule||'']);
    const previous=legacySources.get(key);
    if(previous){if(report.start<previous.start)previous.start=report.start;if(report.end>previous.end)previous.end=report.end;}
    else legacySources.set(key,{start:report.start,end:report.end});
  }
  spans.push(...legacySources.values());
  const expected=date=>date<=today&&spans.some(span=>span.start<=date&&span.end>=date);
  let missing=0,loaded=0,count=0,amount=0,available=0,allComplete=true;
  for(let date=start;date<=end;date=addDays(date,1)){
    const day=daily.get(date);if(day){loaded++;count+=day.count;amount=addAmount(amount,day.amount);available+=day.available;}
    else if(expected(date))missing++;
    if(!day?.complete)allComplete=false;
  }
  const types=[...new Set(sources.map(r=>r.type))],issues=sources.flatMap(r=>calendarNotices(r,organizations));
  const monthly=sources.filter(r=>r.type==='month'),weekly=sources.filter(r=>r.type==='week');
  const exactMonthly=monthly.length===1&&monthly[0].start===start&&monthly[0].end===end&&organizations.length>0&&organizations.every(org=>calendarOrganizations(monthly[0]).includes(org));
  const incompleteSource=sources.some(r=>organizations.some(org=>!sources.some(other=>other.type===r.type&&other.start===r.start&&other.end===r.end&&calendarOrganizations(other).includes(org))));
  const periodConflicts=['month','week'].flatMap(type=>buildReportIndex(sources,[],{type,organizations}).issues);
  issues.push(...periodConflicts);
  const error=missing>0||[...daily.values()].some(day=>day.error)||issues.some(calendarSeriousIssue)||incompleteSource||periodConflicts.length>0;
  const proven=(allComplete&&loaded===Number(end.slice(8)))||exactMonthly;
  const kind=error?'error':types.length>1||issues.length?'warn':proven?'complete':sources.length?'warn':'missing';
  const label=error?'Ошибки или неполнота':kind==='complete'?'Полнота подтверждена':sources.length?'Полнота не подтверждена':'Нет загруженных данных';
  const monthlyTotals=monthly.length?aggregateReportRange(buildReportIndex(sources,[],{type:'month',organizations}),{from:start,to:start,organizations}).total:null;
  return {start,end,sources,daily,types,monthly,monthlyTotals,weekly,missing,loaded,count:available?count:null,amount:available?amount:null,available,issues,kind,label,expected};
}
function calendarQualityAction(report,sourceControl=false){
  const target=sourceControl?report.sourceControlDate:report.start;
  const action=elem('button',sourceControl?'Контроль итогов источника: '+displayDay(target):'Контроль качества: '+displayPeriod(report),'button secondary');action.type='button';
  action.addEventListener('click',()=>{
    $('qualitySource').value='saved';renderQuality(true);$('qualityPeriod').value=report.type+':'+target;renderQuality(false);
    $('qualityHeading').scrollIntoView({behavior:'smooth',block:'start'});
  });return action;
}
function calendarSourceDetails(report){
  const block=elem('section',null,'calendar-source');
  block.append(elem('strong',periodTitle(report.type)+' · '+displayPeriod(report)),
    elem('p','Excel: '+(report.fileName||report.sourceFile||'источник не сохранён')+' · Лист: '+(report.sheetName||'не указан')),
    elem('p','Подразделения ('+calendarOrganizations(report).length+'): '+calendarOrganizations(report).join(', ')),
    elem('p','Количество: '+fmtNumber(report.count??(report.rows||[]).reduce((n,row)=>n+row.count,0),'count')+' · Сумма: '+fmtNumber(report.amount??(report.rows||[]).reduce((n,row)=>addAmount(n,row.amount),0),'amount')));
  const issues=calendarNotices(report,state.settings.orgNames);
  block.append(elem('p',issues.length?'Замечания: '+issues.map(issue=>issue.reason).join('; '):'Замечаний не обнаружено.'));
  block.append(calendarQualityAction(report));
  if(report.sourceControlDate&&report.sourceControlDate!==report.start)block.append(calendarQualityAction(report,true));
  return block;
}
function calendarSourceList(reports,root){
  let offset=0;const more=elem('button','Показать ещё источники','button secondary');more.type='button';
  const next=()=>{more.remove();reports.slice(offset,offset+20).forEach(report=>root.append(calendarSourceDetails(report)));offset+=20;if(offset<reports.length)root.append(more);};
  more.addEventListener('click',next);next();
}
function renderCalendarDay(model,date,target){
  target.replaceChildren(elem('h4',displayDay(date)));
  const day=model.daily.get(date);
  if(!day){target.append(elem('p',model.expected(date)?'Дневной отчёт отсутствует. Это не нулевые показатели.':date>reportToday()?'Будущий день. Отчёт не ожидается.':'Дневной отчёт отсутствует; ожидаемое покрытие не подтверждено.'));
    if(model.weekly.length||model.monthly.length)target.append(elem('p','Недельные и месячные источники приведены отдельно ниже; их суммы по дням не распределяются.'));return;}
  target.append(elem('p',day.conflict?'Есть пересечение источников. Спорные отчёты исключены из дневных итогов.':'Количество по доступным источникам: '+fmtNumber(day.available?day.count:null,'count')+' · Сумма: '+fmtNumber(day.available?day.amount:null,'amount')),
    elem('p','Подразделения ('+day.organizations.size+'): '+[...day.organizations].join(', ')));
  if(day.missingOrganizations.length)target.append(elem('p','Нет данных подразделений: '+day.missingOrganizations.join(', ')));
  calendarSourceList(day.reports,target);
}
function renderCalendarMonth(model){
  const root=$('calendarDetails');root.replaceChildren(elem('h3',new Intl.DateTimeFormat('ru-RU',{month:'long',year:'numeric',timeZone:'UTC'}).format(new Date(model.start+'T12:00:00Z'))+' · '+model.label));
  const back=elem('button','Закрыть дни месяца','button secondary');back.type='button';back.addEventListener('click',()=>{calendarSelectedMonth=null;renderReportCalendar();$('reportCalendar').scrollIntoView({behavior:'smooth',block:'start'});});root.append(back);
  root.append(elem('p','Дневных отчётов: '+model.loaded+' · Подтверждённых пропусков: '+model.missing+'. Отсутствие отчёта отличается от нулевого показателя.'));
  const grid=elem('div',null,'calendar-day-grid');grid.setAttribute('aria-label','Дни месяца');
  ['Пн','Вт','Ср','Чт','Пт','Сб','Вс'].forEach(name=>grid.append(elem('span',name,'calendar-weekday')));
  const weekday=(new Date(model.start+'T12:00:00Z').getUTCDay()+6)%7;
  for(let i=0;i<weekday;i++){const blank=elem('span');blank.setAttribute('aria-hidden','true');grid.append(blank);}
  const detail=elem('div',null,'calendar-day-details');detail.setAttribute('aria-live','polite');
  for(let date=model.start;date<=model.end;date=addDays(date,1)){
    const day=model.daily.get(date),kind=day?.kind||(model.expected(date)?'error':'missing'),button=elem('button',null,'calendar-day calendar-'+kind);button.type='button';button.dataset.date=date;
    const status=day?day.conflict?'Конфликт':day.kind==='error'?'Ошибка / неполнота':day.issues.length?'Замечания':'Есть данные':model.expected(date)?'Нет отчёта':'Нет данных';
    const compactStatus=day?day.conflict?'Спор':day.kind==='error'?'Ошибка':day.issues.length?'Замеч.':'Есть':model.expected(date)?'Нет':'—';
    button.append(elem('strong',String(Number(date.slice(8)))),elem('small',compactStatus));
    if(day)button.append(elem('small','Кол.: '+fmtNumber(day.available?day.count:null,'count')),elem('small','Сум.: '+fmtNumber(day.available?day.amount:null,'amount')));
    button.setAttribute('aria-label',displayDay(date)+': '+status);button.setAttribute('aria-expanded','false');
    button.addEventListener('click',()=>{grid.querySelectorAll('button').forEach(node=>node.setAttribute('aria-expanded',String(node===button)));renderCalendarDay(model,date,detail);});grid.append(button);
  }
  root.append(grid,detail);
  for(const [title,reports] of [['Месячные источники',model.monthly],['Недельные источники',model.weekly]])if(reports.length){
    const disclosure=elem('details',null,'calendar-source-group');disclosure.append(elem('summary',title+' ('+reports.length+') — отдельно от дневных итогов'));
    const list=elem('div');disclosure.append(list);let loaded=false;
    disclosure.addEventListener('toggle',()=>{if(!disclosure.open||loaded)return;loaded=true;
      if(reports.some(r=>r.start<model.start||r.end>model.end))list.append(elem('p','Есть период, пересекающий границу месяца. Его сумма показана за весь исходный период и не распределяется по дням.'));
      calendarSourceList(reports,list);
    });root.append(disclosure);
  }
}
function renderReportCalendar(){
  const root=$('reportCalendar'),details=$('calendarDetails');if(!root)return;
  const reports=state.reports.filter(r=>validReportDate(r.start)&&validReportDate(r.end)&&r.start<=r.end);
  if(calendarYear===null){const newest=reports.map(r=>r.start).sort().at(-1);calendarYear=Number((newest||new Date().toISOString()).slice(0,4));}
  const type=$('calendarType').value,filtered=reports.filter(r=>type==='all'||r.type===type);
  const years=[...new Set([calendarYear-1,calendarYear,calendarYear+1,new Date().getFullYear(),...reports.map(report=>Number(report.start.slice(0,4)))])].filter(year=>year>=1&&year<=9998).sort((a,b)=>b-a);
  const yearSelect=$('calendarYearSelect');yearSelect.replaceChildren(...years.map(year=>{const option=elem('option',String(year));option.value=String(year);return option;}));yearSelect.value=String(calendarYear);
  root.replaceChildren();details.replaceChildren();$('calendarRange').textContent=calendarYear+' год';
  $('calendarPrev').disabled=calendarYear<=1;$('calendarNext').disabled=calendarYear>=9998;
  for(let month=0;month<12;month++){
    const model=calendarMonthModel(filtered,calendarYear,month,state.settings.orgNames),button=elem('button',null,'calendar-period calendar-'+model.kind);button.type='button';button.dataset.month=model.start.slice(0,7);
    button.append(elem('strong',new Intl.DateTimeFormat('ru-RU',{month:'long',timeZone:'UTC'}).format(new Date(model.start+'T12:00:00Z'))),elem('small',model.label),
      elem('small','Дней: '+model.loaded+' · Пропусков: '+model.missing),elem('small','Замечаний: '+model.issues.length),
      elem('small','Источники: '+(model.types.map(periodTitle).join(', ')||'нет')));
    if(model.available)button.append(elem('small',(model.kind==='complete'?'Дневные итоги: ':'Дневные, доступная часть: ')+fmtNumber(model.count,'count')+' · '+fmtNumber(model.amount,'amount')));
    if(model.monthlyTotals?.count!==null&&model.monthlyTotals?.count!==undefined)button.append(elem('small','Месячный источник отдельно: '+fmtNumber(model.monthlyTotals.count,'count')+' · '+fmtNumber(model.monthlyTotals.amount,'amount')));
    button.setAttribute('aria-expanded',String(calendarSelectedMonth===month));button.setAttribute('aria-controls','calendarDetails');
    button.addEventListener('click',()=>{calendarSelectedMonth=month;root.querySelectorAll('button').forEach(node=>node.setAttribute('aria-expanded',String(node===button)));renderCalendarMonth(model);$('calendarDetails').scrollIntoView({behavior:'smooth',block:'start'});});root.append(button);
    if(calendarSelectedMonth===month)renderCalendarMonth(model);
  }
}

let uploadedReportsPage=0;
function renderReports() {
  const root=$('reports');root.replaceChildren();$('reportCount').textContent=
    state.reports.length+' '+ruPlural(state.reports.length,'период','периода','периодов');
  const sorted=state.reports.slice().sort((a,b)=>b.start.localeCompare(a.start));
  if(!sorted.length){empty(root,'Отчёты ещё не загружены');return;}
  const pages=Math.ceil(sorted.length/50);uploadedReportsPage=Math.max(0,Math.min(pages-1,uploadedReportsPage));
  if(pages>1){
    const pager=elem('div',null,'calendar-report-pager'),previous=elem('button','← Назад','button secondary'),next=elem('button','Далее →','button secondary');
    previous.type=next.type='button';previous.disabled=uploadedReportsPage===0;next.disabled=uploadedReportsPage===pages-1;
    previous.addEventListener('click',()=>{uploadedReportsPage--;renderReports();});next.addEventListener('click',()=>{uploadedReportsPage++;renderReports();});
    const label=elem('label','Страница '),input=elem('input');input.type='number';input.min=1;input.max=pages;input.value=uploadedReportsPage+1;input.setAttribute('aria-label','Страница загруженных отчётов');
    input.addEventListener('change',()=>{const value=Number(input.value);if(Number.isInteger(value)){uploadedReportsPage=Math.max(0,Math.min(pages-1,value-1));renderReports();}});
    label.append(input,elem('span','из '+pages));pager.append(previous,label,next);root.append(pager);
  }
  sorted.slice(uploadedReportsPage*50,(uploadedReportsPage+1)*50).forEach(r=>{
    const row=elem('div',null,'report-row'),main=elem('div');
    main.append(elem('strong',displayPeriod(r)+' · '+periodTitle(r.type)));
    main.append(elem('small',r.organizations.join(', ')+' · '+r.rows.length+' '+ruPlural(r.rows.length,'запись','записи','записей')+
      ' · Сумма: '+fmtNumber(r.amount,'amount')));
    if(r.warnings?.length)main.append(elem('small','Есть замечания к данным: '+r.warnings.length,'warn'));
    const del=elem('button','Удалить отчёт','icon-button');del.title='Удалить из браузера отчёт за '+displayPeriod(r);
    del.addEventListener('click',async()=>{if(!await confirm('Удалить отчёт за '+displayPeriod(r)+'?'))return;
      try{await storeReports(state.reports.filter(x=>x.id!==r.id));state.selectionInitialized=false;renderAll();notice('Отчёт удалён.');}catch(err){notice(err.message,true);}});
    row.append(main,del);root.append(row);
  });
}

function distinctWorks() {
  const list=state.reports.flatMap(r=>r.rows.map(x=>x.work));
  for(const x of (state.settings.catalog||[]))list.push(x.work);
  return [...new Set(list)].sort((a,b)=>a.localeCompare(b,'ru'));
}
function renderWorkList() {
  const root=$('worksList');root.replaceChildren();
  const terms=normalized($('workSearch').value),all=[...new Set([...distinctWorks(),...state.selectedWorks])],filtered=searchNames(all,terms);
  // Keep selected works accessible without overriding an active search.
  const pinned=[...state.selectedWorks].filter(x=>typeof x==='string'&&x.trim());
  const pinnedSet=new Set(pinned);
  const ordered=terms?filtered:[...pinned,...filtered.filter(x=>!pinnedSet.has(x))];
  extendedState.workPage=updatePager('work',extendedState.workPage,ordered.length);
  const selectionCount=elem('p','Выбрано работ: '+state.selectedWorks.size,'muted small');root.append(selectionCount);
  ordered.slice(extendedState.workPage*25,(extendedState.workPage+1)*25).forEach(work=>{
    const row=elem('label',null,'work-row'),check=elem('input');check.type='checkbox';
    check.checked=state.selectedWorks.has(work);
    check.addEventListener('change',()=>{
      if(check.checked)state.selectedWorks.add(work);
      else state.selectedWorks.delete(work);
      selectionCount.textContent='Выбрано работ: '+state.selectedWorks.size;
    });
    row.append(check,elem('span',work));root.append(row);
  });
  if(!ordered.length)root.append(elem('p','Работы не найдены','muted small'));

}
function resetGroup() {
  extendedState.workPage=0;state.editingGroup=null;state.selectedWorks.clear();$('groupName').value='';$('workSearch').value='';renderWorkList();
}
// browser-only begin group-save
async function saveGroup() {
  const name=$('groupName').value.trim(),works=[...state.selectedWorks];
  if(!name||!works.length)throw Error('Введите имя группы и выберите минимум одну работу.');
  const other=state.settings.groups.filter(g=>g.id!==state.editingGroup).map(g=>({...g,works:g.works.filter(x=>!state.selectedWorks.has(x))})).filter(g=>g.works.length);
  const item={id:state.editingGroup||uuid(),name,works};
  if(other.some(g=>normalized(g.name)===normalized(name)))throw Error('Группа с таким названием уже существует');
  other.push(item);await saveSettings({...state.settings,groups:other});resetGroup();state.selectionInitialized=false;renderAll();notice('Группа сохранена.');
}
// browser-only end group-save

function remapCategorySelection(previousGroups) {
  const works=new Set();
  state.selectedCategories.forEach(name=>{
    const group=previousGroups.find(g=>g.name===name);
    if(group)group.works.forEach(work=>works.add(work));else works.add(name);
  });
  state.selectedCategories=new Set([...works].map(categoryOf));
}
// browser-only begin group-move
async function moveWork(work,targetId) {
  const old=state.settings.groups;
  if(targetId&&!old.some(g=>g.id===targetId))throw Error('Группа назначения не найдена');
  const next=old.map(g=>({...g,works:g.works.filter(x=>x!==work)}));
  if(targetId)next.find(g=>g.id===targetId).works.push(work);
  state.settings.groups=next.filter(g=>g.works.length);
  try {await saveSettings();}catch(err){state.settings.groups=old;throw err;}
  remapCategorySelection(old);
  // The manual editor must not retain a stale copy after an inline transfer.
  resetGroup();renderAll();
  notice(targetId?'Работа перенесена в выбранную группу.':'Работа исключена из группы. Исходные отчёты сохранены.');
}
// browser-only end group-move
function renderGroups() {
  renderGroupAudit();
  $('catalogStatus').textContent='В общем списке '+distinctWorks().length+' уникальных названий из отчётов и справочника.';
  renderWorkList();
  const root=$('groupList'),open=new Set([...root.querySelectorAll('details[open]')].map(x=>x.dataset.group));root.replaceChildren();
  const coverage=groupingCoverage();
  $('groupCoverage').textContent='Названий в группах: '+coverage.grouped+' из '+coverage.total+' · Без группы: '+coverage.ungrouped;
  const groups=searchNames(state.settings.groups,$('groupSearch').value,group=>group.name);
  $('groupSearchCount').textContent='Показано групп: '+groups.length+' из '+state.settings.groups.length;
  if(!state.settings.groups.length){empty(root,'Групп пока нет. Нажмите «Создать группу».');return;}
  if(!groups.length){empty(root,'Группы по этому запросу не найдены.');return;}
  groups.forEach(g=>{
    const details=elem('details',null,'group-details');details.dataset.group=g.id;details.open=open.has(g.id);
    const heading=elem('summary',g.name);heading.append(elem('small',new Set(g.works).size+' из '+coverage.total+' наименований'));details.append(heading);
    const actions=elem('div',null,'actions'),edit=elem('button','Изменить группу','icon-button'),del=elem('button','Удалить группу','icon-button');
    edit.addEventListener('click',()=>{
      $('groupEditor').open=true;extendedState.workPage=0;state.editingGroup=g.id;state.selectedWorks=new Set(g.works);$('groupName').value=g.name;$('workSearch').value='';renderWorkList();
      $('groupName').scrollIntoView({behavior:'smooth',block:'center'});$('groupName').focus();
    });
    del.addEventListener('click',async()=>{
      if(!await confirm('Удалить группу «'+g.name+'»? Исходные работы останутся.'))return;
      const old=state.settings.groups;state.settings.groups=old.filter(x=>x.id!==g.id);
      try{await saveSettings();remapCategorySelection(old);resetGroup();renderAll();}catch(err){state.settings.groups=old;notice(err.message,true);}
    });
    actions.append(edit,del);details.append(actions);
    // Build members on demand: opening a 5,000-work catalogue does not create thousands of selects.
    const members=elem('div',null,'group-members');let built=false;
    const build=()=>{
      if(built||!details.open)return;built=true;
      g.works.forEach(work=>{
        const row=elem('div',null,'group-member'),label=elem('label','Переместить в'),select=elem('select');
        select.setAttribute('aria-label','Группа для работы '+work);
        const none=elem('option','Без группы');none.value='';select.append(none);
        state.settings.groups.forEach(target=>{const option=elem('option',groupDisplayName(target.name));option.value=target.id;select.append(option);});select.value=g.id;
        select.addEventListener('change',async()=>{
          select.disabled=true;
          try{await moveWork(work,select.value);}catch(err){select.disabled=false;select.value=g.id;notice(err.message,true);}
        });
        label.append(select);row.append(elem('span',work),label);members.append(row);
      });
    };
    details.addEventListener('toggle',build);details.append(members);root.append(details);build();
  });
}
function renderOrganizations() {
  const root=$('organizationFields');root.replaceChildren();
  state.settings.orgNames.forEach((name,i)=>{
    const label=elem('label','Подразделение '+(i+1)),input=elem('input');
    input.value=name;input.dataset.org=i;label.append(input);root.append(label);
  });
  organizationDraftChanged();
  renderAnalysisFilters();
}
function organizationDraftChanged(){
  const changed=[...$('organizationFields').querySelectorAll('input')].some((input,i)=>input.value.trim()!==state.settings.orgNames[i]);
  $('saveOrganizations').disabled=!changed;
  $('organizationSaveStatus').textContent=changed?'Есть несохранённые изменения':'';
}
// browser-only begin organization-edit
async function saveOrganizations() {
  const names=[...$('organizationFields').querySelectorAll('input')].map(x=>x.value.trim());
  if(names.some(x=>!x)||new Set(names.map(normalized)).size!==4)throw Error('Нужны четыре непустых, разных названия подразделений.');
  const old=state.settings.orgNames;
  const renamed=state.reports.map(r=>({...r,rows:r.rows.map(x=>({...x,organization:names[old.indexOf(x.organization)]||x.organization})),
    organizations:r.organizations.map(x=>names[old.indexOf(x)]||x),
    ...(Array.isArray(r.issues)?{issues:r.issues.map(x=>x&&typeof x==='object'?{...x,organization:names[old.indexOf(x.organization)]||x.organization}:x)}:{}),
    totals:r.totals.map(x=>x.name?{...x,name:names[old.indexOf(x.name)]||x.name}:x)}));
  const nextSettings={...state.settings,orgNames:names,
    catalog:(state.settings.catalog||[]).map(x=>({...x,organization:names[old.indexOf(x.organization)]||x.organization}))};
  await storeAllData(renamed,nextSettings);
  state.selectedOrganizations=new Set(old.filter(x=>state.selectedOrganizations.has(x)).map(x=>names[old.indexOf(x)]));
  renderAll();$('organizationSaveStatus').textContent='Названия сохранены';notice('Названия подразделений сохранены.');
}
// browser-only end organization-edit
function downloadJson(name,obj) {
  const blob=new Blob([JSON.stringify(obj,null,2)],{type:'application/json;charset=utf-8'}),url=URL.createObjectURL(blob);
  const link=elem('a');link.href=url;link.download=name;document.body.append(link);link.click();link.remove();setTimeout(()=>URL.revokeObjectURL(url),1000);
}
async function readJsonFile(file,maxMiB=40) {
  if(!file) return null;
  if(file.size>maxMiB*1024*1024)throw Error('Файл больше допустимого лимита '+maxMiB+' МиБ');
  try{return JSON.parse(await file.text());}catch{throw Error('Не удалось прочитать JSON');}
}
function checkedGroups(groups) {
  if(!Array.isArray(groups))throw Error('Отсутствует массив groups');
  const used=new Set();
  return groups.map(g=>{
    if(!g||typeof g.name!=='string'||!g.name.trim()||!Array.isArray(g.works)||!g.works.length||g.works.some(w=>typeof w!=='string'))throw Error('Некорректная группа в JSON');
    const works=[...new Set(g.works.map(x=>x.trim()).filter(Boolean))];
    works.forEach(w=>{if(used.has(w))throw Error('Работа включена в две группы: '+w);used.add(w);});
    return {id:typeof g.id==='string'?g.id:uuid(),name:g.name.trim(),works};
  });
}
// browser-only begin json-import
async function importGroupFile(file) {
  const data=await readJsonFile(file,64);if(!data)return;
  if(data.format!=='work-groups' || data.version!==1)throw Error('Неизвестный формат настроек групп');
  const groups=checkedGroups(data.groups);
  if(!await confirm('Заменить текущие группы импортированными ('+groups.length+')?'))return;
  await saveSettings({...state.settings,groups});resetGroup();state.selectionInitialized=false;renderAll();notice('Группы импортированы.');
}
async function importBackupFile(file) {
  const data=await readJsonFile(file);if(!data)return;
  if(data.format!=='work-reports-backup'||data.version!==1||!Array.isArray(data.reports)||!data.settings||!Array.isArray(data.settings.orgNames)||data.settings.orgNames.length!==4)throw Error('Неверный формат резервной копии');
  const groups=checkedGroups(data.settings.groups||[]);
  if(!data.reports.every(r=>r&&typeof r.id==='string'&&REPORT_TYPES.includes(r.type)&&/^\d{4}-\d{2}-\d{2}$/.test(r.start)&&Array.isArray(r.rows)&&r.rows.every(x=>typeof x.work==='string'&&typeof x.organization==='string'&&Number.isFinite(x.count)&&(x.amount===null||Number.isFinite(x.amount)))))throw Error('В резервной копии обнаружены некорректные записи');
  if(!await confirm('Восстановить резервную копию? Все текущие отчёты и настройки будут заменены.'))return;
  const catalog=Array.isArray(data.settings.catalog)?data.settings.catalog.filter(x=>x && typeof x.organization==='string' && typeof x.work==='string'):[];
  const nextSettings={orgNames:data.settings.orgNames,groups,catalog};
  await storeAllData(data.reports,nextSettings);
  state.orgSelectionInitialized=false;state.selectionInitialized=false;resetGroup();renderAll();notice('Резервная копия восстановлена.');
}
// browser-only end json-import
// One calculation path for both change-analysis views; no stored-data mutations.
function changeMeasure(base,current,minimum,percentThreshold) {
  if(base===null||current===null)return {base,current,delta:null,percent:null,negative:false,smallBase:false,notable:false,significant:false};
  const delta=current-base;
  const percent=base===0?null:delta/Math.abs(base)*100;
  return {base,current,delta,percent,negative:base<0||current<0,
    smallBase:base===0||Math.abs(base)<minimum,
    notable:delta!==0&&(percent===null||Math.abs(percent)>=percentThreshold),
    significant:delta!==0&&Math.abs(delta)>=minimum&&(percent===null||Math.abs(percent)>=percentThreshold)};
}
function validReportDate(value) {
  return typeof value==='string'&&/^\d{4}-\d{2}-\d{2}$/.test(value)&&Number.isFinite(Date.parse(value+'T12:00:00Z'))&&
    reportDateString(new Date(value+'T12:00:00Z'))===value;
}
function reportIssue(type,reason,report=null,organization=null,row=null,extra={}) {
  return {type,reason,report,organization,row,period:report?{type:report.type,start:report.start,end:report.end}:null,...extra};
}
function buildReportIndex(reports,groups,{type,organizations}) {
  const result={type,periods:[],series:new Map(),issues:[],warnings:[]},warnings=new Set(),membership=new Map();
  const add=(kind,reason,report=null,org=null)=>{result.issues.push(reportIssue(kind,reason,report,org));warnings.add(reason);};
  for(const group of groups)for(const work of group.works)if(!membership.has(work))
    membership.set(work,{key:'group:'+group.id,name:group.name,kind:'group'});
  const candidates=new Map(organizations.map(org=>[org,[]])),periods=new Map();
  for(const report of reports){
    if(report.type!==type)continue;
    if(!validReportDate(report.start)||!validReportDate(report.end)||report.end!==periodEnd(report.start,type)||(type==='month'&&report.start.slice(8)!=='01')){
      add('invalid','Пропущен отчёт с некорректными границами периода: '+(report.start||'без даты'),report);continue;
    }
    if(!Array.isArray(report.rows)||!report.rows.every(x=>x&&typeof x.work==='string'&&Number.isFinite(x.count)&&(x.amount===null||Number.isFinite(x.amount)))){
      add('invalid','Некорректные строки отчёта за '+displayPeriod(report)+': отчёт исключён.',report);continue;
    }
    const present=new Set([...(report.organizations||[]),...report.rows.map(x=>x.organization)]);let relevant=false;
    for(const org of organizations)if(present.has(org)){candidates.get(org).push(report);relevant=true;}
    if(relevant)periods.set(report.start,{type,start:report.start,end:report.end});
  }
  result.periods=[...periods.values()].sort((a,b)=>a.start.localeCompare(b.start));
  for(const [org,list] of candidates){
    if(!list.length)warnings.add(org+': нет '+({day:'дневных',week:'недельных',month:'месячных'}[type]||'сопоставимых')+' отчётов. Сравнение неполное.');
    list.sort((a,b)=>a.start.localeCompare(b.start));const invalid=new Set();
    for(let i=0;i<list.length;i++)for(let j=i+1;j<list.length&&list[j].start<=list[i].end;j++){
      invalid.add(list[i]);invalid.add(list[j]);const kind=list[i].start===list[j].start&&list[i].end===list[j].end?'duplicate':'overlap';
      const reason=org+': перекрывающиеся отчёты или дубликаты за '+displayPeriod(list[i])+' и '+displayPeriod(list[j])+'. Не суммируются.';
      add(kind,reason,list[i],org);add(kind,reason,list[j],org);
    }
    const byPeriod=new Map();result.series.set(org,byPeriod);
    for(const report of list){
      if(invalid.has(report))continue;
      const values=new Map();
      for(const item of report.rows){
        if(item.organization!==org)continue;
        const descriptor=membership.get(item.work)||{key:'work:'+item.work,name:item.work,kind:'work'};
        if(!values.has(descriptor.key))values.set(descriptor.key,{...descriptor,count:0,amount:0,active:false});
        const value=values.get(descriptor.key);value.count+=item.count;mergeAmounts(value,item);value.active ||= item.count!==0||(item.amount!==null&&item.amount!==0);
      }
      byPeriod.set(report.start,{report,values});
    }
  }
  result.warnings=[...warnings];return result;
}
function rangePeriods(type,from,to) {
  if(!REPORT_TYPES.includes(type)||!validReportDate(from)||!validReportDate(to)||from>to||(type==='month'&&(from.slice(8)!=='01'||to.slice(8)!=='01')))return [];
  const periods=[];
  for(let date=from;date&&date<=to;date=shiftPeriod(type,date,1)){
    const end=periodEnd(date,type);
    if(!end)return [];
    periods.push({type,start:date,end});
  }
  // A shifted weekly endpoint is not a full sequence of calendar windows.
  return periods.at(-1)?.start===to?periods:[];
}
function mergeWorkValues(target,values,names=null) {
  for(const [key,value] of values){
    if(names&&!names.has(value.name))continue;
    if(!target.has(key))target.set(key,{key,name:value.name,kind:value.kind,count:0,amount:0});
    const total=target.get(key);total.count+=value.count;mergeAmounts(total,value);total.active ||= value.active===true;
  }
}
function valueTotals(values,keys=null) {
  const total={count:0,amount:0,knownAmount:null};
  for(const [key,value] of values){
    if(keys&&!keys.has(key))continue;
    total.count+=value.count;mergeAmounts(total,value);
  }
  const {count,amount,knownAmount}=total;
  const average=count>0&&amount!==null?amount/count:null;
  return amount===null&&knownAmount!==null
    ?{count,amount:knownAmount,average,amountPartial:true}:{count,amount,average};
}
function aggregateReportRange(index,{from,to,organizations,names=null}) {
  const periods=rangePeriods(index.type,from,to),by=new Map(),orgs=new Map(),issues=[];
  for(const org of organizations){
    const values=new Map(),missing=[],available=[];
    for(const period of periods){
      const entry=index.series.get(org)?.get(period.start);
      if(entry){mergeWorkValues(values,entry.values,names);available.push(entry.report);}
      else {missing.push(period.start);issues.push(reportIssue('missing',org+': отсутствует отчёт за '+displayPeriod(period),null,org,null,{period}));}
    }
    const complete=periods.length>0&&!missing.length,totals=valueTotals(values);
    orgs.set(org,{by:values,complete,missing,available,...(complete?totals:{count:null,amount:null,average:null})});
    mergeWorkValues(by,values);
  }
  const complete=periods.length>0&&organizations.length>0&&[...orgs.values()].every(x=>x.complete);
  return {type:index.type,from,to,periods,orgs,by,issues,complete,total:complete?valueTotals(by):{count:null,amount:null,average:null}};
}
function rangeMetric(range,organization,key,metric,requireCompleteAmount=false) {
  const scope=organization?range.orgs.get(organization):range;
  if(!scope?.complete)return null;
  if(key===null){
    const total=organization?scope:scope.total;
    return requireCompleteAmount?comparableTotal(total,metric):total[metric];
  }
  const value=scope.by.get(key)||{count:0,amount:0};
  return metric==='average'?(value.count>0&&value.amount!==null?value.amount/value.count:null):value[metric];
}
function shiftPeriod(type,start,steps){return type==='month'?addMonths(start,steps):addDays(start,steps*(type==='day'?1:7));}
function periodSamples(index,periods,organizations,names=null){
  return periods.map(period=>({...aggregateReportRange(index,{from:period.start,to:period.start,organizations,names}),period}));
}
function analysisEntries(index,names,groups=[]){
  const entries=new Map();
  for(const periods of index.series.values())for(const entry of periods.values())for(const [key,value] of entry.values)
    if(!names||names.has(value.name))entries.set(key,{key,name:value.name,kind:value.kind});
  if(names)for(const name of names)if(![...entries.values()].some(x=>x.name===name)){
    const group=groups.find(x=>x.name===name),key=group?'group:'+group.id:'work:'+name;
    entries.set(key,{key,name,kind:group?'group':'work'});
  }
  return [...entries.values()].sort((a,b)=>a.name.localeCompare(b.name,'ru'));
}
function analyzeUsual(index,{period,window:windowSize,organizations,names=null,percent=30,groups=[]}){
  const result={rows:[],used:0,missing:[],expected:windowSize,period,baselineFrom:null};
  if(![4,8].includes(windowSize)||!validReportDate(period)||!Number.isFinite(percent)||percent<0)return result;
  const baselineFrom=shiftPeriod(index.type,period,-windowSize),last=shiftPeriod(index.type,period,-1);
  const samples=periodSamples(index,rangePeriods(index.type,baselineFrom,last),organizations,names);
  const valid=samples.filter(x=>x.complete),current=aggregateReportRange(index,{from:period,to:period,organizations,names});
  result.used=valid.length;result.missing=samples.filter(x=>!x.complete).map(x=>x.period.start);result.baselineFrom=baselineFrom;
  const total=new Map();for(const sample of valid)mergeWorkValues(total,sample.by);
  const means=valueTotals(total);
  for(const entry of [{key:null,name:'Итого по выбранным работам',kind:'total'},...analysisEntries(index,names,groups)]){
    const row={...entry};
    for(const metric of ['count','amount','average']){
      const aggregate=entry.key===null?means:(total.get(entry.key)||{count:0,amount:0});
      const baseValue=comparableTotal(aggregate,metric);
      const base=!valid.length?null:metric==='average'?(entry.key===null?means.average:
        aggregate.count>0&&aggregate.amount!==null?aggregate.amount/aggregate.count:null):baseValue===null?null:baseValue/valid.length;
      const now=rangeMetric(current,null,entry.key,metric,true),delta=base===null||now===null?null:now-base;
      const change=delta===null?null:changeMeasure(base,now,0,percent);
      let status='normal';
      if(valid.length<2||base===null||now===null)status='insufficient';
      else if(delta!==0&&(base===0||Math.abs(change.percent)>=percent))status=delta>0?'high':'low';
      row[metric]={base,current:now,delta,percent:change?.percent??null,status};
    }
    result.rows.push(row);
  }
  return result;
}
function analyzeRegularity(index,{from,to,organizations,names=null,longGap=4,groups=[]}){
  const periods=rangePeriods(index.type,from,to),result={rows:[],used:0,expected:periods.length,missing:[],previousUsed:0};
  if(!periods.length||![4,8].includes(longGap))return result;
  const samples=periodSamples(index,periods,organizations,names),valid=samples.filter(x=>x.complete);
  const previous=periodSamples(index,rangePeriods(index.type,shiftPeriod(index.type,from,-periods.length),shiftPeriod(index.type,from,-1)),organizations,names).filter(x=>x.complete);
  result.used=valid.length;result.previousUsed=previous.length;result.missing=samples.filter(x=>!x.complete).map(x=>x.period.start);
  const earliest=index.periods[0]?.start||from,historyPeriods=[];
  for(let start=to;start>=earliest;start=shiftPeriod(index.type,start,-1))historyPeriods.push({type:index.type,start,end:periodEnd(start,index.type)});
  // First/last observations use actual report starts, including valid shifted weeks and partial positive evidence.
  const observations=periodSamples(index,index.periods.filter(period=>period.start<=to),organizations,names);
  const byStart=new Map(observations.map(sample=>[sample.period.start,sample]));
  const history=historyPeriods.reverse().map(period=>byStart.get(period.start)||periodSamples(index,[period],organizations,names)[0]);
  const active=(sample,key)=>sample.complete&&sample.by.get(key)?.active===true;
  for(const entry of analysisEntries(index,names,groups)){
    const seen=observations.filter(x=>x.by.get(entry.key)?.active===true),hits=valid.filter(x=>active(x,entry.key)).length,oldHits=previous.filter(x=>active(x,entry.key)).length;
    const frequency=valid.length?hits/valid.length*100:null,oldFrequency=previous.length?oldHits/previous.length*100:null;
    const first=seen[0]?.period.start||null,last=seen.at(-1)?.period.start||null,statuses=[];let trailing=0;
    for(let i=history.length-1;i>=0;i--){if(!history[i].complete||active(history[i],entry.key))break;trailing++;}
    if(valid.length>=2&&frequency>=75)statuses.push('frequent');
    if(valid.length>=4&&hits>0&&frequency<=25)statuses.push('rare');
    if(valid.length>=2&&previous.length>=2&&oldHits>=2&&hits>0&&frequency<=oldFrequency/2)statuses.push('rarer');
    if(hits===0&&valid.length===periods.length&&oldHits>0)statuses.push('disappeared');
    if(hits>0&&first>=from)statuses.push('new');
    if(last&&trailing>=longGap)statuses.push('dormant');
    if(!statuses.length)statuses.push(!valid.length?'unknown':hits?'occasional':result.missing.length?'uncertain':'absent');
    result.rows.push({...entry,hits,previousHits:oldHits,frequency,previousFrequency:oldFrequency,first,last,trailing:last?trailing:null,statuses});
  }
  return result;
}
function analyzeGroupAudit(index,groups,works,{from,to,organizations}){
  const range=aggregateReportRange(index,{from,to,organizations}),membership=new Map();
  for(const group of groups)for(const work of group.works)if(!membership.has(work))membership.set(work,group.id);
  const all=[...new Set([...works,...groups.flatMap(x=>x.works)])].sort((a,b)=>a.localeCompare(b,'ru'));
  return {complete:range.complete,periods:range.periods.length,missing:range.issues,
    works:all.map(name=>({name,group:membership.get(name)||''})),
    groups:groups.map(group=>({...group,absent:!range.by.get('group:'+group.id)?.active,complete:range.complete}))};
}
function analyticsCsv(rows){
  const cell=value=>{
    let text=value===null||value===undefined?'':typeof value==='number'?(Number.isFinite(value)?String(value).replace('.',','):''):String(value);
    // Spreadsheet formulas are text, including leading spaces/control characters. Numeric negatives stay numeric.
    if(typeof value!=='number'&&/^[\s\u0000-\u001f]*[=+\-@]/u.test(text))text="'"+text;
    return '"'+text.replace(/"/g,'""')+'"';
  };
  return '\ufeff'+rows.map(row=>row.map(cell).join(';')).join('\r\n')+'\r\n';
}
function metricUnit(metric){return metric==='amount'?'денежные единицы исходного отчёта':metric==='average'?'денежные единицы / единица количества':'единицы количества исходного отчёта';}
function csvDifferences(now,base){
  if(now===null||base===null)return [null,null];
  const change=changeMeasure(base,now,0,0);return [change.delta,change.percent];
}
function csvDisplayCell(value,column){
  if(value?.nodeType)return value.textContent;
  if(column>0&&typeof value==='string'){
    const clean=value.replace(/[\u00a0\u202f ]/g,'');
    if(/^[+\-]?\d+(?:,\d+)?(?:%|п\.п\.)?$/.test(clean))return Number(clean.replace(',','.').replace(/%|п\.п\./g,''));
    if(value==='—')return null;
  }
  return value;
}
function tableCsvButton(root,title,metric,caption,headers,rows,context=null,unit=metricUnit(metric)){
  const button=elem('button','Скачать таблицу CSV','button secondary table-export');button.hidden=Boolean(window.unifiedOriginal);button.type='button';button.title='Скачать все строки этой таблицы с применёнными фильтрами в файл, который можно открыть в Excel';button.setAttribute('aria-label','Скачать таблицу CSV: '+title);
  button.addEventListener('click',()=>{
    const metadata=[['Раздел',title],['Показатель',metricTitle(metric)],['Единицы',unit],['Условия',caption],
      ...(context||[['Подразделения',[...state.selectedOrganizations].join(', ')]])];
    const csvRows=typeof rows==='function'?rows():rows;
    const blob=new Blob([analyticsCsv([...metadata,[],headers,...csvRows.map(row=>row.map(csvDisplayCell))])],{type:'text/csv;charset=utf-8'}),url=URL.createObjectURL(blob);
    const link=elem('a');link.href=url;link.download='analysis-'+new Date().toISOString().slice(0,10)+'.csv';document.body.append(link);link.click();link.remove();setTimeout(()=>URL.revokeObjectURL(url),1000);
  });root.append(button);
}

function analyzeContributions(before,after) {
  const result={complete:before.complete&&after.complete,rows:[]};
  if(!result.complete)return result;
  for(const key of new Set([...before.by.keys(),...after.by.keys()])){
    const a=before.by.get(key),b=after.by.get(key),descriptor=a||b;
    result.rows.push({key,name:descriptor.name,kind:descriptor.kind,
      count:changeMeasure(a?.count||0,b?.count||0,0,0),amount:changeMeasure(a?a.amount:0,b?b.amount:0,0,0)});
  }
  for(const metric of ['count','amount']){
    const old=comparableTotal(before.total,metric),now=comparableTotal(after.total,metric);
    if(old===null||now===null){
      result[metric]={delta:null,sum:null,residual:null,reconciled:false};continue;
    }
    const delta=now-old,sum=result.rows.reduce((n,row)=>n+row[metric].delta,0),residual=delta-sum;
    const tolerance=Math.max(metric==='amount'?0.01:1e-6,Number.EPSILON*(Math.abs(old)+Math.abs(now))*16);
    result[metric]={delta,sum,residual,reconciled:Math.abs(residual)<=tolerance};
  }
  return result;
}
function analyzeStructure(before,after,metric,limit) {
  if(!after.complete)return {complete:false,rows:[],sharesValid:false};
  const safe=scope=>scope.complete&&comparableTotal(scope.total,metric)>0&&[...scope.by.values()].every(x=>x[metric]>=0);
  const sharesValid=safe(after),baseSharesValid=safe(before);
  const all=[...new Set([...after.by.keys(),...before.by.keys()])].map(key=>{
    const a=before.by.get(key),b=after.by.get(key),descriptor=b||a;
    return {key,name:descriptor.name,kind:descriptor.kind,current:b?b[metric]:0,base:before.complete?(a?a[metric]:0):null};
  }).sort((a,b)=>(sharesValid?b.current-a.current:Math.abs(b.current)-Math.abs(a.current))||a.name.localeCompare(b.name,'ru'));
  const rows=all.slice(0,limit),rest=all.slice(limit);
  if(rest.length)rows.push({key:null,name:'Остальные услуги ('+rest.length+')',other:true,current:rest.reduce((n,x)=>addAmount(n,x.current),0),base:before.complete?rest.reduce((n,x)=>addAmount(n,x.base),0):null});
  let cumulative=0;
  for(const row of rows){
    cumulative+=row.current;row.share=sharesValid?row.current/after.total[metric]*100:null;
    row.baseShare=baseSharesValid?row.base/before.total[metric]*100:null;
    row.cumulative=sharesValid?cumulative/after.total[metric]*100:null;
    row.shareChange=row.share!==null&&row.baseShare!==null?row.share-row.baseShare:null;
  }
  return {complete:true,rows,sharesValid,baseSharesValid,total:after.total[metric]};
}

const QUALITY_TYPES={mismatch:'Расхождение с итогами',invalid:'Некорректные значения',
  warning:'Предупреждение','empty-name':'Пустое название',skipped:'Пропущенные строки',missing:'Нет периода',duplicate:'Повторный период',overlap:'Пересечение периодов',import:'Замечание импорта'};
function collectQualityIssues(reports,organizations) {
  const result=[];
  for(const report of reports){
    const saved=Array.isArray(report.issues)?report.issues:[];
    const local=saved.filter(x=>x&&typeof x.reason==='string').map(x=>reportIssue(QUALITY_TYPES[x.type]?x.type:'import',x.reason,report,
      typeof x.organization==='string'?x.organization:null,Number.isInteger(x.row)&&x.row>0?x.row:null,
      {raw:Array.isArray(x.raw)?x.raw:null,expected:x.expected,actual:x.actual,skipped:!!x.skipped,
        cells:Array.isArray(x.cells)?x.cells.filter(cell=>typeof cell==='string'&&/^[A-Z]{1,3}[1-9]\d{0,5}$/.test(cell)).slice(0,3):[]}));
    for(const warning of report.warnings||[]){
      if(typeof warning!=='string'||saved.some(x=>x?.reason===warning))continue;
      if(saved.length&&/^Всего пропущено строк:/.test(warning))continue;
      const type=/не сошлись|не совпадает|расхожд/i.test(warning)?'mismatch':/пуст.*назван/i.test(warning)?'empty-name':
        /нет количества|не содержит оба|некоррект/i.test(warning)?'invalid':/пропущен|без распознанного/i.test(warning)?'skipped':'import';
      const org=organizations.find(org=>warning.startsWith('Не сошлись контрольные значения '+org+':')||warning.startsWith('Итог подразделения '+org+' '))||null;
      if(type==='mismatch'&&local.some(x=>x.type===type&&x.organization===org))continue;
      const match=warning.match(/строк(?:а|и|у|е)\s+(\d+)/i);
      local.push(reportIssue(type,warning,report,org,match?Number(match[1]):null,{skipped:/пропущен|без распознанного/i.test(warning)}));
    }
    for(const control of report.totals||[]){
      const org=control.type==='org'?control.name:null;
      const controlCells=Number.isInteger(report.sourceCol)&&Number.isInteger(control.row)?
        [excelCellRef(report.sourceCountCol??report.sourceCol+1,control.row),excelCellRef(report.sourceAmountCol??report.sourceCol+2,control.row)].filter(Boolean):[];
      const invalidControlCells=Number.isInteger(report.sourceCol)&&Number.isInteger(control.row)?
        [!Number.isFinite(control.count)?excelCellRef(report.sourceCountCol??report.sourceCol+1,control.row):null,
          !Number.isFinite(control.amount)?excelCellRef(report.sourceAmountCol??report.sourceCol+2,control.row):null].filter(Boolean):[];
      const rows=(report.rows||[]).filter(x=>!org||x.organization===org);
      const actual={count:rows.reduce((n,x)=>n+x.count,0),amount:rows.reduce((n,x)=>addAmount(n,x.amount),0)};
      if(!Number.isFinite(control.count)||!Number.isFinite(control.amount)){
        if(!local.some(x=>x.type==='invalid'&&x.organization===org))
          local.push(reportIssue('invalid','Контрольная строка не содержит корректных количества и суммы.',report,org,
            Number.isInteger(control.row)?control.row:null,{cells:invalidControlCells}));
      }else if(Math.abs(actual.count-control.count)>.001||actual.amount!==null&&Math.abs(actual.amount-control.amount)>.03){
        let issue=local.find(x=>x.type==='mismatch'&&x.organization===org);
        if(!issue){issue=reportIssue('mismatch','Детализация не совпадает с контрольным итогом Excel.',report,org,
          Number.isInteger(control.row)?control.row:null,{cells:controlCells});local.push(issue);}
        issue.expected={count:control.count,amount:control.amount};issue.actual=actual;
      }
    }
    if(report.hasMismatch&&!local.some(x=>x.type==='mismatch'))local.push(reportIssue('mismatch','Отчёт помечен как имеющий расхождения; подробности не сохранены.',report));
    result.push(...local);
  }
  for(const type of REPORT_TYPES){
    if(!reports.some(r=>r.type===type))continue;
    const index=buildReportIndex(reports,[],{type,organizations});result.push(...index.issues);
    const expected=new Map(index.periods.map(period=>[period.start,period]));
    for(let i=1;i<index.periods.length;i++){
      const previous=index.periods[i-1],current=index.periods[i];
      for(let start=addDays(previous.end,1);start<current.start;start=shiftPeriod(type,start,1))
        expected.set(start,{type,start,end:periodEnd(start,type)});
    }
    // Check actual report starts too: an offset last week must not erase gap diagnostics.
    for(const period of expected.values()){
      const range=aggregateReportRange(index,{from:period.start,to:period.start,organizations});
      result.push(...range.issues.filter(issue=>!index.issues.some(x=>x.organization===issue.organization&&x.period?.start===issue.period.start)));
    }
  }
  const seen=new Set();return result.filter(issue=>{
    const key=JSON.stringify([reports.indexOf(issue.report),issue.type,issue.organization,issue.row,issue.period?.type,issue.period?.start,issue.reason]);
    if(seen.has(key))return false;seen.add(key);return true;
  });
}

function analyzeWorkChanges(reports,groups,options) {
  const result={rows:[],warnings:[],series:new Map(),periods:[]};
  const warnings=new Set(),warn=text=>warnings.add(text);
  const {type,from,to,method,organizations,percent,minCount,minAmount}=options;
  if(!REPORT_TYPES.includes(type)||!['previous','range'].includes(method)||
    ![percent,minCount,minAmount].every(x=>Number.isFinite(x)&&x>=0)){
    result.warnings=['Проверьте тип периода, способ сравнения и неотрицательные числовые пороги.'];return result;
  }
  const validDate=validReportDate;
  if(!validDate(from)||!validDate(to)||from>to){result.warnings=['Выберите корректный диапазон: начало не позже конца.'];return result;}
  Object.assign(result,buildReportIndex(reports,groups,{type,organizations}));
  result.warnings.forEach(warn);const wanted=new Set(organizations);
  const currents=method==='previous'?[{type,start:to,end:periodEnd(to,type)}]:result.periods.filter(p=>p.start>=from&&p.start<=to);
  for(const currentPeriod of currents){
    const previousStart=shiftPeriod(type,currentPeriod.start,-1);
    if(!currentPeriod.end||!previousStart){warn('Соседний период выходит за допустимые границы календаря.');continue;}
    if(method==='range'&&previousStart<from)continue;
    const basePeriod={type,start:previousStart,end:periodEnd(previousStart,type)};
    for(const org of wanted){
      const byPeriod=result.series.get(org),base=byPeriod.get(previousStart),current=byPeriod.get(currentPeriod.start);
      if(!base||!current){
        warn(org+': нет сопоставимого отчёта за '+displayPeriod(!base?basePeriod:currentPeriod)+'. Пропуск не считается нулём.');continue;
      }
      // Seven-day windows with a shifted start must not appear adjacent.
      if(addDays(base.report.end,1)!==current.report.start){warn(org+': между периодами есть пропуск; сравнение исключено.');continue;}
      if(base.report.hasMismatch||current.report.hasMismatch||base.report.warnings?.length||current.report.warnings?.length)
        warn(org+': у исходных отчётов '+displayPeriod(basePeriod)+' / '+displayPeriod(currentPeriod)+' есть замечания импорта. Результаты требуют проверки.');
      const keys=new Set([...base.values.keys(),...current.values.keys()]);
      for(const key of keys){
        const a=base.values.get(key),b=current.values.get(key),descriptor=a||b;
        const before=a||{count:0,amount:0},after=b||{count:0,amount:0};
        const active=x=>x.count!==0||(x.amount!==null&&x.amount!==0);
        const status=!active(before)&&active(after)?'new':active(before)&&!active(after)?'gone':'existing';
        const oldAverage=before.count>0&&before.amount!==null?before.amount/before.count:null,newAverage=after.count>0&&after.amount!==null?after.amount/after.count:null;
        const average=oldAverage===null||newAverage===null?{base:oldAverage,current:newAverage,delta:null,percent:null}:
          changeMeasure(oldAverage,newAverage,0,percent);
        result.rows.push({key,name:descriptor.name,kind:descriptor.kind,org,basePeriod,currentPeriod,status,
          count:changeMeasure(before.count,after.count,minCount,percent),
          amount:changeMeasure(before.amount,after.amount,minAmount,percent),average});
      }
    }
  }
  if(!result.rows.length&&!warnings.size)warn('Недостаточно данных: нужны два соседних периода с отчётами выбранных подразделений.');
  result.warnings=[...warnings];return result;
}

const changeState={organizations:new Set(),metrics:new Set(['count','amount']),initialized:false,page:0,analysis:null};
function syncChangeFilters() {
  const names=state.settings.orgNames;
  changeState.organizations=new Set(names.filter(x=>changeState.organizations.has(x)));
  if(!changeState.initialized||!changeState.organizations.size){changeState.organizations=new Set(names);changeState.initialized=true;}
  const refresh=()=>{changeState.page=0;renderChanges(false);};
  renderMultiFilter('changesOrganizations',names.map(x=>[x,x]),changeState.organizations,refresh);
  renderMultiFilter('changesMetrics',[['count','Количество'],['amount','Сумма']],changeState.metrics,refresh);
  const periods=new Map(state.reports.filter(r=>r.type===$('changesType').value).map(r=>[r.start,r]));
  const opts=[...periods.values()].sort((a,b)=>a.start.localeCompare(b.start)).map(r=>({value:r.start,label:displayPeriod(r)}));
  selectFill('changesFrom',opts,$('changesFrom').value,opts[0]?.value);
  selectFill('changesTo',opts,$('changesTo').value,opts.at(-1)?.value);
}
function changeOptions() {
  const previous=$('changesMethod').value==='previous';
  return {type:$('changesType').value,method:$('changesMethod').value,
    from:previous?$('changesTo').value:$('changesFrom').value,to:$('changesTo').value,
    organizations:[...changeState.organizations],metrics:[...changeState.metrics],
    percent:number($('changesPercent').value),minCount:number($('changesCountMin').value),minAmount:number($('changesAmountMin').value)};
}
function changeRowClass(row,metrics) {
  const normal=metrics.some(m=>row[m].significant&&!row[m].smallBase);
  const small=!normal&&metrics.some(m=>row[m].smallBase&&row[m].notable);
  return {normal,small};
}
function changeDirection(row,metric) {
  const value=row[metric];
  if(value.delta===null)return 'Нет сопоставимой суммы';
  if(value.negative)return (value.delta>0?'↑ ':value.delta<0?'↓ ':'')+'Изменение с отрицательными значениями';
  if(row.status==='new')return 'Новая';
  if(row.status==='gone')return 'Нет выполнений';
  return value.delta>0?'↑ Рост':value.delta<0?'↓ Снижение':'Без изменений';
}
function changeMatches(row,metrics,filter) {
  if(filter==='new'||filter==='gone')return row.status===filter;
  if(filter==='small')return metrics.some(m=>row[m].smallBase&&row[m].delta!==0);
  if(filter==='negative')return metrics.some(m=>row[m].negative);
  if(filter==='unchanged')return metrics.every(m=>row[m].delta===0);
  if(filter==='significant-up'||filter==='significant-down')
    return metrics.some(m=>row[m].significant&&!row[m].smallBase&&!row[m].negative&&(filter==='significant-up'?row[m].delta>0:row[m].delta<0));
  if(filter==='up'||filter==='down')return metrics.some(m=>!row[m].negative&&(filter==='up'?row[m].delta>0:row[m].delta<0));
  return true;
}
function renderChangeSummary(rows,metrics) {
  const root=$('changesSummary');root.replaceChildren();
  const unique=items=>new Set(items.map(x=>JSON.stringify([x.org,x.key]))).size;
  const meaningful=(row,sign)=>metrics.some(m=>row[m].significant&&!row[m].smallBase&&!row[m].negative&&sign*row[m].delta>0);
  for(const [label,value,style] of [
    ['Значительно выросло',unique(rows.filter(x=>meaningful(x,1))),'numeric-rise'],
    ['Значительно снизилось',unique(rows.filter(x=>meaningful(x,-1))),'numeric-fall'],
    ['Новых услуг',unique(rows.filter(x=>x.status==='new')),''],
    ['Нет выполнений',unique(rows.filter(x=>x.status==='gone')),'']]){
    const card=elem('div',null,'kpi');card.append(elem('span',label),elem('strong',value,value>0?style:''));root.append(card);
  }
  for(const metric of metrics){
    const candidates=rows.filter(x=>Number.isFinite(x[metric].delta)&&x[metric].delta!==0);
    const top=candidates.reduce((best,x)=>!best||Math.abs(x[metric].delta)>Math.abs(best[metric].delta)?x:best,null);
    const card=elem('div',null,'kpi');card.append(elem('span','Наибольшее абсолютное изменение · '+(metric==='count'?'количество':'сумма')),
      elem('strong',top?(top[metric].delta>0?'+':'')+fmtNumber(top[metric].delta,metric):'—',
        top?numericChangeClass(top[metric].delta):''));
    if(top)card.append(elem('small',top.name+' · '+top.org+(top[metric].smallBase?' · малая база':'')+' · '+displayPeriod(top.basePeriod)+' / '+displayPeriod(top.currentPeriod)));
    root.append(card);
  }
}
function renderChangeWarnings(analysis,options,root) {
  root.replaceChildren();if(!analysis.warnings.length)return;
  const grouped=new Map();
  for(const text of analysis.warnings){
    const org=options.organizations.find(name=>text.startsWith(name+': '));
    const body=org?text.slice(org.length+2):text,key=(org?'org:':'plain:')+body;
    if(!grouped.has(key))grouped.set(key,{body,organizations:[]});
    if(org)grouped.get(key).organizations.push(org);
  }
  root.append(elem('strong',analysis.rows.length?'Часть данных требует проверки':'Недостаточно данных для сравнения','warn'));
  const current=analysis.periods.find(p=>p.start===options.to);
  if(options.method==='previous'&&current){
    const start=shiftPeriod(options.type,current.start,-1);
    if(start&&options.organizations.every(org=>!analysis.series.get(org)?.has(start))){
      root.append(elem('p','Выбран период '+displayPeriod(current)+'. Для сравнения нужен предыдущий период '+
        displayPeriod({type:options.type,start,end:periodEnd(start,options.type)})+
        '. Загрузите его или выберите более поздний период, для которого есть соседний отчёт.','small'));
    }
  }
  const list=elem('ul',null,'warning-list');
  for(const item of grouped.values())list.append(elem('li',(item.organizations.length?item.organizations.join(', ')+' — ':'')+item.body,'warn small'));
  if(grouped.size>4){list.tabIndex=0;list.setAttribute('aria-label','Все замечания к сравнению; список можно прокрутить');}
  root.append(list);
}
function renderChanges(sync=true) {
  if(sync){syncChangeFilters();changeState.page=0;}
  const previous=$('changesMethod').value==='previous';$('changesFromLabel').hidden=previous;$('changeDatePair').classList.toggle('single',previous);
  $('changesToText').textContent=previous?'Текущий период':'Конец диапазона';
  const options=changeOptions(),metrics=options.metrics;
  for(const item of $('changesSort').options)item.disabled=item.value.includes('-')&&!metrics.includes(item.value.split('-')[1]);
  if($('changesSort').selectedOptions[0]?.disabled)$('changesSort').value='significance-'+metrics[0];
  const analysis=analyzeWorkChanges(state.reports,state.settings.groups,options);changeState.analysis=analysis;
  $('changeDetails').hidden=true;
  renderChangeWarnings(analysis,options,$('changesWarnings'));
  const search=normalized($('changesSearch').value),direction=$('changesDirection').value;
  $('changesSort').disabled=Boolean(search);
  $('changesSort').title=search?'При поиске сначала показаны начала названий, затем совпадения внутри, по алфавиту. Очистите поиск для другой сортировки.':'';
  let rows=searchNames(analysis.rows.filter(row=>changeMatches(row,metrics,direction)),search,row=>row.name);
  renderChangeSummary(rows,metrics);
  const strong=$('changesMode').value==='strong';
  if(strong)rows=rows.filter(row=>{const c=changeRowClass(row,metrics);return c.normal||c.small;});
  const [sort,metric]=$('changesSort').value.split('-');
  const rankMetric=metric||metrics[0];
  const comparator=(a,b)=>{
    if(sort==='name')return a.name.localeCompare(b.name,'ru')||a.org.localeCompare(b.org,'ru');
    const score=row=>sort==='percent'?(row[rankMetric].percent===null?-Infinity:Math.abs(row[rankMetric].percent)):
      sort==='current'?row[rankMetric].current:Math.abs(row[rankMetric].delta);
    if(sort==='significance'){
      const tier=row=>row[rankMetric].significant&&!row[rankMetric].smallBase?1:0;
      const delta=tier(b)-tier(a);if(delta)return delta;
    }
    const order=score(b)-score(a);
    return (Number.isNaN(order)?0:order)||a.name.localeCompare(b.name,'ru')||a.currentPeriod.start.localeCompare(b.currentPeriod.start);
  };
  // Small bases have their own section; sorting applies inside each section.
  const isSmall=row=>changeRowClass(row,metrics).small||(!changeRowClass(row,metrics).normal&&metrics.every(m=>row[m].smallBase));
  const normal=rows.filter(row=>!isSmall(row)).sort(comparator),small=rows.filter(isSmall).sort(comparator);
  rows=search?searchNames(rows,search,row=>row.name):normal.concat(small);
  const pageSize=25;
  changeState.page=updatePager('changes',changeState.page,rows.length,pageSize);
  const page=rows.slice(changeState.page*pageSize,(changeState.page+1)*pageSize);

  const root=$('changesResults');root.replaceChildren();
  if(rows.length){
  const csvFrom=previous?shiftPeriod(options.type,options.to,-1):options.from;
  tableCsvButton(root,'Анализ изменений','Показатель указан в строке',
    (previous?'С предыдущим периодом':'Соседние периоды внутри диапазона')+'; '+displayDay(csvFrom)+' — '+displayDay(periodEnd(options.to,options.type)),
    ['Работа / группа','Подразделение','Базовый период','Текущий период','Показатель','Единицы','Было','Стало','Изменение','Изменение, %','Направление'],
    rows.flatMap(row=>metrics.map(metric=>[row.name+(row.kind==='group'?' (группа)':''),row.org,displayPeriod(row.basePeriod),displayPeriod(row.currentPeriod),metricTitle(metric),metricUnit(metric),row[metric].base,row[metric].current,row[metric].delta,row[metric].percent,changeDirection(row,metric)])),
    [['Подразделения',options.organizations.join(', ')],['Режим',$('changesMode').selectedOptions[0].textContent],['Поиск',$('changesSearch').value],['Направление',$('changesDirection').selectedOptions[0].textContent],['Пороги, % / количество / сумма',[options.percent,options.minCount,options.minAmount].join(' / ')]],'указаны в каждой строке');
  }
  if(!rows.length){empty(root,analysis.rows.length?'Нет записей по выбранным условиям. Выберите «Все работы», измените поиск или пороги.':'Нет сопоставимых данных. Проверьте периоды и замечания выше.');return;}
  const sections=search?[['Результаты поиска',page]]:[['Изменения',page.filter(row=>!isSmall(row))],['Малая база',page.filter(isSmall)]];
  for(const [label,items] of sections){
    if(!items.length)continue;
    const section=elem('section',null,'change-section');section.append(elem('h3',label));
    if(label==='Малая база')section.append(elem('p','Базовое значение меньше минимального абсолютного изменения либо равно нулю. Большой процент не означает большой объём.','muted small'));
    for(const metric of metrics)renderChangeTable(section,items,metric);
    root.append(section);
  }
}
function renderChangeTable(root,rows,metric) {
  const title=elem('h4',metric==='count'?'Количество · единицы исходного отчёта':'Сумма · единицы исходного отчёта');root.append(title);
  const scroll=elem('div',null,'table-scroll'),table=elem('table',null,'table changes-table'),head=elem('thead'),heading=elem('tr');
  ['Работа / группа и периоды','Было','Стало','Изменение','Изменение, %','Направление'].forEach(text=>{const th=elem('th',text);th.scope='col';heading.append(th);});
  head.append(heading);table.append(head);const body=elem('tbody');
  for(const row of rows){
    const tr=elem('tr'),name=elem('td'),button=elem('button',row.name,'text-button change-open');
    button.setAttribute('aria-controls','changeDetails');button.title='Открыть динамику: '+row.name;
    button.addEventListener('click',()=>openChangeDetails(row));
    name.append(button,elem('small',(row.kind==='group'?'Группа · ':'Работа · ')+row.org),
      elem('small','Было: '+displayPeriod(row.basePeriod)),elem('small','Стало: '+displayPeriod(row.currentPeriod)));tr.append(name);
    const value=row[metric];
    [fmtNumber(value.base,metric),fmtNumber(value.current,metric),(value.delta>0?'+':'')+fmtNumber(value.delta,metric),
      value.percent===null?'— (база 0)':(value.percent>0?'+':'')+fmtNumber(value.percent,'count')+'%'].forEach((text,i)=>{
      const cell=elem('td',text);
      if((i===2||i===3)&&value.delta!==0&&!(i===3&&value.percent===null))
        cell.className=numericChangeClass(value.delta);
      tr.append(cell);
    });
    const direction=elem('td',changeDirection(row,metric));
    if(value.smallBase&&value.delta!==0)direction.append(elem('small','Малая база'));
    direction.className=value.negative?'warn':numericChangeClass(value.delta);tr.append(direction);
    tr.addEventListener('click',event=>{if(!event.target.closest('button'))openChangeDetails(row);});body.append(tr);
  }
  table.append(body);scroll.append(table);root.append(scroll);
}
function openChangeDetails(row) {
  const root=$('changeDetails'),content=$('changeDetailContent');content.replaceChildren();root.hidden=false;
  $('changeDetailTitle').textContent=row.name+' · '+row.org;
  content.append(elem('p',displayPeriod(row.basePeriod)+' / '+displayPeriod(row.currentPeriod),'muted small'));
  if(row.amount.negative)content.append(elem('p','Есть отрицательные суммы или возвраты. Числовое изменение не означает рост или падение выручки. Процент рассчитан относительно модуля базы.','warn small'));
  const avg=row.average,format=value=>value===null?'—':fmtNumber(value,'amount');
  content.append(elem('h3',METRIC_CAPTIONS.perWork),
    elem('p','Было: '+format(avg.base)+' · Стало: '+format(avg.current)+' · Изменение: '+format(avg.delta)+' · '+(avg.percent===null?'Процент не рассчитан':fmtNumber(avg.percent,'count')+'%')),
    elem('p','Средняя сумма = сумма / количество. При количестве ≤ 0 среднее не рассчитывается.','muted small'));
  const entries=[...changeState.analysis.series.get(row.org).values()].sort((a,b)=>a.report.start.localeCompare(b.report.start));
  const periods=[],data=[];
  entries.forEach((entry,i)=>{
    const previous=entries[i-1];
    if(previous&&addDays(previous.report.end,1)!==entry.report.start){
      const start=addDays(previous.report.end,1);periods.push({type:entry.report.type,start,end:periodEnd(start,entry.report.type)});data.push(null);
    }
    periods.push(entry.report);data.push(new Map([[row.key,entry.values.get(row.key)||{count:0,amount:0}]]));
  });
  content.append(elem('p','Динамика по всем доступным периодам выбранного типа. Пропуски отчётов показаны разрывами, без нулей.','muted small'));
  for(const metric of changeState.metrics){
    const section=elem('section',null,'metric-chart');section.append(elem('h3',metric==='count'?'Количество':'Сумма'));
    const plot=elem('div',null,'metric-plot');section.append(plot);content.append(section);
    drawChart(periods,new Set([row.org]),metric,plot,{categories:[row.key],data,chart:'line',label:()=>row.name});
  }
  $('changeDetailTitle').focus({preventScroll:true});root.scrollIntoView({block:'nearest',behavior:'smooth'});
}
function wireChanges() {
  $('changesType').addEventListener('change',()=>{changeState.page=0;renderChanges();});
  for(const id of ['changesMethod','changesFrom','changesTo','changesMode','changesDirection','changesSort','changesPercent','changesCountMin','changesAmountMin'])
    $(id).addEventListener('change',()=>{changeState.page=0;renderChanges(false);});
  let searchTimer;
  $('changesSearch').addEventListener('input',()=>{clearTimeout(searchTimer);searchTimer=setTimeout(()=>{changeState.page=0;renderChanges(false);},150);});
  $('changesPrev').addEventListener('click',()=>{changeState.page--;renderChanges(false);});
  $('changesNext').addEventListener('click',()=>{changeState.page++;renderChanges(false);});
  $('closeChangeDetails').addEventListener('click',()=>{$('changeDetails').hidden=true;$('changesSearch').focus();});
}

function renderStorageModeInfo(){
  const target=$('storageModeInfo');if(!target)return;
  if(window.desktopAPI){
    target.textContent='Настольная версия: отчёты и настройки сохраняются в папке «Документы / Анализ работ» на диске, а не в IndexedDB. Нужны резервные копии.';
    return;
  }
  if(state.browserWriteBlock){target.textContent=state.browserWriteBlock;return;}
  if(state.db){target.textContent='Хранилище: IndexedDB этого браузера. Данные не синхронизируются с другими устройствами. Регулярно скачивайте резервную копию.';return;}
  target.textContent='Хранилище: запасной localStorage. Объём ограничен; при невозможности записи приложение покажет ошибку. Скачивайте резервные копии.';
}
function renderAll() {renderOrganizations();syncPeriods();renderDashboard(false);renderReports();renderReportCalendar();renderGroups();syncChangeFilters();renderQuality();renderStorageModeInfo();if($('changes').classList.contains('active'))renderChanges(false);}
const THEME_KEY='work-reports-theme-v1';
const DESIGN_KEY='work-reports-design-v1';
const PALETTE_KEY='work-reports-palette-v1';
const UI_SIZE_KEY='work-reports-ui-size-v1';
const UI_SIZES=['standard','large','xlarge'];
function uiSizePreference(value){return UI_SIZES.includes(value)?value:'standard';}
const APPEARANCE_PALETTES=['minimal','neon','glass','corporate','paper','industrial'];
const APPEARANCE_DESIGNS=['modern','classic','compact','neon','glass','corporate','paper','industrial'];
const APPEARANCE_PRESETS={minimal:'modern',neon:'neon',glass:'glass',corporate:'corporate',paper:'paper',industrial:'industrial'};
function appearancePreferences(savedTheme,savedPalette,savedDesign){
  const modes=['system','light','dark'],legacy=APPEARANCE_PALETTES.includes(savedTheme),hasPalette=APPEARANCE_PALETTES.includes(savedPalette);
  const theme=modes.includes(savedTheme)?savedTheme:legacy?(savedTheme==='neon'?'dark':'light'):'system';
  let palette=hasPalette?savedPalette:legacy?savedTheme:savedTheme==='dark'?'neon':'minimal';
  let design=APPEARANCE_DESIGNS.includes(savedDesign)?savedDesign:'modern';
  if(!hasPalette&&design==='industrial')palette='industrial';
  if(legacy&&design==='modern')design=APPEARANCE_PRESETS[savedTheme]||design;
  return {theme,palette,design,migrate:legacy||(!hasPalette&&(savedTheme!==null||savedDesign!==null))};
}
function initTheme() {
  const picker=$('themeToggle'),themeSelect=$('appearanceTheme'),paletteSelect=$('appearancePalette'),designSelect=$('appearanceDesign'),presetSelect=$('appearancePreset'),sizeSelect=$('appearanceSize');
  const system=window.matchMedia?window.matchMedia('(prefers-color-scheme: dark)'):null;
  let preferences=appearancePreferences(null,null,null),storageAvailable=true;
  try{preferences=appearancePreferences(localStorage.getItem(THEME_KEY),localStorage.getItem(PALETTE_KEY),localStorage.getItem(DESIGN_KEY));}
  catch{storageAvailable=false;}
  let {theme,palette,design}=preferences,size='standard';
  try{size=uiSizePreference(localStorage.getItem(UI_SIZE_KEY));}catch{storageAvailable=false;}
  const apply=()=>{
    const actual=theme==='system'?(system?.matches?'dark':'light'):theme;
    const designChanged=document.documentElement.dataset.design!==design;
    const sizeChanged=document.documentElement.dataset.uiSize!==size;
    document.documentElement.dataset.theme=actual;document.documentElement.dataset.palette=palette;document.documentElement.dataset.design=design;document.documentElement.dataset.uiSize=size;
    picker.value=theme;themeSelect.value=theme;paletteSelect.value=palette;designSelect.value=design;sizeSelect.value=size;
    presetSelect.value=APPEARANCE_PRESETS[palette]===design?palette:'custom';
    document.querySelector('meta[name="color-scheme"]').content=actual;
    document.querySelector('meta[name="theme-color"]').content=getComputedStyle(document.documentElement).getPropertyValue('--bg').trim();
    $('appearanceDescription').textContent='Тема: '+(theme==='system'?'как на устройстве ('+(actual==='dark'?'тёмная':'светлая')+')':themeSelect.selectedOptions[0].textContent.toLowerCase())+
      '. Палитра: '+paletteSelect.selectedOptions[0].textContent+'. Дизайн: '+designSelect.selectedOptions[0].textContent+'. Размер: '+sizeSelect.selectedOptions[0].textContent+'.';
    if(designChanged||sizeChanged)redrawCharts();
  };
  const save=()=>{
    const pairs=[[PALETTE_KEY,palette],[DESIGN_KEY,design],[THEME_KEY,theme],[UI_SIZE_KEY,size]];
    if(storageAvailable){
      try{for(const [key,value] of pairs)localStorage.setItem(key,value);return;}catch{storageAvailable=false;}
    }
    notice('Оформление изменено для этой вкладки. Браузер запретил запомнить выбор.',true);
  };
  apply();
  // Preserve reports and old keys. Write palette/design before converting the old combined theme value.
  if(preferences.migrate)save();
  for(const select of [picker,themeSelect])select.addEventListener('change',()=>{theme=select.value;apply();save();});
  paletteSelect.addEventListener('change',()=>{palette=paletteSelect.value;apply();save();});
  designSelect.addEventListener('change',()=>{design=designSelect.value;apply();save();});
  sizeSelect.addEventListener('change',()=>{size=uiSizePreference(sizeSelect.value);apply();save();});
  presetSelect.addEventListener('change',()=>{
    if(!APPEARANCE_PRESETS[presetSelect.value])return;
    palette=presetSelect.value;design=APPEARANCE_PRESETS[palette];apply();save();
  });
  const onSystemChange=()=>{if(theme==='system')apply();};
  if(system?.addEventListener)system.addEventListener('change',onSystemChange);
  else if(system?.addListener)system.addListener(onSystemChange);
}
function initChartTooltip() {
  const tooltip=elem('div',null,'chart-tooltip');tooltip.id='chartTooltip';tooltip.role='tooltip';tooltip.hidden=true;document.body.append(tooltip);
  const hide=()=>{tooltip.hidden=true;};
  const show=(mark,x,y)=>{
    tooltip.textContent=mark.dataset.chartTooltip;tooltip.hidden=false;
    const bounds=tooltip.getBoundingClientRect();
    tooltip.style.left=Math.max(12,Math.min(x+12,innerWidth-bounds.width-12))+'px';
    tooltip.style.top=Math.max(12,Math.min(y+12,innerHeight-bounds.height-12))+'px';
  };
  document.addEventListener('pointermove',event=>{
    const mark=event.target.closest?.('[data-chart-tooltip]');
    if(mark&&!mark.closest('svg[data-period-cursor]'))show(mark,event.clientX,event.clientY);else hide();
  });
  const showFocused=event=>{
    const mark=event.target.closest?.('[data-chart-tooltip]');
    if(mark){const bounds=mark.getBoundingClientRect();show(mark,bounds.x,bounds.y);}else hide();
  };
  document.addEventListener('focusin',showFocused);
  document.addEventListener('chart-point-change',showFocused);
  document.addEventListener('scroll',hide,true);
  document.addEventListener('keydown',event=>{if(event.key==='Escape')hide();});
  document.documentElement.addEventListener('pointerleave',hide);
}
const VIEW_KEY='work-reports-view-v1';
function selectView(view,remember=true){
  const tabs=[...document.querySelectorAll('.tabs .tab')],tab=tabs.find(node=>node.dataset.view===view);
  if(!tab||!$(view)?.classList.contains('view'))return false;
  const menu=$('managementNav'),returnFocus=menu.open&&menu.contains(document.activeElement);
  tabs.forEach(node=>{const active=node===tab;node.classList.toggle('active',active);if(active)node.setAttribute('aria-current','page');else node.removeAttribute('aria-current');});
  document.querySelectorAll('.view').forEach(node=>node.classList.toggle('active',node.id===view));
  $('managementToggle').classList.toggle('active',menu.contains(tab));
  menu.open=false;if(returnFocus)$('managementToggle').focus();
  if(remember)try{localStorage.setItem(VIEW_KEY,view);}catch{/* Navigation remains available when preferences cannot be stored. */}
  if(view==='changes')renderChanges();
  if(view==='upload')renderQuality();
  if(view==='groups')renderGroupAudit();
  redrawCharts();return true;
}
function restoreView(){
  let view='dashboard';try{view=localStorage.getItem(VIEW_KEY)||view;}catch{/* Use the initial analysis view when storage is unavailable. */}
  if(!selectView(view,false))selectView('dashboard',false);
}

// browser-only begin startup
function wire() {
  $('printSummary').addEventListener('click',()=>{
    try{buildPrintReport();$('printReport').hidden=false;window.print();}
    catch(err){notice('Не удалось подготовить сводку для печати: '+err.message,true);}
  });
  window.addEventListener('afterprint',()=>{$('printReport').hidden=true;});
  initTheme();
  initChartTooltip();
  let chartResize;
  window.addEventListener('resize',()=>{clearTimeout(chartResize);chartResize=setTimeout(()=>redrawCharts(document,true),100);});
  document.addEventListener('toggle',event=>{if(event.target.open&&event.target.querySelector('.metric-plot'))redrawCharts(event.target);},true);
  wireExtendedAnalytics();
  wireChanges();
  document.addEventListener('click',e=>{
    document.querySelectorAll('.multi-dropdown[open], #categoryFilter[open]').forEach(node=>{
      if(!node.contains(e.target))node.open=false;
    });
  });
  document.addEventListener('keydown',e=>{
    if(e.key==='Escape')document.querySelectorAll('.multi-dropdown[open], #categoryFilter[open]').forEach(node=>{
      node.open=false;node.querySelector('summary').focus();
    });
  });
  document.querySelectorAll('.tabs .tab').forEach(tab=>tab.addEventListener('click',()=>selectView(tab.dataset.view)));
  $('reportsShortcut').addEventListener('click',()=>selectView('upload'));
  document.addEventListener('click',event=>{if(!$('managementNav').contains(event.target))$('managementNav').open=false;});
  document.addEventListener('keydown',event=>{
    if(event.key==='Escape'&&$('managementNav').open){$('managementNav').open=false;$('managementToggle').focus();}
  });
  $('periodType').addEventListener('change',()=>{state.selectionInitialized=false;syncPeriods();renderDashboard(false);});
  // Фильтры подразделений и показателей обрабатываются через чекбоксы.
  ['basePeriod','currentPeriod','periodComparisonScope','comparisonMode','comparisonPeriod','comparisonBaseOrg'].forEach(id=>$(id).addEventListener('change',()=>{extendedState.contributionPage=0;renderDashboard(false);}));
  for(const [start,end] of [['baseRangeStart','baseRangeEnd'],['currentRangeStart','currentRangeEnd']])
    for(const id of [start,end])$(id).addEventListener('change',()=>{clampDatePair(start,end,id);extendedState.contributionPage=0;renderDashboard(false);});
  $('overviewMode').addEventListener('change',()=>{
    if($('overviewMode').value==='single'&&$('overviewPeriod').value){
      $('rangeStart').value=$('overviewPeriod').value;$('rangeEnd').value=$('overviewPeriod').value;
    }
    toggleOverviewDates();renderDashboard(false);
  });
  $('overviewPeriod').addEventListener('change',()=>{
    if($('overviewMode').value==='single'){
      $('rangeStart').value=$('overviewPeriod').value;$('rangeEnd').value=$('overviewPeriod').value;
    }
    renderDashboard(false);
  });
  for(const id of ['rangeStart','rangeEnd'])$(id).addEventListener('change',()=>{
    clampDatePair('rangeStart','rangeEnd',id);
    renderDashboard(false);
  });
  $('advancedAnalytics').addEventListener('toggle',()=>{
    const label=$('advancedAnalytics').querySelector('.details-toggle-text');
    if(label)label.textContent=$('advancedAnalytics').open?'Скрыть':'Открыть';
    if($('advancedAnalytics').open)redrawCharts($('advancedAnalytics'));
  });
  $('overviewShowComparison').addEventListener('click',()=>{
    const panel=$('advancedAnalytics');panel.open=true;
    if($('overviewMode').value==='range'){
      $('comparisonMode').value='organizations';
      $('comparisonScope').value='range';
      $('comparisonRangeStart').value=$('rangeStart').value;
      $('comparisonRangeEnd').value=$('rangeEnd').value;
    }else{
      const current=$('overviewPeriod').value,prior=shiftPeriod($('periodType').value,current,-1);
      if([...$('basePeriod').options].some(opt=>opt.value===prior)&&current){
        $('periodComparisonScope').value='single';
        $('comparisonMode').value='periods';$('basePeriod').value=prior;$('currentPeriod').value=current;
      }else{
        $('comparisonMode').value='organizations';
        $('comparisonScope').value='single';
        $('comparisonPeriod').value=current;
      }
    }
    renderDashboard(false);
    $('comparison').scrollIntoView({behavior:'smooth',block:'start'});
  });
  $('categorySearch').addEventListener('input',()=>renderDashboard(false));
  ['chartBreakdown','chartOrgScope','chartSeriesLayout'].forEach(id=>$(id).addEventListener('change',()=>renderDashboard(false)));
  document.querySelectorAll('[data-chart]').forEach(btn=>btn.addEventListener('click',()=>{
    state.chart=btn.dataset.chart;document.querySelectorAll('[data-chart]').forEach(b=>b.classList.toggle('active',b===btn));renderDashboard(false);
  }));
  $('selectAll').addEventListener('click',()=>{state.selectedCategories=new Set(categoryOrder(currentTypeReports(),new Set(state.settings.orgNames),rankMetric()));renderDashboard(false);});
  $('clearAll').addEventListener('click',()=>{state.selectedCategories.clear();renderDashboard(false);});
  $('selectTop').addEventListener('click',()=>{state.selectedCategories=new Set(categoryOrder(currentTypeReports(),state.selectedOrganizations,rankMetric()).slice(0,8));renderDashboard(false);});
  $('saveDailyFolderRule').addEventListener('click',async()=>{
    try{
      const source=state.folderImport;if(!source)throw Error('Сначала откройте файл из выбранной папки.');
      const options=dailyImportOptions();parseDailyWorkbook(state.workbook,options);await checkFolderImport();
      const rule={type:'day',start:options.year?options.year+'-01-01':'',sheet:'',format:'daily-wide',...options};delete rule.fileName;
      source.rule=await window.desktopAPI.setRule(source.name,rule);
      notice('Настройки файла сохранены. Данные ещё не сохранены: проверьте замечания и нажмите «Сохранить отчёты».');
    }catch(err){notice(err.message,true);}
  });
  $('importFormat').addEventListener('change',syncImportFormat);
  $('dailyYear').addEventListener('input',()=>{state.pending=[];$('saveImport').disabled=true;});
  $('importType').addEventListener('change',()=>{
    $('weekStartLabel').hidden=$('importType').value==='month';
    $('importDateCaption').textContent=$('importType').value==='day'?'Первый день':'Начало первой недели';
    $('monthStartLabel').hidden=$('importType').value!=='month';
    state.pending=[];$('saveImport').disabled=true;
    $('importPeriodDates').replaceChildren();renderImportDateFields();
  });
  ['importWeek','importMonth'].forEach(id=>$(id).addEventListener('change',()=>{state.pending=[];$('saveImport').disabled=true;renderImportDateFields();}));
  $('sheetSelect').addEventListener('change',()=>{
    state.pending=[];$('saveImport').disabled=true;$('importColumnMappings').replaceChildren();
    if($('importMappingMode').value==='manual')enableManualImport();
    else {$('importPeriodDates').replaceChildren();renderImportDateFields();}
  });
  $('calendarYearSelect').addEventListener('change',()=>{calendarYear=Number($('calendarYearSelect').value);calendarSelectedMonth=null;renderReportCalendar();});
  $('calendarType').addEventListener('change',()=>{renderReportCalendar();});
  $('calendarPrev').addEventListener('click',()=>{calendarYear=Math.max(1,(calendarYear||new Date().getFullYear())-1);calendarSelectedMonth=null;renderReportCalendar();});
  $('calendarNext').addEventListener('click',()=>{calendarYear=Math.min(9998,(calendarYear||new Date().getFullYear())+1);calendarSelectedMonth=null;renderReportCalendar();});

  $('importMappingMode').addEventListener('change',enableManualImport);
  $('addImportMapping').addEventListener('click',()=>{
    try{addImportMapping();renderImportDateFields();state.pending=[];$('saveImport').disabled=true;}catch(err){notice(err.message,true);}
  });
  $('excelFile').addEventListener('change',async(e)=>{
    const file=e.target.files?.[0];
    if(!file)return;
    resetWorkbookSelection();
    $('excelFileStatus').textContent='Загрузка файла…';
    try{
      await withExcelImport(async()=>selectWorkbook(await file.arrayBuffer(),file.name));
      const status=$('excelFileStatus');
      status.textContent='Файл загружен';
      status.title=file.name;
      e.target.title=file.name;
    }catch(err){
      resetWorkbookSelection();
      e.target.value='';
      notice(err.message,true);
    }
  });
  $('sampleBtn').addEventListener('click',()=>{$('excelFile').click();});
  $('inspectFile').addEventListener('click',async()=>{try{await inspectImport();}catch(err){notice(err.message,true);}});
  $('saveImport').addEventListener('click',async()=>{try{await saveImport();}catch(err){notice(err.message,true);}});
  $('workSearch').addEventListener('input',()=>{extendedState.workPage=0;renderWorkList();});
  $('groupSearch').addEventListener('input',renderGroups);
  $('createGroup').addEventListener('click',()=>{resetGroup();$('groupEditor').open=true;$('groupName').focus();});
  $('catalogFile').addEventListener('change',async e=>{
    try{await importCatalogFile(e.target.files?.[0]);}
    catch(err){notice(err.message,true);}
    e.target.value='';
  });
  $('saveGroup').addEventListener('click',async()=>{try{await saveGroup();}catch(err){notice(err.message,true);}});
  $('resetGroup').addEventListener('click',resetGroup);
  $('organizationFields').addEventListener('input',organizationDraftChanged);
  $('saveOrganizations').addEventListener('click',async()=>{try{await saveOrganizations();}catch(err){notice(err.message,true);}});
  $('exportGroups').addEventListener('click',()=>downloadJson('groups.json',{format:'work-groups',version:1,groups:state.settings.groups}));
  $('importGroups').addEventListener('change',async e=>{try{await importGroupFile(e.target.files?.[0]);}catch(err){notice(err.message,true);}e.target.value='';});
  $('exportBackup').addEventListener('click',()=>downloadJson('reports-backup.json',{format:'work-reports-backup',version:1,exportedAt:new Date().toISOString(),reports:state.reports,settings:state.settings}));
  $('importBackup').addEventListener('change',async e=>{try{await importBackupFile(e.target.files?.[0]);}catch(err){notice(err.message,true);}e.target.value='';});
  $('clearReports').addEventListener('click',async()=>{if(!await confirm(window.desktopAPI?
    'Удалить все сохранённые отчёты с диска компьютера?':'Безвозвратно удалить все отчёты из этого браузера?'))return;try{await storeReports([]);state.selectionInitialized=false;renderAll();notice('Отчёты удалены.');}catch(err){notice(err.message,true);}});
}
async function main(){
  wire();
  if(window.desktopAPI){
    try{await loadData();}
    catch(err){
      state.desktopBlocked=true;
      notice('Не удалось открыть данные настольной программы: '+err.message+
        '. Запись заблокирована во избежание потери данных.',true);
    }
    renderAll();restoreView();
    return;
  }
  const hasIndexedDb='indexedDB' in window;
  let db=null;
  try{
    db=hasIndexedDb?await openDb():null;
    await loadData(db);
    state.db=db;
    state.browserWriteBlock=null;
  }catch{
    db?.close();
    let unreadable=hasIndexedDb?'IndexedDB':'запасное хранилище браузера';
    if(hasIndexedDb){
      try{await loadData(null);}
      catch{unreadable='запасное хранилище браузера';}
    }
    state.browserWriteBlock='Не удалось прочитать '+unreadable+'. Запись заблокирована. Перезагрузите страницу после восстановления доступа к хранилищу.';
    notice(state.browserWriteBlock,true);
  }
  renderAll();restoreView();
}
// browser-only end startup
window.appReady=main();
