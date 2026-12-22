/* One installed application; initialize no original full-history handlers. */
(function(){
'use strict';
if(window.appReady)throw Error('Приложение уже запущено.');
const document=window.document;
const startup=document?.getElementById('startupStatus');
const message=document?.getElementById('startupMessage');
const shell=document?.getElementById('refRoot');
window.appReady=Promise.resolve().then(async()=>{
 if(startup){
  if(!window.__TAURI__?.core?.invoke || !window.__TAURI__?.dialog?.open)
   throw Error('Для работы с SQLite запустите настольное приложение «Анализ работ».');
  if([...document.querySelectorAll('link[rel="stylesheet"]')].some(link=>!link.sheet) ||
     window.getComputedStyle(shell).getPropertyValue('--desktop-shell-styles').trim()!=='ready')
   throw Error('Не удалось загрузить оформление. Запустите приложение из полной сборки.');
  if(window.getComputedStyle(shell).getPropertyValue('--desktop-report-scope').trim()!=='ready'){
   shell.setAttribute('data-basic-layout','');
   const warning=document.createElement('p');
   warning.className='basic-layout-notice';warning.setAttribute('role','status');
   warning.textContent='Используется упрощённое оформление. Обновите Microsoft Edge WebView2 для полного отображения отчётов.';
   shell.prepend(warning);
  }
  startup.querySelector('h1').textContent='Открытие приложения';
  message.textContent='Подключение к SQLite…';
 }
 if(typeof window.openGenerationPanel==='function')return window.openGenerationPanel();
 const UI=window.unifiedUI;
 if(!UI)throw Error('Не загружен интерфейс приложения.');
 for(const name of ['unifiedManagement','unifiedReports','unifiedExtended','unifiedAnalytics','databaseBackups']){
  if(typeof window[name]?.init!=='function')throw Error('Не загружен модуль '+name+'.');
 }
 window.unifiedManagement.init(window.showDesktopConfirmation);
 window.unifiedReports.init(window.showDesktopConfirmation);
 for(const name of ['unifiedExtended','unifiedAnalytics','databaseBackups'])window[name].init();
 UI.init();
 await window.sharedWorkspace?.init();
 window.referenceDesktop?.init();
 if(startup){
  startup.hidden=true;
  shell.hidden=false;
 }
 try{await UI.refresh();}
 catch(error){
  if(UI.isIndexingStopped?.(error))return false;
  const active=window.sharedWorkspace?.state;
  if(!active||active.mode!=='shared'||(active.available&&!active.pending))throw error;
  // Settings and automatic reconnection remain usable while the configured share is offline.
 }
 return true;
}).catch(error=>{
 const reason=error?.message||String(error);
 if(startup&&!startup.hidden){
  startup.querySelector('h1').textContent='Интерфейс недоступен';
  message.textContent=reason;
 }else window.unifiedUI?.notice('Не удалось открыть приложение: '+reason,true);
 // Keep the error visible and leave retry to the common SQLite controller.
 return false;
});
})();
