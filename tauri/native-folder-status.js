// SQL Excel source manager with version-checked rule edits and session auto-import status.
(function nativeFolderStatus(){
'use strict';
const api=window.desktopAPI;
if(!api?.list||!api?.chooseFolder)return;
const $=id=>document.getElementById(id);
const choose=$('sourceFolderChoose'),refresh=$('sourceFolderRefresh');
const location=$('sourceFolderLocation'),status=$('sourceFolderStatus');
const lastSync=$('sourceFolderLastSync');
const rows=$('sourceFolderRows'),count=$('sourceFolderCount');
const fields={
  file:$('sourceRuleFile'),format:$('sourceRuleFormat'),type:$('sourceRuleType'),
  start:$('sourceRuleStart'),sheet:$('sourceRuleSheet'),year:$('sourceRuleYear'),
  save:$('sourceRuleSave'),status:$('sourceRuleStatus')
};
if(!choose||!refresh||!location||!status||!rows||!count||
   Object.values(fields).some(item=>!item))return;
const maxVisible=50;
let pageIndex=0,listedFiles=[],listedRules={},pagerView=null;
const visibleStatusCells=new Map();
const pager=document.createElement('div');pager.id='sourceFolderPager';rows.parentElement?.parentElement?.after(pager);
const autoEnabled=()=>window.nativeFolderAutoImport?.isEnabled()===true;
const partsOnly=()=>window.sharedWorkspace?.state?.parts_only===true;
const ruleEffect=()=>autoEnabled()
  ?'Автоимпорт включён. После сохранения правила новые отчёты без замечаний и пересечений могут быть добавлены автоматически.'
  :'При включении автоимпорта новое правило будет применено при проверке файла.';
const make=(tag,value)=>{
  const node=document.createElement(tag);
  if(value!==undefined)node.textContent=String(value);
  return node;
};
let folder=null,revision=null,listedWorkspace,selected=null,lastSave=null;
const workspace=()=>window.sharedWorkspace?.state?.workspace_token;
const currentWorkspace=token=>{
  const state=window.sharedWorkspace?.state;
  return token===state?.workspace_token&&state?.available!==false&&!state?.pending;
};
const changedWorkspace='Активная база изменилась или недоступна. Обновите список файлов.';
let busy=false,pending=false,changing=false,closed=false;
const report=(message,error=false)=>{
  status.textContent=message;
  status.className='status '+(error?'error':'muted');
};
const ruleMessage=(message,error=false)=>{
  fields.status.textContent=message;
  fields.status.className='status '+(error?'error':'muted');
};
function lock(){
  choose.disabled=busy||changing;
  refresh.disabled=busy||changing;
  const enabled=!!selected&&!busy&&!changing;
  fields.format.disabled=!enabled;
  fields.type.disabled=!enabled;
  fields.start.disabled=!enabled;
  fields.sheet.disabled=!enabled||['daily-wide','period-pairs'].includes(fields.format.value);
  fields.year.disabled=!enabled||!['daily-wide','period-pairs'].includes(fields.format.value);
  fields.save.disabled=!enabled;
}
// A poll may observe our own write after the explicit refresh. Keep only
// its feedback, never an editable selection or authority to write again.
function matchesSave(){
  if(!lastSave||!currentWorkspace(lastSave.workspace)||lastSave.folder!==folder||
     lastSave.revision!==revision||!Object.hasOwn(listedRules,lastSave.name))return false;
  const rule=listedRules[lastSave.name],expected=lastSave.rule;
  return rule&&Object.keys(rule).length===Object.keys(expected).length&&
    Object.keys(expected).every(key=>rule[key]===expected[key])&&
    listedFiles.some(file=>file.name===lastSave.name&&file.nativeSignature===lastSave.signature&&
      !(file.nativeTooLarge??file.tooLarge));
}
function invalidate(message='Выберите файл из списка, чтобы настроить правило.',keepSave=false){
  if(!keepSave)lastSave=null;
  selected=null;
  fields.file.textContent='Файл не выбран.';
  fields.format.value='legacy';
  fields.type.value='week';
  fields.start.value='';
  fields.sheet.value='';
  fields.year.value='';
  if(lastSave)ruleMessage(lastSave.reloaded?'Правило сохранено. Данные SQLite обновлены.':
    'Правило сохранено. Нажмите «Обновить данные», чтобы обновить ревизию SQLite.',!lastSave.reloaded);
  else ruleMessage(message);
  lock();
}
function openEditor(file,rule){
  if(busy||changing)return;
  if(!currentWorkspace(listedWorkspace)){invalidate(changedWorkspace);return;}
  lastSave=null;
  const editor=$('sourceRuleEditor');
  if(editor){editor.open=true;editor.querySelector('summary')?.focus();}
  if(!file.nativeSignature||(file.nativeTooLarge??file.tooLarge)){
    invalidate();
    ruleMessage('Невозможно настроить правило: файл недоступен или слишком велик.',true);
    return;
  }
  const advanced=rule&&(Array.isArray(rule.sheets)&&rule.sheets.length>0||
    rule.mappings&&typeof rule.mappings==='object'&&Object.keys(rule.mappings).length>0);
  if(advanced){
    invalidate();
    ruleMessage('Этот файл использует расширенную настройку листов и столбцов. Откройте файл для проверки в разделе «Загрузка отчётов», измените настройки и нажмите «Запомнить настройки файла для автоимпорта».',true);
    return;
  }
  selected={name:file.name,signature:file.nativeSignature,folder,revision,workspace:listedWorkspace};
  fields.file.textContent='Файл: '+file.name;
  fields.format.value=rule?.format==='daily-wide'?'period-pairs':['auto','legacy','period-pairs'].includes(rule?.format)?rule.format:'legacy';
  fields.type.value=['day','week','month'].includes(rule?.type)?rule.type:'week';
  fields.start.value=rule?.start||'';
  fields.sheet.value=rule?.sheet||'';
  fields.year.value=rule?.year||'';
  if(fields.format.value==='daily-wide')fields.type.value='day';
  ruleMessage('Проверьте формат, даты и параметры. '+ruleEffect());
  lock();
}
function isoDate(value){
  if(!/^\d{4}-\d{2}-\d{2}$/.test(value))return false;
  const date=new Date(value+'T00:00:00Z');
  return Number.isFinite(date.getTime())&&date.toISOString().slice(0,10)===value;
}
function makeRule(){
  const wide=['daily-wide','period-pairs'].includes(fields.format.value);
  const type=fields.format.value==='daily-wide'?'day':fields.type.value;
  const start=fields.start.value;
  const format=wide?(type==='day'&&!start?'daily-wide':'period-pairs'):fields.format.value;
  const sheet=wide?'':fields.sheet.value.trim();
  if(!['auto','legacy','daily-wide','period-pairs'].includes(format)||!['day','week','month'].includes(type))
    throw Error('Выбран неизвестный формат или тип отчёта.');
  if((!wide||start)&&(!isoDate(start)||(type==='month'&&!start.endsWith('-01'))))
    throw Error('Укажите корректную дату начала. Для месяцев выбирайте первое число месяца.');
  if(sheet.length>120)throw Error('Название листа слишком длинное.');
  const result={type,start,sheet,format};
  if(wide){
    const value=fields.year.value.trim();
    if(value){
      if(!/^\d{4}$/.test(value)||Number(value)<1900||Number(value)>9999)
        throw Error('Год должен быть от 1900 до 9999.');
      result.year=Number(value);
    }
  }
  return result;
}
function displayFolder(path){
  const prefix='\\\\?\\';
  if(!path.startsWith(prefix))return path;
  const rest=path.slice(prefix.length);
  if(rest.startsWith('UNC\\'))return '\\\\'+rest.slice(4);
  return /^[a-z]:/i.test(rest)?rest:path;
}
function describeFile(file){
 const issue=window.nativeFolderAutoImport?.partsFileIssue?.(folder,file.name);
 if(issue)return issue;
 if(file.nativeTooLarge??file.tooLarge)return 'Превышен предел нативного импорта (100 МиБ)';
 if(!file.nativeSignature)return 'Файл недоступен для проверки';
 const source=window.nativeFolderAutoImport?.partsFileName?.(folder,file.name);
 if(!source&&!Object.hasOwn(listedRules,file.name))return 'Правило не задано';
 const result=window.nativeFolderAutoImport?.fileStatus?.(folder,file,listedRules[file.name]);
 if(result==='imported')return 'Отчёты добавлены автоимпортом';
 if(result==='busy')return 'Файл занят, ожидается повторная проверка';
 if(result==='manual')return 'Требует ручной проверки';
 return source?'Источник «'+source+'» · до закрытия программы':'Есть правило';
}
function refreshImportStatus(){
 for(const [file,cell] of visibleStatusCells)cell.textContent=describeFile(file);
 if(!lastSync)return;
 const timestamp=window.nativeFolderAutoImport?.lastSuccessfulImport?.(folder);
 lastSync.hidden=!folder;
 lastSync.textContent=Number.isFinite(timestamp)
   ?'Последний успешный автоимпорт из папки: '+new Date(timestamp).toLocaleString('ru-RU')
   :'Успешного автоимпорта из папки в этом сеансе ещё не было.';
}
function renderFiles(){
 rows.replaceChildren();count.textContent='Найдено XLSX: '+listedFiles.length;
 visibleStatusCells.clear();

    for(const file of listedFiles.slice(pageIndex*maxVisible,(pageIndex+1)*maxVisible)){
      if(!file||typeof file.name!=='string'||!Number.isFinite(file.size)||
         file.size<0||typeof file.tooLarge!=='boolean')
        throw Error('Некорректные метаданные XLSX.');
      const hasRule=Object.prototype.hasOwnProperty.call(listedRules,file.name);
      const tr=make('tr');
      const fileStatus=make('td');visibleStatusCells.set(file,fileStatus);
      tr.append(
        make('td',file.name),
        make('td',Math.ceil(file.size/1024)+' КБ'),
        fileStatus
      );
      const action=make('td'),button=make('button','Настроить правило'),inspect=make('button','Открыть для проверки');
      inspect.type='button';inspect.className=button.className='button secondary';action.className='source-file-actions';inspect.disabled=(file.nativeTooLarge??file.tooLarge)||!file.nativeSignature;inspect.setAttribute('aria-label','Открыть для проверки '+file.name);inspect.addEventListener('click',()=>{if(busy||changing)return;const path=folder.replace(/[\\/]$/,'')+(folder.includes('\\')?'\\':'/')+file.name;void window.unifiedReports?.openSource(path);});
      button.type='button';button.disabled=(file.nativeTooLarge??file.tooLarge)||!file.nativeSignature;
      button.setAttribute('aria-label','Настроить правило для '+file.name);
      button.addEventListener('click',()=>openEditor(file,hasRule?listedRules[file.name]:null));
      action.append(inspect);if(!partsOnly())action.append(button);tr.append(action);rows.append(tr);
    }
 // A filesystem notification can arrive while the user is choosing a page.
 // Update row metadata on every scan, keeping the open chooser when its pages still apply.
 if(!pagerView||pagerView.folder!==folder||pagerView.index!==pageIndex||pagerView.total!==listedFiles.length){
   pagerView={folder,index:pageIndex,total:listedFiles.length};
   window.sqlRowScroll.attach(rows,{index:pageIndex,size:maxVisible,count:rows.children.length,total:listedFiles.length,controlsOnly:true,footer:pager,label:'Страницы файлов Excel',go:index=>{if(changing)return false;pageIndex=index;renderFiles();}});
 }
 refreshImportStatus();
 lock();
}
async function load(){
  if(closed)return;
  if(busy||changing){pending=true;return;}
  busy=true;lock();
  try{
    const token=workspace();
    const result=await api.list();
    if(!currentWorkspace(token??workspace()))throw Error(changedWorkspace);
    if(!result||!Array.isArray(result.files)||
       (result.folder!==null&&typeof result.folder!=='string')||
       !Number.isSafeInteger(result.revision)||result.revision<0)
      throw Error('Некорректный снимок источников SQLite.');
    const sameFolder=folder===result.folder;
    folder=result.folder;revision=result.revision;listedWorkspace=workspace();
    const files=result.files;
    location.textContent=folder?'Выбрана папка: '+displayFolder(folder):'Папка Excel ещё не выбрана.';
    listedFiles=files;listedRules=result.rules&&typeof result.rules==='object'?result.rules:{};
    pageIndex=sameFolder?Math.min(pageIndex,Math.max(0,Math.ceil(files.length/maxVisible)-1)):0;renderFiles();
    invalidate('Список обновлён. Выберите файл для настройки правила.',matchesSave());
    void window.nativeFolderAutoImport?.updateSnapshot(result);
    report(folder?'Папка проверена. Найдено XLSX: '+files.length.toLocaleString('ru-RU'):
      'Выберите папку Excel. Импорт отчётов выполняется отдельно с проверкой.');
  }catch(error){
    void window.nativeFolderAutoImport?.updateSnapshot(null);
    listedFiles=[];renderFiles();
    invalidate();
    count.textContent='Список XLSX недоступен.';
    report('Не удалось проверить папку Excel: '+String(error?.message||error),true);
  }finally{
    busy=false;lock();
    if(pending&&!closed){pending=false;void load();}
  }
}
for(const id of ['format','type']){
  fields[id].addEventListener('change',()=>{
    if(fields.format.value==='daily-wide')fields.type.value='day';
    lock();
    ruleMessage('Параметры изменены. Сохраните правило после проверки.');
  });
}
fields.save.addEventListener('click',async()=>{
  if(busy||changing||!selected)return;
  let rule;
  try{rule=makeRule();}catch(error){ruleMessage(String(error.message),true);return;}
  const choice={...selected,rule:{...rule}};
  changing=true;lock();
  let reloaded=false,error=null,attempted=false;
  try{
    if(!await window.confirm('Сохранить правило для «'+choice.name+'»? '+ruleEffect())||closed)return;
    if(!selected||!currentWorkspace(choice.workspace)){invalidate(changedWorkspace);return;}
    attempted=true;
    if(typeof api.nativeSetRuleChecked!=='function')throw Error('Проверяемое сохранение правил недоступно.');
    const committed=await api.nativeSetRuleChecked(choice.name,rule,choice.revision,choice.folder,choice.signature);
    try{
      if(typeof window.nativeWorkspaceRefresh==='function')
        reloaded=await window.nativeWorkspaceRefresh(committed)===true;
    }catch{/* The rule was committed; the UI snapshot needs a manual refresh. */}
    lastSave={...choice,revision:committed,reloaded};
  }catch(exception){error=exception;}
  finally{
    changing=false;lock();if(attempted||error||pending)await load();
    if(error)ruleMessage('Правило не сохранено: '+String(error?.message||error)+'. Обновите список файлов.',true);
  }
});
choose.addEventListener('click',async()=>{
  if(busy||changing)return;
  changing=true;lock();
  let changed=false,reloaded=true,attempted=false;
  try{
    if(folder&&!await window.confirm(
      'При выборе другой папки правила файлов прежней папки будут сброшены. Сохранённые отчёты в SQLite останутся. '+
      (autoEnabled()?(partsOnly()?'Автоимпорт будет остановлен. ':'Автоимпорт продолжится для настроенной папки. '):'')+'Продолжить?'
    )){report('Выбор папки отменён.');return;}
    if(closed)return;
    if(partsOnly())await window.nativeFolderAutoImport?.pauseParts?.();
    attempted=true;
    const picked=await api.chooseFolder();
    if(picked){
      changed=true;
      reloaded=false;
      try{
        if(typeof window.nativeWorkspaceRefresh==='function')
          reloaded=await window.nativeWorkspaceRefresh()===true;
      }catch{/* Folder choice succeeded; refresh the SQL snapshot manually. */}
    }else report('Выбор папки отменён.');
  }catch(error){report('Не удалось выбрать папку: '+String(error?.message||error),true);}
  finally{
    changing=false;lock();
    if(attempted||pending)await load();
    if(changed&&!reloaded)
      report('Папка выбрана. Нажмите «Обновить данные» для актуальной ревизии SQLite.',true);
  }
});
refresh.addEventListener('click',()=>{void load();});
// Preview folders are manually bound. A hint never subscribes to changes.
let stopWatching=null;
function syncWatching(){
  if(closed||(partsOnly()&&!autoEnabled())){
    stopWatching?.();stopWatching=null;
    return;
  }
  if(stopWatching||typeof api.onFilesChanged!=='function')return;
  const stop=api.onFilesChanged(()=>{
    if(!closed&&(!partsOnly()||autoEnabled())){
      report('Состав папки изменился. Проверьте файлы перед импортом.');void load();
    }
  },{reconcileInitial:partsOnly()});
  stopWatching=typeof stop==='function'?stop:()=>{};
}
window.addEventListener?.('native-folder-import-status',()=>{
  if((selected||lastSave)&&!currentWorkspace(listedWorkspace))invalidate(changedWorkspace);
  refreshImportStatus();syncWatching();
});
window.addEventListener?.('pagehide',()=>{closed=true;syncWatching();},{once:true});
syncWatching();
invalidate();
if(window.unifiedReports)window.unifiedReports.refreshFolder=load;
window.nativeFolderReady=load();
})();
