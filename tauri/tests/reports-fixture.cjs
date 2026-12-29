'use strict';
const reportCalendar=require('../../tests/fixtures/report-calendar.js');
const vm=require('node:vm'),fs=require('node:fs'),path=require('node:path');
function mount(overrides={},timers={setTimeout,clearTimeout},referenceCalendar){
 const nodes={};
 class E{
  constructor(tag='div'){this.tag=tag;this.nodeType=1;this.children=[];this.events={};this.dataset={};this.attrs={};this.style={};this.value='';this.checked=false;this.disabled=false;this.isConnected=true;}
  set id(v){this._id=v;nodes[v]=this;}get id(){return this._id;}
  append(...xs){for(const x of xs){if(x&&typeof x==='object'){if(x.parentElement)x.parentElement.children=x.parentElement.children.filter(child=>child!==x);x.parentElement=this;}this.children.push(x);}}
  prepend(x){x.parentElement=this;this.children.unshift(x);}after(x){x.parentElement=this.parentElement;this.parentElement?.children.push(x);}before(x){this.after(x);}
  replaceChildren(...xs){for(const x of this.children)if(x&&typeof x==='object')x.isConnected=false;this.children=[];this.append(...xs);}
  remove(){if(this.parentElement)this.parentElement.children=this.parentElement.children.filter(x=>x!==this);this.isConnected=false;}
  addEventListener(e,fn){(this.events[e]??=[]).push(fn);}async fire(e,extra={}){if(this.disabled&&e==='click')return;for(const fn of this.events[e]||[])await fn({preventDefault(){},stopImmediatePropagation(){},...extra});}
  click(){return this.fire('click');}focus(){this.focused=true;}scrollIntoView(){}setAttribute(k,v){this.attrs[k]=v;}
  showModal(){this.open=true;this.returnValue='';}
  close(value=''){this.open=false;this.returnValue=value;return this.fire('close');}
  querySelectorAll(s){
   const all=this.children.flatMap(x=>x&&typeof x==='object'?[x,...x.querySelectorAll('*')]:[]);
   if(s==='*')return all;
   if(s==='button'||s==='summary')return all.filter(x=>x.tag===s);
   if(s==='.report-record')return all.filter(x=>x.className==='report-record');
   if(s==='input,select,textarea,button')return all.filter(x=>['input','select','textarea','button'].includes(x.tag));
   if(s==='[data-mapping]')return all.filter(x=>x.dataset.mapping);
   if(s==='input[data-ordinal]')return all.filter(x=>x.tag==='input'&&x.dataset.ordinal!==undefined);
   return [];
  }
  querySelector(s){return this.querySelectorAll(s)[0]||this.querySelectorAll('*').find(x=>s==='[data-field="'+x.dataset.field+'"]')||null;}
 }
 const ids=['reports','reportCount','upload','databases','databaseDeleteScope','refNative','calendarDetails','reportCalendar','calendarRange','calendarPrev','calendarNext','qualitySource','qualityPeriod','qualityOrg','qualityType','qualityTable','qualitySummary','qualityPage','qualityPrev','qualityNext','qualityHeading','reportPeriods','uploadedReports','importAdvanced','replaceExisting','importPreview','excelFile','importFormat','importType','importWeek','importMonth','sheetSelect','dailyYear','importMappingMode','inspectFile','saveImport','dailyWideOptions','weekStartLabel','monthStartLabel','importDateCaption','importManualWrap','importColumnMappings','addImportMapping','excelFileStatus','dailySheetChoices','importPeriodDates','saveDailyFolderRule'];
 const root=new E();for(const id of ids){const e=new E(id.includes('File')?'input':'div');e.id=id;const p=new E();root.append(p);p.append(e);}
 nodes.qualityHeading.closest=selector=>selector==='.panel'?nodes.qualityHeading.parentElement:null;
 const filterRoot=new E(),qualityLabel=new E();filterRoot.append(qualityLabel);qualityLabel.append(nodes.qualityType);
 Object.assign(nodes.importFormat,{value:'legacy'});nodes.importType.value='day';nodes.importWeek.value='2024-01-01';nodes.importMappingMode.value='auto';nodes.qualitySource.value='saved';for(const id of ['qualityPeriod','qualityOrg','qualityType'])nodes[id].value='all';
 const api={...require('../../tests/fixtures/import-transport.js'),managementReportWindow:async()=>({rows:[],total_rows:0}),managementReportSummary:async()=>({reports:0,rows:0,amount:0,latest:'2024-01-01'}),managementReportOrgWindow:async()=>({rows:[],total_rows:0}),nativeReportYear:async({year})=>reportCalendar(year),unifiedQualityPage:async()=>({issues:[],next_offset:null,total:0,counts:{}}),chooseWideXlsx:async()=>null,nativeImportFolderContext:async()=>null,nativeImportSheets:async()=>[{name:'Дни',component:'xl/worksheets/sheet1.xml'}],nativeLegacyImportSheets:async()=>['xl/worksheets/sheet1.xml'],nativeLegacyImportPreview:async()=>({reviewToken:'a'.repeat(64),reportCount:1,rowCount:2,conflicts:{},quality:{},sampleReports:[]}),nativeLegacyImportApply:async()=>({reports:1,rows:2,revision:2}),chooseSqliteBackupPath:async()=>null,...overrides};
 let snapshotHook;const viewHooks=new Map();const UI={api,$:id=>nodes[id],el:(tag,text,cls)=>{const e=new E(tag);if(text!==undefined)e.textContent=text;if(cls)e.className=cls;return e;},tableHelp:(section,_table,headers,help)=>{section.headerHints=headers.filter((_,i)=>help[i]);},revision:1,snapshot:{org_names:['A','B','C','D']},fmt:v=>v??'—',onSnapshot:fn=>snapshotHook=fn,onView:(name,fn)=>viewHooks.set(name,fn),refresh:async()=>{UI.revision++;snapshotHook(UI.snapshot);}};
 const window={sqlRowScroll:require('./scroll-window-fixture.cjs'),unifiedUI:UI,confirm:()=>true,referenceCalendar};const document={createElement:t=>new E(t),getElementById:id=>nodes[id],head:new E('head')};vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../analysis-summary.js'),'utf8'),{window});
 vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../unified-confirmation.js'),'utf8'),{window});
 const showConfirmation=async options=>{
  const result=window.showDesktopConfirmation(options);
  if(options.dialog.id==='excelImportDialog'&&UI.answerExcel){
   try{
    const answer=await UI.answerExcel(nodes.excelImportDialogText.textContent);
    await options.choices.find(([,value])=>value===(answer===true))[0].click();
   }catch(error){options.dialog.close();throw error;}
  }
  return result;
 };
 vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../unified-reports.js'),'utf8'),{window,document,console,AbortController,...timers});window.unifiedReports.init(showConfirmation);return {nodes,UI,window,document,startFolder:async()=>{
  window.desktopAPI=api;
  vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../native-folder-status.js'),'utf8'),{window,document});
  await window.nativeFolderReady;
 },refresh:async()=>{await window.unifiedReports.openView('list');await window.unifiedReports.openView('calendar');await window.unifiedReports.openView('quality');},snapshot:(value=UI.snapshot)=>snapshotHook(value),view:(name='upload')=>{nodes.refNative.dataset.panel=name;return viewHooks.get(name)?.();}};
}
module.exports=mount;
