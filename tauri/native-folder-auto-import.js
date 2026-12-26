// Session opt-in only. Native commands bind every write to the current folder and rule.
(function(){
'use strict';
const $=id=>document.getElementById(id),api=window.desktopAPI;
const control=$('sourceAutoImport');
const status=text=>{$('sourceAutoStatus').textContent=text;};
const batchSize=25;
const busyRetryDelay=3000;
const busyRetries=2;
const busyFileMessage='Файл Excel занят другой программой.';
const partsUnavailable='Автоимпорт недоступен для базы с источниками. Загрузите Excel вручную.';
let session=null,latest=null,fingerprint=null,running=null,transition=Promise.resolve(),toggleVersion=0;
let activeFolder=null,lastImport=null,workspaceVersion=0,busyTimer=null;
let partsMode=false;
let partsWatcher=null;
const handled=new Map();
const notifyStatus=()=>window.dispatchEvent?.(new Event('native-folder-import-status'));
const zero=x=>Number.isSafeInteger(x)&&x===0;
function safe(review){
 const c=review?.conflicts,q=review?.quality;
 return typeof review?.reviewToken==='string'&&/^[a-f0-9]{64}$/.test(review.reviewToken)&&
  Number.isSafeInteger(review.reportCount)&&review.reportCount>0&&
  c?.new_reports===review.reportCount&&zero(c.replacements)&&zero(c.cross_type_overlaps)&&
  ['issues','invalid','skipped','mismatches','other_notices','mismatch_reports','source_issues','relevant_source_issues','deferred_source_issues'].every(k=>zero(q?.[k]));
}
function remember(snapshot){
 const valid=snapshot&&(snapshot.folder===null||typeof snapshot.folder==='string')&&
  Array.isArray(snapshot.files)&&Number.isSafeInteger(snapshot.revision);
 if(valid&&snapshot.folder!==activeFolder){
  activeFolder=snapshot.folder;
  lastImport=null;
 }
 if(!valid||!snapshot.folder){
  latest=null;fingerprint=null;return;
 }
 const key=JSON.stringify([snapshot.folder,snapshot.files,snapshot.rules]);
 const sourceChanged=key!==fingerprint;
 if(sourceChanged){
  const names=new Set(snapshot.files.map(file=>file?.name));
  if(snapshot.folder!==latest?.folder)handled.clear();
  else for(const name of handled.keys())if(!names.has(name))handled.delete(name);
  fingerprint=key;
 }
 if(sourceChanged||snapshot.revision>latest.revision)latest=snapshot;
 // A listing can land after this queue's own commit. Retain the newer
 // receipt revision so that it can authorize the next file in that batch.
}
function fileKey(file,rule){
 return JSON.stringify([file.nativeSignature,rule,file.nativeTooLarge??file.tooLarge]);
}
function fileStatus(folder,file,rule){
 if(partsWatcher)return partsWatcher.fileStatus(folder,file);
 const result=handled.get(file.name);
 if(!folder||folder!==activeFolder||result?.key!==fileKey(file,rule))return null;
 return result.retryAt?'busy':result.manual?'manual':'imported';
}
function clearBusyTimer(){
 if(busyTimer!==null){clearTimeout(busyTimer);busyTimer=null;}
}
function scheduleBusyRetry(){
 clearBusyTimer();
 if(!session||!latest)return;
 let next=Infinity;
 for(const result of handled.values())if(result.retryAt)next=Math.min(next,result.retryAt);
 if(Number.isFinite(next)){
  busyTimer=setTimeout(()=>{busyTimer=null;return pump();},Math.max(0,next-Date.now()));
 }
}
async function drain(){
 let imported=0,refreshFailed=false;
 let lastCommitted=null;
 try{
  while(session&&latest){
   const current=latest, lease=session, workspace=workspaceVersion;
   let revision=current.revision;
   for(let offset=0;offset<current.files.length;offset+=batchSize){
    if(session!==lease||latest!==current)break;
    for(const file of current.files.slice(offset,offset+batchSize)){
     if(session!==lease||latest!==current)break;
     if(!file||typeof file.name!=='string')continue;
     const rule=Object.hasOwn(current.rules??{},file.name)?current.rules[file.name]:null;
     const key=fileKey(file,rule);
     const previous=handled.get(file.name);
     const sameFile=previous?.key===key;
     if(sameFile&&(!previous.retryAt||Date.now()<previous.retryAt))continue;
     const retries=sameFile?previous.retries??0:0;
     let manual=true;
     if(file.nativeSignature&&!(file.nativeTooLarge??file.tooLarge)&&rule){
      const request={session:lease,folder:current.folder,revision,name:file.name,signature:file.nativeSignature};
      let submitted=false;
      try{
       const preview=await api.nativeFolderImportPreview(request);
       if(session!==lease||latest!==current)break;
       if(safe(preview)){
        submitted=true;
        const receipt=await api.nativeFolderImportApply(request,preview.reviewToken);
        imported+=receipt.reports;
        revision=receipt.revision;
        manual=false;
        if(workspace===workspaceVersion&&current.folder===activeFolder&&receipt.reports>0){
         lastImport=Date.now();
         lastCommitted={workspace,folder:current.folder,revision:receipt.revision};
        }
       }
      }catch(error){
       const message=String(error?.message??error);
       const stale=/stale storage revision/i.test(message);
       if(session!==lease||latest!==current){
        // A scan can see the preceding commit while this write is pending.
        // Preserve manual review for the same binding if its outcome is uncertain.
        if(submitted&&workspace===workspaceVersion&&current.folder===latest?.folder&&
           !stale&&message!==busyFileMessage&&latest.files.some(f=>f?.name===file.name&&
             fileKey(f,latest.rules?.[file.name])===key)){
         handled.set(file.name,{key,manual:true});
        }
        break;
       }
       if(message===busyFileMessage&&retries<busyRetries){
        handled.set(file.name,{key,retries:retries+1,retryAt:Date.now()+busyRetryDelay});
        continue;
       }
       if(stale){
        try{remember(await api.list());}catch{/* Quarantine this attempt if metadata is unavailable. */}
        if(latest!==current)break;
       }
      }
     }
     if(workspace===workspaceVersion&&latest?.folder===current.folder)handled.set(file.name,{key,manual});
    }
    if(offset+batchSize<current.files.length&&session===lease&&latest===current)
     await new Promise(resolve=>setTimeout(resolve,0));
   }
   if(workspace!==workspaceVersion)continue;
   if(latest===current){
    latest={...current,revision};
    break;
   }
   if(latest?.folder===current.folder&&latest.revision<revision)latest={...latest,revision};
  }
 }finally{
  if(lastCommitted?.workspace===workspaceVersion&&lastCommitted.folder===activeFolder){
   try{refreshFailed=await window.nativeWorkspaceRefresh?.(lastCommitted.revision)!==true;}
   catch{refreshFailed=true;}
  }
  if(session){
   const manual=[...handled].filter(([,result])=>result.manual);
   const busy=[...handled.values()].filter(result=>result.retryAt).length;
   const names=manual.slice(0,5).map(([name])=>name).join(', ');
   status('Автоимпорт: добавлено отчётов '+imported+'. Требуют ручной проверки файлов: '+manual.length+
    (names?' ('+names+(manual.length>5?', …':'')+')':'')+'.'+
    (busy?' Ожидают освобождения: '+busy+'.':'')+
    ' Замены, пересечения и файлы с замечаниями требуют ручной проверки.'+
    (refreshFailed?' Нажмите «Обновить данные», чтобы увидеть сохранённые отчёты.':''));
  }else if(refreshFailed&&!partsMode){
   status('Автоматический импорт выключен. Нажмите «Обновить данные», чтобы увидеть сохранённые отчёты.');
  }
  notifyStatus();
 }
}
function pump(){
 if(!running&&session&&latest){
  const snapshot=latest;
  running=drain().finally(()=>{
   running=null;
   scheduleBusyRetry();
   // The SQL refresh in drain can yield to another folder notification.
   if(session&&latest&&(latest.folder!==snapshot.folder||latest.files!==snapshot.files)&&
      latest.files.some(file=>file&&handled.get(file.name)?.key!==fileKey(file,
       Object.hasOwn(latest.rules??{},file.name)?latest.rules[file.name]:null)))return pump();
  });
 }
 return running;
}
function updateSnapshot(snapshot){
 if(partsWatcher)return partsWatcher.update(snapshot);
 remember(snapshot);
 if(!latest)clearBusyTimer();
 return pump();
}
function stop(){
 session=null;
 clearBusyTimer();
 toggleVersion++;
 transition=transition.catch(()=>{}).then(()=>api.nativeFolderImportSession(false));
 return transition;
}
async function stopAndReport(message){
 const revocation=stop(),version=toggleVersion;
 status('Автоматический импорт выключается.');
 try{await revocation;}
 catch{message='Не удалось подтвердить остановку автоимпорта. Закройте программу.';}
 if(version===toggleVersion)status(message);
}
control.checked=false;
control.addEventListener('change',async()=>{
 if(partsWatcher)return partsWatcher.toggle();
 if(partsMode){
  control.checked=false;
  status(partsUnavailable);
  return;
 }
 if(!control.checked){
  await stopAndReport('Автоматический импорт выключен.');
  return;
 }
 const version=++toggleVersion;
 try{
  if(!await window.confirm('Разрешить в этом сеансе автоматически добавлять новые отчёты из настроенной папки? Файлы с заменами, пересечениями и замечаниями останутся для ручной проверки.')){
   if(version===toggleVersion)control.checked=false;
   return;
  }
  if(version!==toggleVersion||!control.checked)return;
  transition=transition.catch(()=>{}).then(()=>version===toggleVersion&&control.checked?api.nativeFolderImportSession(true):null);
  const lease=await transition;
  if(version!==toggleVersion)return;
  if(typeof lease!=='string'||!lease)throw Error('Invalid native lease');
  session=lease;
  status('Автоимпорт включён для новых проверенных отчётов в этом сеансе.');
  const known=latest;
  const snapshot=await api.list();
  if(version!==toggleVersion)return;
  if(known===latest)await updateSnapshot(snapshot);
  else await pump();
 }catch(error){
  if(version!==toggleVersion)return;
  control.checked=false;
  const message=String(error?.message??error);
  await stopAndReport(message.startsWith('Автоимпорт недоступен')?partsUnavailable:'Не удалось запустить автоимпорт. Автоимпорт выключен.');
 }
});
window.addEventListener?.('pagehide',()=>{
 if(partsWatcher){partsWatcher.reset();return;}
 if(control.checked||session)void stop().catch(()=>console.warn('Не удалось подтвердить остановку автоимпорта при закрытии окна.'));
},{once:true});
async function stopForWorkspaceChange(){
 if(partsWatcher)return partsWatcher.reset();
 const optedIn=control.checked||session!==null;
 if(optedIn){
  control.checked=false;
  await stop();
  if(running)await running;
  status('Автоматический импорт выключен.');
 }
 clearWorkspaceStatus();
}
function clearWorkspaceStatus(preserveLastImport=false){
 clearBusyTimer();
 workspaceVersion++;
 latest=null;fingerprint=null;handled.clear();
 if(!preserveLastImport){activeFolder=null;lastImport=null;}
 notifyStatus();
}
function forgetWorkspaceSession(preserveLastImport=false){
 if(partsWatcher){void partsWatcher.reset();return;}
 const optedIn=control.checked||session!==null;
 ++toggleVersion;control.checked=false;session=null;
 clearWorkspaceStatus(preserveLastImport);
 if(optedIn&&!partsMode)status('Общая база обновилась. Автоматический импорт выключен.');
}
function setPartsMode(enabled){
 if(window.sharedWorkspace?.state?.parts_only===true&&window.sharedWorkspace.state.parts_folder_available===true){
  if(!partsWatcher){
   forgetWorkspaceSession();
   partsWatcher=createPartsWatcher();
   const editor=$('sourceRuleEditor');
   if(editor)editor.hidden=true;
   void window.unifiedReports?.refreshFolder?.();
  }
  return;
 }
 if(partsMode===enabled)return;
 partsMode=enabled;
 control.disabled=enabled;
 if(enabled)forgetWorkspaceSession(true);
 status(enabled?partsUnavailable:'Автоматический импорт выключен.');
}
setPartsMode(Boolean(window.sharedWorkspace?.state?.auto_import_blocked || window.sharedWorkspace?.state?.report_parts));
window.nativeFolderAutoImport=Object.freeze({updateSnapshot,stopForWorkspaceChange,forgetWorkspaceSession,setPartsMode,fileStatus,
 rememberPartsFile:input=>partsWatcher?.register(input),
 pauseParts:()=>partsWatcher?.pause(),
 partsFileIssue:(folder,name)=>partsWatcher?.issue(folder,name),
 partsFileName:(folder,name)=>partsWatcher?.name(folder,name),
 lastSuccessfulImport:folder=>folder&&folder===activeFolder?lastImport:null,
 isEnabled:()=>partsWatcher?partsWatcher.enabled():session!==null});

// Rust owns the file bindings, queue, review and commit. The webview only
// requests user consent, forwards folder notifications and displays status.
// Display-only preference in this app's WebView profile. Never pass its
// fields to a form, a picker, an IPC request or a workspace snapshot.
function localFolderHint(){
 const key='analiz.parts.folder-hint.v1';
 const panel=$('folderHint'),detail=$('folderHintText'),forget=$('forgetFolderHint');
 const name=s=>typeof s==='string'&&s.trim()&&s.length<=255&&!/[\u0000-\u001f\u202a-\u202e\u2066-\u2069]/.test(s);
 const column=n=>Number.isInteger(n)&&n>=1&&n<=16384;
 function describe(raw){
  if(typeof raw!=='string'||raw.length>8192)throw Error();
  const h=JSON.parse(raw);
  if(!h||Object.keys(h).sort().join()!=='file,layout,sheets,source,year'||
     !name(h.file)||/[\\/:]/.test(h.file)||!name(h.source)||
     !(h.year===null||Number.isInteger(h.year)&&h.year>=1900&&h.year<=9999)||
     !Array.isArray(h.sheets)||!h.sheets.every(name)||!Array.isArray(h.layout))throw Error();
  const lines=['«'+h.file+'» · источник «'+h.source+'» · '+(h.year||'год из заголовков'),
    'Листы — '+(h.sheets.length?h.sheets.join(', '):'автоматический выбор')];
  for(const entry of h.layout){
   if(!Array.isArray(entry)||entry.length!==6)throw Error();
   const [sheet,row,work,first,count,amount]=entry;
   if(!name(sheet)||!Number.isInteger(row)||row<1||row>1048576||!column(work)||!column(first)||
      !(count===null||column(count))||!(amount===null||column(amount)))throw Error();
   lines.push(sheet+' — строка заголовков '+row+', столбец работ '+work+', первый день '+first+
    (count?', итог количества '+count:'')+(amount?', итог суммы '+amount:''));
  }
  return lines.join('\n');
 }
 function read(){
  let raw;
  try{raw=window.localStorage.getItem(key);}
  catch{detail.textContent='Не удалось прочитать настройки на этом компьютере.';panel.hidden=false;return;}
  panel.hidden=raw===null;
  if(!panel.hidden){
   try{detail.textContent=describe(raw);}
   catch{detail.textContent='Подсказка повреждена. Удалите её или запомните новые настройки после проверки.';}
  }
 }
 if(panel){
  read();
  forget.addEventListener('click',()=>{
   try{window.localStorage.removeItem(key);}
   catch{detail.textContent='Не удалось удалить подсказку. Повторите попытку.';return;}
   detail.textContent='';panel.hidden=true;
   $('sourceFolderChoose')?.focus();
   $('sourceFolderStatus').textContent='Подсказка удалена. Правила этого сеанса не изменились.';
  });
 }
 return (file,source,options)=>{
  const layout=Object.entries(options.mappings||{}).map(([sheet,m])=>
   [sheet,m.header_row,m.work_col,m.first_day_col,m.total_count_col??null,m.total_amount_col??null]);
  try{
   const raw=JSON.stringify({file,source,year:options.year??null,sheets:options.sheets||[],layout});
   const text=describe(raw);
   window.localStorage.setItem(key,raw);
   detail.textContent=text;panel.hidden=false;
   return true;
  }catch{return false;}
 };
}

function createPartsWatcher(){
 const saveHint=localFolderHint();
 let enabled=false,epoch=0,workspace=null,files=new Map();
 const current=()=>window.sharedWorkspace?.state;
 const hint='Откройте файл из папки для проверки. Выберите источник, проверьте дневной файл с датами в заголовках и задайте правило на сеанс. Папка и правила действуют до закрытия программы.';
 const ready=token=>current()?.parts_only&&current().parts_folder_available&&current().available&&!current().pending&&current().workspace_token===token;
 const describe=file=>(file.reason||'Требует ручной проверки')+'. '+(file.action||'Откройте файл для проверки.');
 let blocked=false;
 function show(result){
  blocked=!!result.error;
  files=new Map(result.files.map(file=>[file.name,file]));
  activeFolder=result.folder;
  enabled=control.checked=result.enabled;
  control.disabled=blocked||!files.size;
  render(result,false);
  notifyStatus();
 }
 function render(result,expanded){
  const manual=result.files.filter(file=>file.state==='manual');
  const n=manual.length,last=n%10,teen=n%100>=11&&n%100<=14;
  const count=!teen&&last===1?'Требует проверки '+n+' файл':
   'Требуют проверки '+n+(!teen&&last>=2&&last<=4?' файла':' файлов');
  const explanation=result.error||(files.size?'Правил в этом сеансе: '+files.size+'. Автоимпорт '+(enabled?'включён':'выключен')+'. Проверяются только последующие изменения этих файлов.':hint);
  status(explanation+' '+count+'.'+(n?' Проверьте вручную:':''));
  const panel=$('sourceAutoStatus');
  for(const file of expanded?manual:manual.slice(0,5)){
   const row=document.createElement('span');
   row.textContent=file.name+' — '+describe(file);
   panel.append(document.createElement('br'),row);
  }
  if(n>5){
   const button=document.createElement('button');
   button.type='button';button.className='button secondary';
   button.textContent=expanded?'Свернуть':'Показать все';
   button.setAttribute('aria-expanded',String(expanded));
   button.addEventListener('click',()=>{render(result,!expanded);panel.querySelector?.('button')?.focus();});
   panel.append(document.createElement('br'),button);
  }
 }
 const empty={folder:null,enabled:false,files:[]};
 async function stop(reset,message){
  const version=++epoch,token=workspace;
  enabled=control.checked=false;
  if(reset){workspace=null;lastImport=null;show(empty);}
  if(token)try{
   const reply=await api.nativePartsWatch({workspaceToken:token,action:{kind:reset?'reset':'pause'}});
   if(version===epoch&&!reset)show(reply);
  }catch{message='Не удалось подтвердить остановку автоимпорта. Закройте программу.';}
  if(version===epoch&&message)status(message);
 }
 const reset=()=>stop(true),pause=()=>stop(false);
 async function register({source,options,review,context,token,rememberHint=false,isCurrent=()=>true}){
  if(enabled||control.checked)throw Error('Выключите автоимпорт перед изменением правил.');
  const version=epoch;
  if(!ready(token)||review.legacyReplacement)throw Error('Проверьте файл и источник заново.');
  if(blocked&&!await window.confirm('Вы сверили сохранённый день, источник и ревизию в базе?'))return false;
  const memory=rememberHint===true?' Подсказка на этом компьютере заменит предыдущую.':'';
  if(!await window.confirm('Задать правило для «'+context.name+'» и источника «'+review.source.name+'» до закрытия программы?'+memory+' Текущую версию сохраните вручную. После включения автоимпорта будут добавляться только новые дни.'))return false;
  if(enabled||version!==epoch||!ready(token)||!isCurrent())throw Error('Повторите проверку файла.');
  workspace=token;
  const result=await api.nativePartsWatch({workspaceToken:token,action:{kind:'register',rule:{
   source,options,folder:context.folder,name:context.name,signature:context.nativeSignature,revision:review.revision,
   sourceId:review.source.id,reviewToken:review.reviewToken
  }}});
  if(version!==epoch||!ready(token))return false;
  if(!isCurrent()){
   await stop(true,'Данные изменились. Проверьте файл и задайте правила заново.');
   return false;
  }
  show(result);
  if(rememberHint===true&&!result.error&&result.folder===context.folder&&files.has(context.name)){
   return saveHint(context.name,review.source.name,options)?'remembered':'unavailable';
  }
  return !result.error;
 }
 let flight=null;
 async function run(action){
  const version=epoch,token=workspace;
  // Coalesce timer and filesystem hints. Only a successful reply can
  // authorize another scan, never a second queued command after a lost reply.
  if(flight?.version===version){flight.pending=true;return;}
  const request=flight={version,pending:false};
  let received=false;
  try{
   const result=await api.nativePartsWatch({workspaceToken:token,action});
   received=true;
   if(version===epoch&&ready(token))show(result);
   if(result.imported&&ready(token)){
    lastImport=Date.now();
    if(await window.nativeWorkspaceRefresh?.()!==true)throw Error('Обновите данные вручную.');
   }
  }catch(error){
   if(version!==epoch&&(received||token!==workspace))return;
   if(received)await stop(false,'Автоимпорт остановлен. '+String(error?.message||error));
   else{
    // The command may have saved data. Drop all old bindings before another opt-in.
    const stopping=epoch;
    await stop(true,'Нет ответа. Сверьте день, источник и ревизию в базе. Проверьте файлы вручную и задайте правила заново.');
    if(stopping+1===epoch)blocked=true;
   }
  }finally{
   if(flight===request)flight=null;
  }
  if(request.pending&&version===epoch&&enabled&&ready(token))return run({kind:'scan'});
 }
 function update(snapshot){
  if(!snapshot)return enabled?stop(false,'Не удалось прочитать папку. Автоимпорт остановлен.'):undefined;
  if(activeFolder&&activeFolder!==snapshot.folder)return reset();
  if((enabled||flight?.version===epoch)&&ready(workspace))return run({kind:'scan'});
 }
 async function toggle(){
  if(!control.checked)return pause();
  const version=++epoch;
  if(blocked||!files.size||!ready(workspace)||!await window.confirm('Включить автоимпорт на этот сеанс? Будут добавляться новые дни без замечаний. Замены и повторное использование файла для другого источника требуют ручной проверки.')){
   if(version===epoch)control.checked=false;
   return;
  }
  if(version!==epoch)return;
  if(!ready(workspace))return reset();
  return run({kind:'enable',folder:activeFolder});
 }
 show(empty);
 return {register,update,toggle,reset,pause,enabled:()=>enabled,
  issue:(folder,name)=>{
   const file=folder===activeFolder&&files.get(name);
   return file?.state==='manual'?describe(file):null;
  },
  name:(folder,name)=>folder===activeFolder?files.get(name)?.label:null,
  fileStatus:(folder,file)=>folder===activeFolder?files.get(file.name)?.state:null};
}
})();
