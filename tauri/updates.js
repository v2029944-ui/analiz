(async function onlineUpdates(){
  'use strict';
  await window.appReady;
  const tauri=window.__TAURI__,panel=document.getElementById('onlineUpdates'),main=document.getElementById('refRoot')||document.querySelector('main');
  if(!tauri?.updater||!panel||!main)return;
  const preview=window.sharedWorkspace?.state?.parts_only===true;
  function previewNumber(version){
    const match=/^2\.0\.0-preview\.([1-9]\d*)$/.exec(version);
    const number=match?Number(match[1]):0;
    return number>=15 && number<=0xffffffff ? number : 0;
  }
  const deferredKey='work-reports-update-deferred-v1',operations=window.tauriOperations;
  let busy=false,update=null;
  panel.append(elem('p','Новая версия скачивается и устанавливается только после подтверждения. Отчёты и настройки сохраняются. Программа закроется на время установки.','muted small'));
  const status=elem('p','Проверка доступности обновлений…','muted small');status.id='appUpdateStatus';
  status.setAttribute('role','status');status.setAttribute('aria-live','polite');
  const actions=elem('div',null,'actions');
  const button=(id,text,style='secondary')=>{const b=elem('button',text,'button '+style);b.id=id;b.type='button';return b;};
  const check=button('checkAppUpdate','Проверить обновления'),install=button('installAppUpdate','Обновить','primary'),notes=button('appUpdateWhatsNew','Что нового');
  install.hidden=notes.hidden=true;actions.append(check,notes,install);panel.append(status,actions);
  const banner=elem('section',null,'panel update-notice');banner.id='appUpdateNotice';banner.hidden=true;banner.setAttribute('aria-label','Доступно обновление программы');
  const title=elem('h2');title.id='appUpdateNoticeTitle';title.setAttribute('role','status');title.setAttribute('aria-live','polite');
  const bannerActions=elem('div',null,'actions'),bannerNotes=button('noticeWhatsNew','Что нового'),later=button('deferAppUpdate','Позже'),bannerInstall=button('noticeInstallUpdate','Обновить','primary');
  const bannerStatus=elem('p',null,'muted small');bannerStatus.id='appUpdateNoticeStatus';bannerStatus.hidden=true;
  bannerStatus.setAttribute('role','status');bannerStatus.setAttribute('aria-live','polite');
  bannerActions.append(bannerNotes,later,bannerInstall);banner.append(title,bannerStatus,bannerActions);main.prepend(banner);
  const management=document.getElementById('refSettings'),badge=elem('span','●','update-badge');badge.id='appUpdateBadge';badge.hidden=true;badge.setAttribute('aria-hidden','true');
  const originalLabel=management?.getAttribute('aria-label')||'Управление';management?.append(badge);
  const dialog=elem('dialog',null,'update-notes');dialog.id='appUpdateNotes';dialog.setAttribute('aria-labelledby','appUpdateNotesHeading');
  const notesHeading=elem('h2');notesHeading.id='appUpdateNotesHeading';const notesBody=elem('div',null,'update-notes-body'),closeNotes=button('closeUpdateNotes','Закрыть');
  dialog.append(notesHeading,notesBody,closeNotes);main.append(dialog);closeNotes.addEventListener('click',()=>dialog.close());
  const message=(text,error=false,showInNotice=false)=>{
    status.textContent=text;status.className=(error?'warn':'muted')+' small';
    bannerStatus.textContent=text;bannerStatus.className=(error?'warn':'muted')+' small';
    bannerStatus.hidden=!update||(!error&&!showInNotice);
    // The settings panel may be hidden while the user initiates an update from Analytics.
    if(update&&error)banner.hidden=false;
  };
  function showNotes(){if(!update)return;notesHeading.textContent='Что нового в версии '+update.version;notesBody.textContent=(typeof update.body==='string'&&update.body.trim())||'Описание изменений для этой версии не опубликовано.';if(!dialog.open)dialog.showModal();}
  notes.addEventListener('click',showNotes);bannerNotes.addEventListener('click',showNotes);
  function showAvailable(manual){
    install.hidden=notes.hidden=badge.hidden=!update;
    if(management)management.setAttribute('aria-label',update?originalLabel+', доступно обновление '+update.version:originalLabel);
    badge.title=update?'Доступна версия '+update.version:'';
    let deferred='';try{deferred=localStorage.getItem(deferredKey)||'';}catch{/* Without preferences, show the notification on each launch. */}
    banner.hidden=!update||(!manual&&deferred===update.version);
    if(update)title.textContent='Доступна новая версия '+update.version;
  }
  later.addEventListener('click',()=>{
    if(!update||busy)return;
    banner.hidden=true;
    try{localStorage.setItem(deferredKey,update.version);}
    catch{message('Уведомление скрыто до перезапуска. Сохранить отсрочку не удалось: локальные предпочтения недоступны.',true);}
  });
  function blocked(){
    const names=operations?.activeCommands||[];
    if(window.sharedWorkspace?.busy||window.sharedWorkspace?.state?.pending||state.desktopSyncing||names.includes('shared_workspace_sync'))return 'Дождитесь завершения синхронизации общей базы и повторите обновление.';
    if(operations?.saves)return 'Дождитесь завершения сохранения данных и повторите обновление.';
    if(state.excelImports||state.folderImport||names.some(name=>/_import_(preview|sheets|folder_context)$|_metric_xlsx_preview$/.test(name)))return 'Завершите импорт или дождитесь окончания проверки Excel и повторите обновление.';
    if(operations?.reads)return 'Дождитесь завершения чтения данных и повторите обновление.';
    return '';
  }
  function lock(value){busy=value;check.disabled=install.disabled=bannerInstall.disabled=later.disabled=value;}
  async function checkUpdate(manual=false){
    if(busy)return;lock(true);
    try{
      if(!await tauri.core.invoke('updater_configured')){if(update){await update.close();update=null;}showAvailable(false);message('В этой сборке онлайн-обновление не настроено: требуется выпуск с ключом проверки подписи.');return;}
      if(update){await update.close();update=null;}
      showAvailable(false);message('Проверяем новую версию…');
      const candidate=await tauri.updater.check({timeout:15000});
      if(preview&&candidate&&(!previewNumber(candidate.currentVersion)||
          previewNumber(candidate.version)<=previewNumber(candidate.currentVersion))){
        await candidate.close();
        throw Error('Ожидалась более новая версия текущего канала Preview.');
      }
      update=candidate;
      message(update?'Доступна версия '+update.version+' (установлена '+update.currentVersion+').':'Установлена актуальная версия.');
      showAvailable(manual);
    }catch(err){showAvailable(false);message('Не удалось проверить обновления: '+(err?.message||String(err))+'. Можно повторить проверку позже.',true);}
    finally{lock(false);}
  }
  async function installUpdate(){
    if(busy||!update)return;
    const reason=blocked();if(reason){message(reason,true);return;}
    lock(true);state.appUpdating=true;if(operations)operations.updating=true;
    const wasInert=main.inert;
    try{
      if(!await confirm('Скачать и установить версию '+update.version+'? Программа закроется. Несохранённые изменения в формах будут потеряны. Сохранённые отчёты и настройки останутся.'))return;
      const changed=blocked();if(changed){message(changed,true);return;}
      main.inert=true;let received=0,total=0;message('Скачиваем обновление…',false,true);
      await update.downloadAndInstall(event=>{
        if(event.event==='Started')total=event.data.contentLength||0;
        if(event.event==='Progress'){received+=event.data.chunkLength;message(total?'Загружено '+Math.min(100,Math.round(received/total*100))+'%':'Загружено '+Math.round(received/1024)+' КБ',false,true);}
        if(event.event==='Finished')message('Проверка подписи и установка обновления…',false,true);
      },{timeout:120000,restartAfterInstall:true});
      message('Обновление передано установщику. Если программа закрылась, дождитесь завершения установки.',false,true);
    }catch(err){message('Обновление не установлено: '+(err?.message||String(err))+'. Можно повторить попытку.',true);}
    finally{main.inert=wasInert;state.appUpdating=false;if(operations)operations.updating=false;lock(false);}
  }
  install.addEventListener('click',installUpdate);bannerInstall.addEventListener('click',installUpdate);
  check.addEventListener('click',()=>checkUpdate(true));
  // Checking the Preview channel is opt-in. Do not contact GitHub at startup.
  if(preview)message('Обновления Preview проверяются только по кнопке «Проверить обновления».');
  else await checkUpdate();
})();
