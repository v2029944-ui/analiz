// Unified Tauri workspace: additional metric kinds with profile-driven XLSX mapping.
// Existing day/week/month analytics and legacy reports remain separate.
(function(){
'use strict';
const api=window.desktopAPI,$=id=>document.getElementById(id);
if(!api?.nativeMetricKinds)return;
const userError=window.analizUserError||(()=>'Операция не выполнена. Перезапустите программу и повторите действие.');
let loadingCatalog=null;
let kinds=[],profiles=[],source=null,review=null,format=null,xlsxArgs=null,busy=false;
const ui=window.unifiedUI;
const currentRevision=()=>ui?.revision??null;
const parameters=()=>JSON.stringify([$('metricKindSelect').value,$('metricKindFrom').value,$('metricKindTo').value,$('metricXlsxProfile').value]);
const make=(tag,value)=>{
 const e=document.createElement(tag);
 if(value!==undefined)e.textContent=String(value);
 return e;
};
function status(message,error=false){
 $('metricKindStatus').textContent=message;
 $('metricKindStatus').className='status '+(error?'error':'muted');
}
let planContext='',epoch=0;
const context=()=>JSON.stringify([epoch,currentRevision(),workspace()?.workspace_token,workspace()?.mode,workspace()?.generation,parameters()]);
function clearReview(){
 epoch++;planContext='';
 $('metricKindFile').textContent='';
 source=null;review=null;format=null;xlsxArgs=null;
 $('metricKindPreview').replaceChildren();
}
const workspace=()=>window.sharedWorkspace?.state;
const workspaceReady=()=>!window.sharedWorkspace||(workspace()?.available===true&&!workspace()?.pending);
const destination=()=>workspace()?.mode==='shared'?'в общую базу':'в личную базу';
const initialCount='Выберите вид отчёта и нажмите «Рассчитать». Пустые даты означают всю историю.';
let calculationStale=false,reviewStale=false;
function invalidateTotals(){
 calculationStale=calculationStale||$('metricKindTotals').children.length>0;
 $('metricKindTotals').replaceChildren();
 $('metricKindCount').textContent=calculationStale?'Данные или диапазон изменились. Повторите расчёт.':initialCount;
}
function compatible(){
 return profiles.some(p=>p.id===$('metricXlsxProfile').value&&p.kind===$('metricKindSelect').value);
}
function syncProfiles(){
 const mapping=$('metricXlsxProfile'),kind=$('metricKindSelect').value;
 const options=profiles.filter(profile=>profile.kind===kind);
 const previous=mapping.value;
 mapping.replaceChildren();
 for(const profile of options){
  const option=make('option',profile.name);option.value=profile.id;mapping.append(option);
 }
 mapping.value=options.find(p=>p.id===previous)?.id||options[0]?.id||'';
 if(!options.length){
  const option=make('option','Нет шаблона для этого вида');option.value='';mapping.append(option);
 }
}
function controls(){
 for(const id of ['metricKindSelect','metricKindFrom','metricKindTo','metricXlsxProfile']){
  $(id).disabled=busy;
 }
 $('metricKindCalculate').disabled=busy||!kinds.length;
 $('metricKindChoose').disabled=busy||!kinds.length;
 $('metricKindChooseXlsx').disabled=busy||!compatible();
 $('metricXlsxProfile').disabled=busy||!compatible();
 $('metricKindApply').disabled=busy||!review||!workspaceReady();
 $('metricKindApply').hidden=!review;
 $('metricKindApply').textContent=workspaceReady()?'Сохранить '+destination():'База назначения недоступна';
}
function render(values,kind,container){
 const el=$(container);el.replaceChildren();
 for(const item of kind.metrics){
  const box=make('div');box.className='metric';
  const number=values?.[item.id];
  const shown=number===null||number===undefined||!Number.isFinite(Number(number))
   ?'—':Number(number).toLocaleString('ru-RU',{maximumFractionDigits:3});
  box.append(make('strong',shown),make('span',item.name+(item.unit?' · '+item.unit:'')));
  el.append(box);
 }
}
if(typeof ui?.onSnapshot==='function')ui.onSnapshot(snapshot=>{
 if(snapshot&&!kinds.length)void loadCatalog();
 reviewStale=reviewStale||Boolean(review);
 clearReview();invalidateTotals();
 status(reviewStale?'База обновилась. Перед импортом повторно проверьте источник.':'Выберите XLSX или JSON для проверки.');
 controls();
});
const displayDate=value=>String(value).replace(/^(\d{4})-(\d\d)-(\d\d)$/,'$3.$2.$1');
function findKind(id){return kinds.find(k=>k.id===id);}
function showPreview(result){
 if(!result||!findKind(result.kind)||typeof result.reviewToken!=='string'||
    result.reviewToken.length!==64)throw Error('Неверный план импорта.');
 const kind=findKind(result.kind);
 render(result.values,kind,'metricKindPreview');
 review=result;reviewStale=false;planContext=context();
 status('Проверено: '+kind.name+', '+displayDate(result.start)+' — '+displayDate(result.end)+
   ', '+result.rowCount+' строк. Запись начнётся только после подтверждения.');
}
async function calculate(){
 if(busy||!kinds.length)return;
 const id=$('metricKindSelect').value,kind=findKind(id),revision=currentRevision();
 if(!kind)return;
 const from=$('metricKindFrom').value||'0001-01-01';
 const to=$('metricKindTo').value||'9999-12-31';
 if(from>to){status('Начальная дата позже конечной.',true);return;}
 busy=true;controls();
 try{
  const summary=await api.nativeMetricSummary(id,from,to);
  if(currentRevision()!==revision)throw Error('Данные изменились. Повторите расчёт.');
  calculationStale=false;render(summary.values,kind,'metricKindTotals');
  $('metricKindCount').textContent='Отчётов: '+summary.reportCount+
    '. Строк: '+summary.rowCount+'. Суммы по загруженным данным, без проверки полноты периодов.';
  status('Показатели рассчитаны по отдельной схеме вида отчёта.');
 }catch(err){
  invalidateTotals();
  status('Ошибка расчёта: '+userError(err),true);
 }finally{busy=false;controls();}
}
$('metricKindCalculate').addEventListener('click',calculate);
$('metricKindSelect').addEventListener('change',()=>{
 clearReview();syncProfiles();controls();
 status(compatible()?'Вид изменён. Проверьте файл заново.':'Для этого вида нет шаблона XLSX. Можно проверить JSON.');
 $('metricKindTotals').replaceChildren();calculationStale=false;invalidateTotals();
});
$('metricXlsxProfile').addEventListener('change',()=>{
 clearReview();controls();
 status('Выберите XLSX для проверки.');
});
for(const id of ['metricKindFrom','metricKindTo']){
 $(id).addEventListener('change',()=>{
  clearReview();
  status('Период изменён. Проверьте файл заново.');
  invalidateTotals();
  controls();
 });
}
$('metricKindChoose').addEventListener('click',async()=>{
 if(busy)return;
 busy=true;controls();
 try{
  const opened=context(),selected=await api.chooseMetricJson();
  if(opened!==context())throw Error('Параметры или база изменились. Проверьте файл заново.');
  if(!selected){if(!review)status('Выбор JSON отменён.');return;}
  clearReview();reviewStale=false;
  $('metricKindFile').textContent='Проверяется JSON: '+selected.split(/[\\/]/).pop();
  const ticket=context(),result=await api.nativeMetricPreview(selected);
  if(context()!==ticket)throw Error('База изменилась во время проверки файла. Проверьте параметры и повторите проверку.');
  showPreview(result);
  $('metricKindFile').textContent='Файл: '+selected.split(/[\\/]/).pop();
  source=selected;format='json';
 }catch(err){
  if(!review)clearReview();
  status('Импорт не подготовлен: '+userError(err),true);
 }finally{busy=false;controls();}
});
$('metricKindChooseXlsx').addEventListener('click',async()=>{
 if(busy)return;
 const profile=$('metricXlsxProfile').value;
 const start=$('metricKindFrom').value,end=$('metricKindTo').value;
 if(!compatible()){status('Выберите шаблон, соответствующий виду отчёта.',true);return;}
 if(!profile||!start||!end||start>end){
  status('Для импорта XLSX выберите шаблон и корректные даты начала и конца периода.',true);
  return;
 }
 busy=true;controls();
 try{
  const opened=context(),selected=await api.chooseMetricXlsx();
  if(opened!==context())throw Error('Параметры или база изменились. Проверьте файл заново.');
  if(!selected){if(!review)status('Выбор XLSX отменён.');return;}
  clearReview();reviewStale=false;
  $('metricKindFile').textContent='Проверяется XLSX: '+selected.split(/[\\/]/).pop();
  const ticket=context(),result=await api.nativeMetricXlsxPreview(selected,profile,start,end);
  if(context()!==ticket)throw Error('База изменилась во время проверки файла. Проверьте параметры и повторите проверку.');
  if(result?.kind!==$('metricKindSelect').value||!compatible())throw Error('Вид отчёта не соответствует шаблону XLSX.');
  showPreview(result);
  $('metricKindFile').textContent='Файл: '+selected.split(/[\\/]/).pop();
  source=selected;format='xlsx';xlsxArgs={profile,start,end};
 }catch(err){
  if(!review)clearReview();
  status('Импорт XLSX не подготовлен: '+userError(err),true);
 }finally{busy=false;controls();}
});
$('metricKindApply').addEventListener('click',async()=>{
 if(busy||!review||!source||!workspaceReady())return;
 if(planContext!==context()||(format==='xlsx'&&(!compatible()||review.kind!==$('metricKindSelect').value))){
  clearReview();controls();status('Параметры или база изменились. Проверьте файл заново.',true);return;
 }
 const captured={review,source,format,xlsxArgs,workspace:workspace()?.workspace_token,revision:currentRevision(),parameters:parameters()};
 busy=true;controls();
 try{
  const accepted=await window.confirm('Добавить отчёт «'+captured.review.reportId+'» '+destination()+' без перезаписи существующих?');
  if(accepted!==true){status('Импорт отменён. Проверенные данные не записаны.');return;}
  if(!workspaceReady()||workspace()?.workspace_token!==captured.workspace||review!==captured.review||source!==captured.source||format!==captured.format||
     xlsxArgs!==captured.xlsxArgs||currentRevision()!==captured.revision||
     planContext!==context()||parameters()!==captured.parameters)throw Error('Параметры или база изменились. Проверьте файл заново.');
  const receipt=captured.format==='xlsx'
   ?await api.nativeMetricXlsxApply(captured.source,captured.xlsxArgs.profile,captured.xlsxArgs.start,captured.xlsxArgs.end,captured.review.reviewToken)
   :await api.nativeMetricApply(captured.source,captured.review.reviewToken);
  const importedKind=captured.review.kind;
  clearReview();
  $('metricKindSelect').value=importedKind;syncProfiles();
  $('metricKindTotals').replaceChildren();
  $('metricKindCount').textContent='Отчёт добавлен. Нажмите «Рассчитать» для обновления итогов.';
  $('metricKindFile').textContent='Импортирован отчёт: '+receipt.reportId;
  const saved='Отчёт добавлен: '+receipt.reportId+'. Строк: '+receipt.rowCount+'.';
  try{await ui?.refresh?.();status(saved);}
  catch(err){status(saved+' Не удалось обновить экран: '+userError(err)+'. Обновите данные.',true);}
 }catch(err){
  clearReview();
  status('Импорт отклонён: '+userError(err)+'. Выберите файл заново.',true);
 }finally{busy=false;controls();}
});
controls();
async function readCatalog(){
 try{
  [kinds,profiles]=await Promise.all([api.nativeMetricKinds(),api.nativeMetricXlsxProfiles()]);
  if(!Array.isArray(kinds)||!kinds.length||!Array.isArray(profiles))
   throw Error('Каталог видов отчётов недоступен');
  const select=$('metricKindSelect');select.replaceChildren();
  for(const kind of kinds){
   const option=make('option',kind.name);option.value=kind.id;select.append(option);
  }
  select.value=kinds[0].id;
  syncProfiles();
 status('Видов отчётов: '+kinds.length+'. Шаблонов XLSX: '+profiles.length+
   '. Добавление новых форматов — через каталог шаблонов.');
  return kinds;
 }catch(err){
  kinds=[];profiles=[];
  status('Ошибка загрузки видов отчётов: '+userError(err),true);
  return [];
 }finally{controls();}
}
function loadCatalog(){
 if(!loadingCatalog)loadingCatalog=readCatalog().finally(()=>{loadingCatalog=null;});
 return loadingCatalog;
}
window.metricKindWorkspaceReady=loadCatalog();
})();
