/* Original Excel, calendar and quality surfaces backed by bounded SQLite reads. */
(function(){
'use strict';
let started=false;
function init(showConfirmation){
 if(started)return;started=true;
 const UI=window.unifiedUI,{api,$,el}=UI;
 const {workLabel}=window.analysisSummary;
 const LIMIT=50,kinds={day:'День',week:'Неделя',month:'Месяц'},types={invalid:'Некорректное значение',skipped:'Пропуск строки',mismatch:'Расхождение',warning:'Предупреждение',missing:'Пропущен период',duplicate:'Повторный период',overlap:'Пересечение','empty-name':'Пустое название',import:'Импорт','missing-day':'Пропущен день в Excel','missing-period':'Пропущен период в Excel',other:'Другие замечания'};
 let generation=0,reportTicket=0,calendarTicket=0,qualityTicket=0,detailTicket=0;
 let reportIndex=0,qualityOffset=0;
 let renderedList=null,renderedCalendar=null,renderedQuality=null;
 let year=null,calendarLoading=false;
 let calendarScope=null,calendarRead=null,calendarTimer=null;
 const calendarYears=new Map();
 let sourcePath=null,sheets=[],review=null,reviewContext=null,options=null,importBusy=false,sourceTicket=0,parameterTicket=0;
 const button=(text,fn)=>{const b=el('button',text,'button secondary');b.type='button';b.addEventListener('click',fn);return b;};
 const workspaceState=()=>window.sharedWorkspace?.state;
 const activeWorkspace=()=>workspaceState()?.mode==='shared'?workspaceState().folder:null;
 const workspaceReady=()=>!window.sharedWorkspace||(workspaceState()?.available===true&&!workspaceState().pending);
 let wideSheetRows=[],sourceFolderContext=null,workspaceFolder=activeWorkspace();
 let uploadMode='import',sourceWasChecked=false;
 const uploadPanels={import:$('excelFile').closest?.('.panel'),calendar:$('reportPeriods'),quality:$('qualityHeading').closest?.('.panel')};
 const listPanel=el('section',undefined,'panel');listPanel.id='unifiedSavedReports';
 const uploaded=$('uploadedReports');if(uploaded){uploaded.open=true;listPanel.append(uploaded);$('upload').append(listPanel);}uploadPanels.list=listPanel;
 const rowsPanel=el('section');rowsPanel.id='unifiedReportRows';rowsPanel.hidden=true;
 $('upload').append(rowsPanel);
 let rowsView=null;
 const reportBaseLabel=el('small',undefined,'report-base-label');
 const reportCaption=$('reportCount').parentElement;
 reportCaption.append(reportBaseLabel);
 const databaseDeleteScope=$('databaseDeleteScope');
 const reportsVisible=()=>!$('toolsPage')?.hidden&&($('refNative')?.dataset.panel??'upload')==='upload';
 const reportListActive=()=>uploadMode==='list'&&reportsVisible();
 // Snapshots invalidate even an unchanged revision, e.g. after reconnecting
 // to a restored workspace. The calendar can also keep its two neighbours.
 function reportContext(){
  const w=workspaceState();
  return JSON.stringify([generation,UI.revision,w?.mode,w?.folder,w?.workspace_token,w?.generation,w?.report_parts,w?.available,w?.pending]);
 }
 const requests=new Map();
 async function readOnce(name,key,read){
  const previous=requests.get(name);
  if(previous&&previous.key===key)return previous.promise;
  const request={key,promise:read()};
  requests.set(name,request);
  try{return await request.promise;}
  finally{if(requests.get(name)===request)requests.delete(name);}
 }
 // Keep row identities inside the controller, never expose opaque file
 // anchors or workspace tokens as HTML attributes.
 const rowKeys=new WeakMap();
 function rememberRow(root,opener,valid){
  const key=rowKeys.get(opener),x=window.scrollX,y=window.scrollY;
  const positions=[];
  for(let node=opener.parentElement;node;node=node.parentElement){
   if(node.scrollTop||node.scrollLeft)positions.push([node,node.scrollTop,node.scrollLeft]);
  }
  return ()=>{
   if(!valid()||!reportsVisible())return;
   const target=opener.isConnected?opener:Array.from(root.querySelectorAll('button')).find(b=>rowKeys.get(b)===key);
   if(!target?.isConnected)return;
   target.focus({preventScroll:true});
   for(const [node,top,left]of positions)if(node.isConnected){node.scrollTop=top;node.scrollLeft=left;}
   if(Number.isFinite(y))window.scrollTo?.(x,y);
  };
 }
 const uploadNav=el('div',undefined,'actions');uploadNav.id='unifiedUploadNav';uploadNav.setAttribute('role','group');uploadNav.setAttribute('aria-label','Разделы отчётов');
 const reportViews=[
  ['import','Загрузка','Загрузка отчётов'],['calendar','Календарь отчётов','Календарь отчётов'],
  ['list','Список отчётов','Загруженные отчёты'],['quality','Контроль качества','Контроль качества данных']
 ];
 for(const [mode,title]of reportViews){const b=button(title,()=>openUploadView(mode,true));b.id='unifiedUpload'+mode[0].toUpperCase()+mode.slice(1);b.dataset.uploadMode=mode;uploadNav.append(b);}
 if(uploadPanels.import&&$('additionalMetrics'))$('importAdvanced').append($('additionalMetrics'));
 const workspacePanel=$('sharedWorkspacePanel');
 $('upload').prepend(uploadNav);
 let navigation=0;
 function openUploadView(mode,reuse=false){
  if(!Object.hasOwn(uploadPanels,mode))return;
  ++navigation;
  if(uploadMode==='calendar'&&mode!=='calendar')pruneYears(calendarContext(),year);
  if(mode!=='quality'){cancelSearch();composing=false;}
  if(mode!==uploadMode||!reuse||(rowsView&&!rowsView.current())){
   closeReportRows(false);
   closeIssueDetail();
  }
  uploadMode=mode;
  if(mode==='list'&&uploaded)uploaded.open=true;
  for(const [key,panel]of Object.entries(uploadPanels))if(panel)panel.hidden=key!==mode||(mode==='list'&&Boolean(rowsView));
  for(const b of uploadNav.children)b.setAttribute('aria-pressed',String(b.dataset.uploadMode===mode));
  const title=$('toolsTitle');
  if(title&&!rowsView&&$('refNative')?.dataset.panel==='upload')title.textContent=reportViews.find(([key])=>key===mode)[2];
  if(workspacePanel)workspacePanel.hidden=mode!=='import';
  return refreshUpload(reuse);
 }
 async function openDestination(mode,opener){
  window.referenceDesktop.openPanel('upload',opener);
  await Promise.resolve();
  if(reportsVisible())return openUploadView(mode,true);
 }
 function closeReportRows(restoreFocus=true){
  if(!rowsView)return false;
  const {restore,backText,backLabel}=rowsView;
  rowsView=null;rowsPanel.hidden=true;rowsPanel.replaceChildren();
  if(uploadMode==='list')listPanel.hidden=false;
  const back=$('backBtn'),title=$('toolsTitle');
  if(title&&$('refNative')?.dataset.panel==='upload')title.textContent='Загруженные отчёты';
  if(back){
   back.textContent=backText;
   if(backLabel===null)back.removeAttribute('aria-label');else back.setAttribute('aria-label',backLabel);
  }
  if(restoreFocus)restore();
  return true;
 }
 function openReportRows(report,revision,opener,current) {
  if(!current()||rowsView)return;
  const back=$('backBtn'),title=$('toolsTitle');
  const view={current,restore:rememberRow($('reports'),opener,current),backText:back?.textContent,backLabel:back?.getAttribute('aria-label')??null};
  rowsView=view;
  const kind=reportKinds[report.report_type]?.[0];
  const heading=(kind?kind+' отчёт · ':'Отчёт · ')+periodText(report.start,report.end);
  if(title){title.textContent=heading;title.focus({preventScroll:true});}
  if(back){back.textContent='К списку отчётов';back.removeAttribute('aria-label');}
  const remarks=report.warnings>0?qualityAction(report,'Открыть замечание'):null;
  const work=reportRows(report,revision,()=>rowsView===view&&current(),remarks);
  const scope=el('p',databaseScope().label,'muted report-work-source');
  if(report.source_name)scope.textContent+=' · '+report.source_name;
  rowsPanel.replaceChildren(scope,work.section);
  listPanel.hidden=true;rowsPanel.hidden=false;
  window.scrollTo?.(0,0);
  return work.load(0);
 }
 if(uploadPanels.import){const intro=uploadPanels.import.querySelector('p');if(intro)intro.textContent='Выберите книгу → проверьте распознавание → просмотрите результат и сохраните отчёты.';for(const p of uploadPanels.import.querySelectorAll('p'))if(p.id==='ordinaryImportHint')p.textContent='Укажите дату первого периода. Даты отдельных наборов можно изменить после проверки файла.';}
 $('excelFileStatus').textContent='Выбрать файл Excel…';
 const calendarHeading=$('calendarHeading');
 if(calendarHeading){
  const description=calendarHeading.parentElement.querySelector('p');
  if(description)description.textContent='Отсутствующий отчёт не считается нулём. Количество отчётов само по себе не подтверждает полноту периода.';
  $('calendarPrev').textContent='← Предыдущий год';
  $('calendarNext').textContent='Следующий год →';
 }
 const wideManual=el('details');wideManual.id='unifiedWideManual';wideManual.append(el('summary','Указать столбцы вручную'));

 const plural=new Intl.PluralRules('ru'),reportNoun=count=>({one:'отчёт',few:'отчёта',many:'отчётов',other:'отчёта'}[plural.select(count)]);
 const rowNoun=count=>({one:'строка',few:'строки',many:'строк',other:'строки'}[plural.select(count)]);
 const reportKinds={day:['Дневной','дневных'],week:['Недельный','недельных'],month:['Месячный','месячных']};
 const issueNoun=count=>({one:'замечание',few:'замечания',many:'замечаний',other:'замечания'}[plural.select(count)]);
 const displayDate=value=>typeof value==='string'?value.replace(/^(\d{4})-(\d\d)-(\d\d)$/,'$3.$2.$1'):value;
 const amountFormat=new Intl.NumberFormat('ru-RU',{minimumFractionDigits:2,maximumFractionDigits:20});
 const show=v=>v===null||v===undefined?'—':String(v);
 const live=(rev,ticket,current)=>UI.revision===rev&&ticket===current;
 function status(id,text){$(id).textContent=text;}
 function updateSelectedBook(){
  const book=$('uploadSelectedBook');if(!book)return;
  book.hidden=!sourcePath;
  book.textContent=sourcePath?'Выбранная книга: '+sourcePath.split(/[\\/]/).pop():'';
 }
 function page(root,caption,headers,rows,help){
  root.replaceChildren();
  const wrap=el('div',undefined,'table-scroll'),table=el('table');table.append(el('caption',caption));
  const head=el('thead'),hr=el('tr');for(const h of headers){const th=el('th',h);th.scope='col';hr.append(th);}head.append(hr);table.append(head);
  const body=el('tbody');for(const row of rows){const tr=el('tr');for(const value of row){const td=el('td');if(value&&typeof value==='object'&&value.nodeType)td.append(value);else td.textContent=show(value);tr.append(td);}body.append(tr);}table.append(body);wrap.append(table);
  if(help){const section=el('section');section.append(wrap);root.append(section);UI.tableHelp(section,table,headers,help);}
  else root.append(wrap);
  return {wrap,body};
 }
 function reportFilter(extra={}){return {report_type:null,organization:null,from:null,to:null,...extra};}
 const reportPager=el('div',undefined,'reports-page-footer'),reportPageStatus=el('span','');
 reportPager.id='unifiedReportsPager';reportPageStatus.id='unifiedReportsPage';reportPageStatus.setAttribute('role','status');
 reportPager.append(reportPageStatus);$('reports').after(reportPager);
 const selectedReportIds=new Set(),selectionLimit=500;
 let reportSummary=null,listContext=null,deleteReportsBusy=false,updatePageSelection=null,deletionPeriod=null;
 const deleteSelected=button('Удалить выбранные…',()=>deleteReports({kind:'selected',ids:[...selectedReportIds]},deleteSelected));
 const choosePeriod=button('Выбрать период…',chooseDeletionPeriod);
 const deletePeriod=button('Удалить отчёты за период…',()=>{
  if(deletionPeriod?.context.current())return deleteReports(deletionPeriod.scope,deletePeriod,deletionPeriod.context);
 });
 deleteSelected.id='unifiedDeleteSelectedReports';deletePeriod.id='unifiedDeletePeriodReports';
 choosePeriod.id='unifiedChooseDeletionPeriod';
 for(const control of [deleteSelected,deletePeriod]){
  control.className='button danger-button report-delete-outline';
  control.setAttribute('aria-haspopup','dialog');
 }
 choosePeriod.setAttribute('aria-haspopup','dialog');
 const selectionStatus=el('span','');selectionStatus.setAttribute('role','status');
 const periodScope=el('p');
 periodScope.setAttribute('role','status');
 const hasBulkDeletion=Boolean(api.unifiedReportDeletionCount&&api.unifiedDeleteReports);
 if(hasBulkDeletion){
  const actions=el('div',undefined,'actions report-delete-actions');actions.setAttribute('role','group');actions.setAttribute('aria-label','Удаление отчётов');
  actions.append(selectionStatus,deleteSelected);
  $('reports').before(actions);
  const periodDeletion=el('section',undefined,'panel danger report-delete-actions report-delete-period');
  const heading=el('h3','Удаление отчётов за период');heading.id='reportDeletePeriodHeading';
  periodDeletion.setAttribute('aria-labelledby',heading.id);
  const periodActions=el('div',undefined,'report-delete-period-actions');
  periodActions.append(choosePeriod,deletePeriod);
  periodDeletion.append(heading,periodScope,el('p','Группы и исходные файлы Excel сохранятся.','muted'),periodActions);
  uploaded.after(periodDeletion);
 }
 function syncDeletionActions(){
  const unavailable=!workspaceReady()||!Number.isSafeInteger(UI.revision)||!reportSummary?.reports||listContext!==reportContext();
  const chosen=deletionPeriod?.context.current()?deletionPeriod:null;
  deleteSelected.disabled=unavailable||!selectedReportIds.size;
  choosePeriod.disabled=unavailable||!window.referenceCalendar;
  deletePeriod.disabled=unavailable||!chosen||!(chosen.count>0);
  for(const control of [deleteSelected,choosePeriod,deletePeriod]){
   control.setAttribute('aria-busy',String(deleteReportsBusy));
   control.setAttribute('aria-disabled',String(deleteReportsBusy||control.disabled));
  }
  selectionStatus.textContent='Выбрано: '+selectedReportIds.size;
  choosePeriod.textContent=chosen?'Выбрать другой период':'Выбрать период…';
  const scopeLabel=databaseScope().label;
  const countLabel=chosen?.error?'Не удалось определить число отчётов':
   chosen?.count===null?'Проверка отчётов…':chosen?chosen.count+' '+reportNoun(chosen.count):'';
  periodScope.textContent=chosen?scopeLabel+' · '+periodText(chosen.scope.from,chosen.scope.to)+' · '+countLabel:scopeLabel;
  updatePageSelection?.();
 }
 function databaseScope(){
  const selected=workspaceState();
  return selected?.mode==='shared'
   ?{label:'Общая база · '+selected.folder,target:'общей базы «'+selected.folder+'»'}
   :{label:workspaceReady()?'Личная база':'База не определена',target:'личной базы'};
 }
 function updateDatabaseDeleteScope(){
  if(!workspaceReady()){databaseDeleteScope.textContent='Активная база недоступна';return;}
  const reports=UI.snapshot?.reports;
  if(!Number.isSafeInteger(reports)||reports<0){databaseDeleteScope.textContent='Число отчётов уточняется…';return;}
  const scope=databaseScope().label;
  const count=reports===1?'Будет удалён 1 отчёт':reports?'Будут удалены все '+reports.toLocaleString('ru-RU')+' '+reportNoun(reports):'Нет отчётов для удаления';
  databaseDeleteScope.textContent=scope+' · '+count;
 }
 function sharedGenerationArgs(workspace){return workspace?.report_parts?[workspace.generation]:[];}
 function deletionContext(){
  const rev=UI.revision,currentGeneration=generation,workspace=workspaceState();
  const key=reportContext();
  return {rev,workspace,current:()=>key===listContext&&reportContext()===key&&UI.revision===rev&&generation===currentGeneration&&reportListActive()&&workspaceReady()&&
   workspaceState()?.workspace_token===workspace?.workspace_token&&
   (!workspace?.report_parts||workspaceState()?.generation===workspace.generation)};
 }
 function chooseDeletionPeriod(){
  if(deleteReportsBusy)return;
  const cal=window.referenceCalendar,context=deletionContext();
  const dates={has:date=>cal.valid(date)&&Number(date.slice(0,4))<=9998};
  const chosen=deletionPeriod?.context.current()?deletionPeriod:null;
  const latest=reportSummary?.latest||'';
  const initial=chosen?.date||(dates.has(latest)?latest:new Date().toISOString().slice(0,10));
  const available={...dates,values:function*(){yield initial;}};
  cal.open({anchor:choosePeriod,title:'Период удаления отчётов',initial,unit:chosen?.unit||'week',allowed:available,
   variants:new Map(['week','month','year'].map(unit=>[unit,available])),apply:async(date,unit)=>{
    if(!context.current())return;
    const [from,to]=cal.period(date,unit);
    const scope={kind:'period',from,to};
    const draft={context,date,unit,scope,count:null,error:false};
    deletionPeriod=draft;
    syncDeletionActions();
    try{
     const count=await api.unifiedReportDeletionCount(context.rev,scope);
     if(!Number.isSafeInteger(count)||count<0)throw Error('Не удалось определить число отчётов.');
     draft.count=count;
    }catch(error){
     draft.error=true;
     if(deletionPeriod===draft&&context.current())UI.notice?.(window.analizUserError?.(error)||String(error.message||error),true);
    }finally{
     if(deletionPeriod===draft&&context.current())syncDeletionActions();
    }
   }});
 }
 function reportDeletionDialog({title,intro,summary,detail,action,confirm=false}){
  const dialog=el('dialog',undefined,'report-deletion-dialog');
  dialog.id='reportDeletionDialog';
  dialog.dataset.kind=confirm?'confirm':'result';
  const heading=el('h2',title),description=el('p',intro,'report-deletion-intro');
  heading.id='reportDeletionTitle';description.id='reportDeletionIntro';
  dialog.setAttribute('aria-labelledby',heading.id);
  dialog.setAttribute('aria-describedby',description.id);
  dialog.append(heading,description,el('p',summary,'report-deletion-summary'));
  if(detail)dialog.append(el('p',detail,'report-deletion-detail'));
  const actions=el('div',undefined,'actions report-deletion-actions');
  const accept=el('button',action);accept.type='button';
  accept.className=confirm?'button danger-button':'button primary';
  const cancel=el('button','Отмена','button secondary');cancel.type='button';
  if(confirm)actions.append(cancel);
  actions.append(accept);dialog.append(actions);
  return showConfirmation({dialog,host:$('refNative'),initialFocus:confirm?cancel:accept,
   choices:confirm?[[cancel,false],[accept,true]]:[[accept,true]],dismissed:false});
 }
 async function deleteReports(scope,opener,{rev,current,workspace}=deletionContext()){
  if(deleteReportsBusy||!Number.isSafeInteger(rev)||!current())return;
  deleteReportsBusy=true;syncDeletionActions();
  let openedDialog=false;
  try{
   const count=await api.unifiedReportDeletionCount(rev,scope);
   if(!current())return;
   if(!Number.isSafeInteger(count)||count<0)throw Error('Не удалось определить число отчётов.');
   if(!count){UI.notice?.('За выбранный период отчётов нет.');return;}
   const quantity=count+' '+reportNoun(count),{target}=databaseScope(),byPeriod=scope.kind==='period';
   openedDialog=true;
   const confirmed=await reportDeletionDialog({
    title:'Удалить отчёты из '+target+'?',
    intro:byPeriod?'Проверьте выбранный период и количество отчётов.':'Проверьте количество выбранных отчётов.',
    summary:byPeriod?periodText(scope.from,scope.to)+' · '+quantity:quantity,
    detail:(byPeriod?'Будут удалены отчёты, полностью входящие в выбранные даты. ':'')+'Группы и исходные файлы Excel сохранятся.'+
     ((workspace?.personal_excel||workspace?.report_parts) && !byPeriod && count===1 ? ' Если день составной, будут удалены все его части.' : ''),
    action:'Удалить '+quantity,confirm:true,
   });
   if(!confirmed)return;
   if(!current())throw Error('Данные изменились. Проверьте список отчётов заново.');
   const receipt=await api.unifiedDeleteReports(rev,scope,count,...sharedGenerationArgs(workspace));
   reportSummary=null;selectedReportIds.clear();
   try{await UI.refresh();}
   catch(error){UI.notice?.('Отчёты удалены, но не удалось обновить список: '+String(error.message||error),true);return;}
   const summary='Из '+target+' удалено '+receipt.deleted+' '+reportNoun(receipt.deleted)+'.';
   if(reportListActive()){
    try{await reportDeletionDialog({title:'Отчёты удалены',intro:'Группы и исходные файлы Excel сохранены.',summary,action:'Готово'});}
    catch(error){UI.notice?.(summary+' '+String(error.message||error),true);}
   }else UI.notice?.(summary);
  }catch(error){UI.notice?.('Не удалось удалить отчёты: '+String(error.message||error),true);}
  finally{
   deleteReportsBusy=false;syncDeletionActions();
   if(openedDialog&&reportListActive()){
    const focus=opener.isConnected&&!opener.disabled?opener:$('toolsTitle');
    focus?.focus({preventScroll:true});
   }
  }
 }
 syncDeletionActions();
 window.sqlRowScroll.retire($('qualityPrev'),$('qualityNext'));
 $('qualityPage').parentElement.className='reports-page-footer';
 async function reportOrgs(id,root,rev,index=0,itemTag='span'){
  const key=reportContext(),current=()=>UI.revision===rev&&key===reportContext()&&root.isConnected;
  try{
   const {rows,total_rows:total}=await api.managementReportOrgWindow(rev,id,index,LIMIT);
   if(!current())return;
   root.replaceChildren(...rows.map(row=>el(itemTag,itemTag==='li'?row[1]:row[1]+' ')));
   if(!rows.length)root.append(el(itemTag,'Подразделения не указаны.'));
   root.dataset.sqlScrollHost='report-organizations';
   if(itemTag!=='li'||total>LIMIT)window.sqlRowScroll.attach(root,{index,size:LIMIT,count:rows.length,total,label:'Подразделения отчёта',go:i=>current()&&reportOrgs(id,root,rev,i,itemTag)});
   else window.sqlRowScroll.reset(root);
  }catch(error){if(current()){window.sqlRowScroll.reset(root);root.replaceChildren(el(itemTag,'Не удалось прочитать подразделения: '+String(error.message||error)));}}
 }
 function enableReportCellNavigation(tableBody){
  const cells=Array.from(tableBody.children,row=>Array.from(row.children));
  let active=cells[0][0];
  for(const row of cells)for(const cell of row)cell.tabIndex=cell===active?0:-1;
  function activate(cell){
   if(active===cell)return;
   active.tabIndex=-1;
   active=cell;active.tabIndex=0;
  }
  tableBody.addEventListener('focusin',event=>{
   if(event.target.parentElement?.parentElement===tableBody)activate(event.target);
  });
  tableBody.addEventListener('keydown',event=>{
   const cell=event.target;
   if(event.defaultPrevented||event.altKey||event.ctrlKey||event.metaKey||event.shiftKey||
      cell.parentElement?.parentElement!==tableBody)return;
   let row=Array.prototype.indexOf.call(tableBody.children,cell.parentElement);
   let column=cells[row].indexOf(cell);
   switch(event.key){
    case 'ArrowUp':row=Math.max(0,row-1);break;
    case 'ArrowDown':row=Math.min(cells.length-1,row+1);break;
    case 'ArrowLeft':column=Math.max(0,column-1);break;
    case 'ArrowRight':column=Math.min(cells[row].length-1,column+1);break;
    case 'Home':column=0;break;
    case 'End':column=cells[row].length-1;break;
    default:return;
   }
   event.preventDefault();
   const next=cells[row][column];
   if(next!==cell){activate(next);next.focus();}
  });
 }
 function renderReportSourceBreakdown(section,sources){
  section.replaceChildren();
  section.hidden=!sources?.length;
  if(section.hidden)return;
  const list=el('ul');
  for(const source of sources){
   const item=el('li');
   item.append(el('strong',source.name));
   if(!source.present)item.append(' — Часть отсутствует');
   else {
    const amount=source.known_amount;
    const summary=source.rows===0?'Нет строк работ':amount===null?'Сумма неизвестна':
     (source.rows_without_amount?'Известная сумма: ':'Сумма: ')+UI.fmt(amount,'amount');
    item.append(' — '+summary+' · Подразделений с отчётом: '+source.organizations);
    if(source.rows_without_amount)item.append(' · Строк без суммы: '+source.rows_without_amount);
   }
   list.append(item);
  }
  section.append(el('h3','Источники отчёта'),list);
 }
 function reportRows(report, rev, current, remarks) {
  const section=el('section',undefined,'report-work-rows');
  const status=el('p','','muted'),body=el('div');
  status.setAttribute('role','status');
  let index=0,pending=false,firstRow=null,lastRow=null;
  const previous=button('← Предыдущая',()=>load(index-1));
  const next=button('Следующая →',()=>load(index+1));
  const controls=el('div',undefined,'actions');
  controls.append(previous,next);
  const heading=el('div',undefined,'report-work-heading');
  const title=el('h2','Выполненные работы');title.id='reportWorkHeading';
  heading.append(title);
  if(remarks)heading.append(remarks);
  const note=el('p','Тире означает, что значение отсутствует в исходном отчёте.','muted report-work-note');
  note.hidden=true;
  const breakdown=el('section',undefined,'report-source-breakdown');breakdown.hidden=true;
  section.append(heading,breakdown,status,body,note,controls);
  controls.hidden=true;
  async function load(requested) {
   if(pending||requested<0||!current()||!section.isConnected)return;
   pending=true;previous.disabled=next.disabled=true;
   section.setAttribute('aria-busy','true');status.textContent='Загрузка строк…';
   try {
    const args=[rev,report.id,requested,LIMIT];
    if(requested===index+1&&Number.isSafeInteger(lastRow))args.push({after:lastRow});
    if(requested===index-1&&Number.isSafeInteger(firstRow))args.push({before:firstRow});
    const {rows,total_rows:total,source_breakdown:sources}=await api.managementReportRowsWindow(...args);
    if(!current()||!section.isConnected)return;
    if(requested===0)renderReportSourceBreakdown(breakdown,sources);
    index=requested;
    firstRow=rows[0]?.row_index??null;
    lastRow=rows.at(-1)?.row_index??null;
    body.replaceChildren();
    if(rows.length){
     const {wrap:scroll,body:tableBody}=page(body,'Работы выбранного отчёта',['Работа','Подразделение','Количество','Сумма','Статус'],
      rows.map(row=>[
       workLabel(row.work),row.organization,UI.fmt(row.count,'count'),UI.fmt(row.amount,'amount'),
       row.count===null?el('span','Количество отсутствует','warn'):
        row.amount===null?el('span','Сумма отсутствует','warn'):'—',
      ]));
     scroll.setAttribute('role','region');
     scroll.setAttribute('aria-labelledby',title.id);
     scroll.setAttribute('aria-description','Стрелки перемещают фокус по ячейкам. Home и End переходят к началу и концу строки.');
     enableReportCellNavigation(tableBody);
     status.textContent=total>LIMIT?'Строки '+(index*LIMIT+1)+'–'+(index*LIMIT+rows.length)+' из '+total:'';
     note.hidden=!rows.some(row=>row.count===null||row.amount===null);
    }else status.textContent='В отчёте нет строк работ.';
    controls.hidden=total<=LIMIT;
    previous.disabled=index===0;next.disabled=(index+1)*LIMIT>=total;
   }catch(error){
    if(!current()||!section.isConnected)return;
    status.textContent='Не удалось загрузить строки: '+String(error.message||error);
    body.append(button('Повторить загрузку',event=>{event.currentTarget.remove();void load(requested);}));
   }finally{
    pending=false;section.setAttribute('aria-busy','false');
   }
  }
  return {section,load};
 }
 const fullDate=new Intl.DateTimeFormat('ru',{day:'numeric',month:'long',timeZone:'UTC'});
 function periodText(start,end){
  if(!validDate(start)||!validDate(end))return start+' — '+end;
  const first=fullDate.format(new Date(start+'T00:00:00Z')),last=fullDate.format(new Date(end+'T00:00:00Z'));
  const year=start.slice(0,4),endYear=end.slice(0,4);
  if(start===end)return first+' '+year;
  if(start.slice(0,7)===end.slice(0,7))return Number(start.slice(8))+'–'+last+' '+year;
  return first+(year===endYear?'':' '+year)+' – '+last+' '+endYear;
 }
 let qualityReportId=null;
 // These three restrictions belong to the report link, not to a manual search.
 function unlinkReport(edited){
  if(!qualityReportId)return;
  qualityReportId=null;
  for(const id of ['qualityFrom','qualityTo','qualityReportSource']){
   if(id!==edited&&!(edited==='range'&&id!=='qualityReportSource')){
    $(id).value='';window.referenceCalendar?.syncField?.($(id));
   }
  }
  syncQualityCalendar();
 }
 function qualityAction(report,title='Контроль качества',context=reportContext()){
  const action=button(title,()=>{
   if(context!==reportContext())return;
   $('qualitySource').value='saved';syncQualityPeriods();
   $('qualityPeriod').value='all';setQualityDates(report.start,report.start);
   $('qualitySearch').value='';$('qualityOrg').value='all';$('qualityType').value='all';
   $('qualityReportSource').value=report.source_name||'';qualityReportId=report.id;
   clearReportFilter.textContent='Снять фильтр отчёта «'+periodText(report.start,report.end)+'»';
   qualityOffset=0;void openUploadView('quality');uploadNav.scrollIntoView({block:'start',behavior:'smooth'});
  });
  return action;
 }
 function reportCard(r,rev,{position,showOrganizations=false,pageChecks,listKind,context=reportContext(),sourceCurrent}={}){
  const inTable=Number.isInteger(position);
  const workspace=workspaceState(),token=workspace?.workspace_token;
  const page=reportTicket;
  const current=()=>UI.revision===rev&&workspaceReady()&&reportContext()===context&&card.isConnected&&
   (inTable?reportListActive()&&page===reportTicket:uploadMode==='calendar'&&reportsVisible()&&sourceCurrent());
  const card=inTable?el('tr',undefined,'report-record'):el('section',undefined,'calendar-source');
  const kind=kinds[r.report_type]||r.report_type;
  const period=inTable?periodText(r.start,r.end):displayDate(r.start)+' — '+displayDate(r.end);
  if(inTable){card.dataset.start=r.start;card.dataset.end=r.end;}
  const metadata=inTable?el('div',undefined,'report-metadata'):card;
  const periodTitle=el('strong',listKind?period:kind+' · '+period);
  if(!inTable)metadata.append(periodTitle);
  metadata.append(el('p','Excel: '+(r.source_name||'источник не сохранён')));
  if(!inTable)metadata.append(el('p','Строк: '+show(r.rows)+' · '+(r.amount==null?'Полная сумма':'Сумма')+': '+UI.fmt(r.amount,'amount')+' · Замечаний: '+show(r.warnings)));
  const actions=el('div',undefined,'report-card-actions');
  actions.append(qualityAction(r,undefined,context));
  if(inTable&&hasBulkDeletion){
   const selectCell=el('td'),check=el('input');check.type='checkbox';
   check.checked=selectedReportIds.has(r.id);check.setAttribute('aria-label','Выбрать отчёт '+displayDate(r.start)+' — '+displayDate(r.end)+(r.source_name?' · '+r.source_name:''));
   check.addEventListener('change',()=>{
    if(deleteReportsBusy||!current()){check.checked=selectedReportIds.has(r.id);return;}
    if(!check.checked)selectedReportIds.delete(r.id);
    else if(selectedReportIds.size<selectionLimit)selectedReportIds.add(r.id);
    else{check.checked=false;UI.notice?.('Можно выбрать до '+selectionLimit+' отчётов. Для большего числа используйте удаление за период или очистку в разделе «Базы данных».');}
    syncDeletionActions();
   });
   const label=el('label');label.append(check);
   selectCell.className='report-select';pageChecks.set(r.id,check);selectCell.append(label);card.append(selectCell);
  }
  if(showOrganizations){
   const list=el('ul',undefined,'calendar-source-organizations');
   list.append(el('li','Загрузка…'));card.append(el('h6','Подразделения'),list);
   void reportOrgs(r.id,list,rev,0,'li');
  }else{
   const orgs=el('details'),list=el('p');orgs.append(el('summary','Подразделения ('+r.organizations+')'),list);
   let loaded=false;orgs.addEventListener('toggle',()=>{if(orgs.open&&!loaded){loaded=true;void reportOrgs(r.id,list,rev);}});metadata.append(orgs);
  }
  if(!inTable)card.append(actions);
  if(api.nativeDeleteReport){let deleting=false;const action=button('Удалить отчёт',async()=>{
   if(deleting||!current())return;deleting=true;action.disabled=true;
   const destination=inTable?' из '+databaseScope().target:'';
   let cancelled=false;
   const partsNote=(workspace?.personal_excel||workspace?.report_parts) && r.report_type==='day' ? ' Если день составной, будут удалены все его части.' : '';
   try{if(await window.confirm('Удалить отчёт '+displayDate(r.start)+' — '+displayDate(r.end)+destination+'?'+partsNote)!==true){cancelled=current();return;}
    if(!current())throw Error('Данные изменились. Обновите список отчётов.');
    const pageBefore=reportIndex;
    await api.nativeDeleteReport(rev,r.id,...sharedGenerationArgs(workspace));
    try{
     await UI.refresh();
     if(inTable&&reportListActive()&&workspaceState()?.workspace_token===token){
      const count=UI.snapshot?.reports;
      if(Number.isSafeInteger(count)){
       const canRestoreFocus=()=>{
        const focused=document.activeElement;
        return !deleteReportsBusy&&(!focused||focused===document.body||focused===action);
       };
       const restoreFocus=canRestoreFocus();
       await loadReports(Math.min(pageBefore,Math.max(0,Math.ceil(count/LIMIT)-1)));
       // The reload can finish after the user has moved to another action.
       if(restoreFocus&&canRestoreFocus()&&reportListActive()&&workspaceState()?.workspace_token===token){
        const rows=$('reports').querySelectorAll('.report-record');
        const next=rows[Math.min(position,rows.length-1)]?.querySelector('summary')||uploaded.querySelector('summary');
        next?.focus({preventScroll:true});next?.scrollIntoView({block:'nearest'});
       }
      }
     }
    }catch(error){UI.notice?.('Отчёт удалён из SQLite, но не удалось обновить отображение: '+String(error.message||error)+'. Обновите данные.',true);}
   }catch(error){UI.notice?.('Не удалось удалить отчёт: '+String(error.message||error),true);}finally{
    deleting=false;action.disabled=false;
    if(cancelled)action.focus({preventScroll:true});
   }
  });action.className='button danger-button';actions.append(action);}

  if(r.shared_source_artifact)metadata.append(el('p','В контроле качества доступны общие замечания по исходному файлу.','muted small'));
  if(inTable){
   const periodCell=el('td'),remarks=el('td',r.warnings===0?'Нет':show(r.warnings),'report-number'),menuCell=el('td',undefined,'report-actions-cell');
   const disclosure=el('details',undefined,listKind?'report-period uniform-report-period':'report-period'),trigger=el('summary');
   const detailRow=el('tr',undefined,'report-details-row'),detailCell=el('td');
   detailCell.colSpan=hasBulkDeletion?6:5;
   metadata.id='reportDetails'+position;
   trigger.setAttribute('aria-controls',metadata.id);
   trigger.append(periodTitle);disclosure.append(trigger);periodCell.append(disclosure);
   metadata.append(actions);
   detailCell.append(metadata);detailRow.append(detailCell);
   if(r.warnings>0){
    const word={one:'замечание',few:'замечания',many:'замечаний',other:'замечания'}[plural.select(r.warnings)];
    const link=qualityAction(r,r.warnings+' '+word,context);link.className='report-warning-link';remarks.replaceChildren(link);
   }
   const canOpenRows=Boolean(api.managementReportRowsWindow);
   const open=button('Открыть',()=>{
    if(canOpenRows)return openReportRows(r,rev,open,current);
    if(current())disclosure.open=!disclosure.open;
   });
   open.className='button report-open-action';
   rowKeys.set(open,r.id);
   open.setAttribute('aria-controls',canOpenRows?rowsPanel.id:metadata.id);
   if(!canOpenRows){
    open.setAttribute('aria-expanded','false');
    disclosure.addEventListener('toggle',()=>{
     open.textContent=disclosure.open?'Свернуть':'Открыть';
     open.setAttribute('aria-expanded',String(disclosure.open));
    });
   }
   menuCell.append(open);
   remarks.className='report-number';
   card.append(periodCell,el('td',show(r.rows),'report-number'),el('td',UI.fmt(r.amount,'amount'),'report-number'),remarks,menuCell);
   return [card,detailRow];
  }
  return card;
 }
 function loadReports(index=reportIndex,pageSummary,reuse=false){
  const key=reportContext();
  if(key!==listContext){
   listContext=key;reportSummary=null;selectedReportIds.clear();deletionPeriod=null;syncDeletionActions();
   window.sqlRowScroll.reset($('reports'));$('reports').replaceChildren();status('reportCount','');
   if(reuse)index=0;
  }
  const view=JSON.stringify([key,index]);
  if(reuse&&renderedList===view)return;
  reportIndex=index;
  return readOnce('list',view,()=>readReports(index,pageSummary,key,view));
 }
 async function readReports(index,pageSummary,key,view){
  const rev=UI.revision,ticket=++reportTicket,root=$('reports');
  renderedList=null;
  updatePageSelection=null;
  const current=()=>live(rev,ticket,reportTicket)&&workspaceReady()&&reportContext()===key;
  reportBaseLabel.textContent=databaseScope().label;
  if(!workspaceReady()){
   reportSummary=null;selectedReportIds.clear();syncDeletionActions();window.sqlRowScroll.reset(root);
   root.replaceChildren();status('reportCount','Активная база временно недоступна.');reportPageStatus.textContent='';return;
  }
  if(!Number.isSafeInteger(rev)){reportPageStatus.textContent='Данные обновляются';return;}
  try{
   const filter=reportFilter();
   const [{rows,total_rows:total},summary]=await Promise.all([
    api.managementReportWindow(rev,filter,index,LIMIT),
    pageSummary??api.managementReportSummary(rev,filter)
   ]);
   if(!current())return;
   if(!Array.isArray(rows)||rows.length>LIMIT)throw Error('Некорректная страница отчётов');
   reportSummary=summary;syncDeletionActions();
   const complete=index===0&&rows.length===total&&total>0;
   const listKind=complete&&rows.every(r=>r.report_type===rows[0].report_type)?reportKinds[rows[0].report_type]:null;
   const reportLabel=summary.reports+' '+(listKind?(plural.select(summary.reports)==='one'?listKind[0].toLowerCase():listKind[1])+' ':'')+reportNoun(summary.reports);
   const starts=complete?rows.map(r=>r.start).sort():[];
   const ends=complete?rows.map(r=>r.end).sort():[];
   const dateLabel=validDate(starts[0])&&validDate(ends.at(-1))?' · '+periodText(starts[0],ends.at(-1)):'';
   status('reportCount',reportLabel+dateLabel);
   reportBaseLabel.textContent=summary.rows+' '+rowNoun(summary.rows)+' · Сумма '+UI.fmt(summary.amount,'amount')+
    (Number.isFinite(summary.amount)&&summary.reports>0?' · Единица суммы не указана':'');
   root.replaceChildren();
   const table=el('table',undefined,'saved-reports-table'),head=el('thead'),header=el('tr'),body=el('tbody');
   const pageChecks=new Map();
   if(hasBulkDeletion){
    const cell=el('th',undefined,'report-select');
    cell.scope='col';cell.setAttribute('aria-label','Выбор отчёта');header.append(cell);
    updatePageSelection=()=>{
     for(const [id,input] of pageChecks)input.checked=selectedReportIds.has(id);
    };
   }
   for(const title of [listKind?listKind[0]+' отчёт':'Период','Строки','Сумма','Замечания','Действие']){
    const th=el('th',title);th.scope='col';
    if(['Строки','Сумма','Замечания'].includes(title))th.className='report-number';
    if(title==='Действие')th.className='report-actions-cell';
    header.append(th);
   }
   head.append(header);table.append(head,body);
   if(rows.length){
    const viewport=el('div',undefined,'table-scroll');
    viewport.tabIndex=0;viewport.setAttribute('role','region');viewport.setAttribute('aria-label','Таблица загруженных отчётов');
    viewport.append(table);root.append(viewport);
   }
   for(const [position,r] of rows.entries()){body.append(...reportCard(r,rev,{position,pageChecks,listKind,context:key}));}
   updatePageSelection?.();
   if($('qualitySource').value!=='pending')syncQualityPeriods();
   if(!rows.length)root.append(el('p','Отчёты не найдены.'));
   reportPageStatus.textContent=complete?(total===1?'Показан 1 отчёт.':'Показаны все '+total+' '+reportNoun(total)+'.'):'';
   if(complete)window.sqlRowScroll.reset(root);
   // Only the current pager can reuse its summary. Refreshes start a new list read.
   else window.sqlRowScroll.attach(root,{index,size:LIMIT,count:rows.length,total,controlsOnly:true,edgeLinks:true,footer:reportPager,label:'Страницы загруженных отчётов',go:i=>current()&&loadReports(i,summary)});
   if(year===null)year=Number((summary.latest||new Date().toISOString()).slice(0,4));
   renderedList=view;
  }catch(error){if(current()){reportSummary=null;syncDeletionActions();window.sqlRowScroll.reset(root);reportPageStatus.textContent='Список недоступен';status('reportCount','Не удалось прочитать отчёты: '+String(error.message||error));root.replaceChildren();}}
 }
 // Keep the year trigger mounted while the request changes status, so both
 // confirmation and Escape return focus to the very button that opened it.
 const yearPicker=button('',()=>{
  if(!Number.isSafeInteger(UI.revision)||year===null)return;
  const initial=String(year).padStart(4,'0')+'-01-01';
  window.referenceCalendar.open({anchor:yearPicker,title:'Год календаря отчётов',initial,unit:'year',
   allowed:{has:date=>Number(date.slice(0,4))>=1&&Number(date.slice(0,4))<=9998},
   apply:date=>{year=Number(date.slice(0,4));void loadCalendar(true);}});
 });
 yearPicker.id='referenceReportYear';yearPicker.setAttribute('aria-haspopup','dialog');
 const calendarYearStatus=el('p',undefined,'calendar-year-status muted');
 calendarYearStatus.setAttribute('role','status');
 $('calendarRange').parentElement.append(calendarYearStatus);
 function calendarStatus(text=''){
  calendarYearStatus.dataset.scoped=String(workspaceState()?.daily_source_filters===true);
  calendarYearStatus.textContent=text;
  const yearText=year+' год';
  if(!window.referenceCalendar){status('calendarRange',yearText);return;}
  if(yearPicker.parentElement!==$('calendarRange'))$('calendarRange').replaceChildren(yearPicker);
  yearPicker.textContent=yearText;yearPicker.setAttribute('aria-label','Выбрать год календаря отчётов · '+year);
 }
 function monthName(n){return new Intl.DateTimeFormat('ru-RU',{month:'long',timeZone:'UTC'}).format(new Date(String(year).padStart(4,'0')+'-'+String(n+1).padStart(2,'0')+'-01T12:00:00Z'));}
 function clearDetails(focus){++detailTicket;$('calendarDetails').replaceChildren();$('reportCalendar').querySelectorAll('button').forEach(b=>b.setAttribute('aria-expanded','false'));focus?.focus({preventScroll:true});}
 function setCalendarLoading(loading){
  calendarLoading=loading;
  const grid=$('reportCalendar');
  // Keep the old year's totals with its cards until the new year is ready.
  // The shared activity indicator announces the target without resizing this row.
  if(loading)grid.dataset.loadingYear=String(year);else delete grid.dataset.loadingYear;
  grid.setAttribute('aria-busy',String(loading));
  grid.inert=loading;
  for(const [control,limit] of [[$('calendarPrev'),1],[$('calendarNext'),9998]]){
   control.disabled=!Number.isSafeInteger(UI.revision)||year===limit;
   control.setAttribute('aria-disabled',String(control.disabled));
  }
 }
 function invalidateCalendar(){
  // Also invalidate the outer request: a source can disappear and return
  // with the same name before its cancelled read settles.
  ++calendarTicket;pruneYears();requests.delete('calendar');
  if(document.activeElement?.closest('#reportCalendar, #calendarDetails'))yearPicker.focus({preventScroll:true});
  clearDetails();$('reportCalendar').replaceChildren();
  renderedCalendar=null;calendarYearStatus.textContent='';
  setCalendarLoading(false);
 }
 function calendarContext(){
  const scoped=workspaceState()?.daily_source_filters===true,s=calendarScope;
  // A year read has no metric, work selection or comparison period.
  return JSON.stringify([reportContext(),scoped,scoped?
   [s?.revision,s?.workspaceToken,s?.data,s?.dataLabel,s?.organizations]:UI.snapshot?.org_names]);
 }
 function calendarView(){return year+'|'+calendarContext();}
 // Keep only validated replies for this snapshot. Never cache live month
 // buttons: their handlers belong to one selection and one calendar ticket.
 function pruneYears(context,target){
  clearTimeout(calendarTimer);calendarTimer=null;
  if(calendarRead&&(calendarRead.context!==context||calendarRead.target!==target)){
   calendarRead.control.abort();calendarRead=null;
  }
  for(const [y,entry] of calendarYears){
   if(entry.context!==context||Math.abs(y-target)>1)calendarYears.delete(y);
  }
 }
 function fetchYear(target,context){
  if(calendarRead?.context===context&&calendarRead.target===target)return calendarRead.promise;
  const scoped=workspaceState()?.daily_source_filters===true;
  const request={revision:UI.revision,year:target,data:scoped?calendarScope.data:null,
   organizations:scoped?calendarScope.organizations:UI.snapshot.org_names};
  const read={target,context,control:new AbortController()};
  calendarRead=read;
  read.promise=(async()=>{
   try{
    const result=await api.nativeReportYear(request,read.control.signal);
    if(read!==calendarRead||context!==calendarContext())return;
    const prefix=String(target).padStart(4,'0')+'-';
    if(result?.annual?.start!==prefix+'01-01'||result.months?.length!==12||
     result.months.some((month,i)=>month.point?.start!==prefix+String(i+1).padStart(2,'0')+'-01'))
     throw Error('Некорректная сводка календаря');
    calendarYears.set(target,{context,result});
    return result;
   }finally{if(calendarRead===read)calendarRead=null;}
  })();
  return read.promise;
 }
 function warmYears(direction,delay){
  const shown=renderedCalendar;
  if(!shown||calendarLoading||year!==shown.year)return;
  clearTimeout(calendarTimer);
  calendarTimer=setTimeout(async()=>{
   calendarTimer=null;
   for(const target of [shown.year+direction,shown.year-direction]){
    if(shown!==renderedCalendar||calendarLoading||shown.context!==calendarContext()||
     uploadMode!=='calendar'||!reportsVisible()||document.hidden||!workspaceReady()||
     window.tauriOperations?.saves||window.tauriOperations?.updating||UI.snapshot?.reports===0)return;
    if(target<1||target>9998||calendarYears.has(target))continue;
    if(calendarRead||window.tauriOperations?.reads)return;
    // A speculative failure must never replace the displayed year's status.
    try{await fetchYear(target,shown.context);}catch{return;}
   }
  },delay);
 }
 function loadCalendar(reuse=false){
  if(year===null&&Number.isSafeInteger(UI.revision))year=new Date().getUTCFullYear();
  const view=calendarView();
  if(reuse&&!calendarLoading&&renderedCalendar?.view===view){warmYears(-1,350);return;}
  return readOnce('calendar',view,()=>readCalendar(view,reuse));
 }
 async function readCalendar(view,reuse){
  const rev=UI.revision,grid=$('reportCalendar');
  const workspace=workspaceState(),scoped=workspace?.daily_source_filters===true,selection=calendarScope;
  const context=calendarContext(),target=year;
  const previous=reuse&&renderedCalendar?.context===context?renderedCalendar:null;
  if(reuse)pruneYears(context,target);else pruneYears();
  const ticket=++calendarTicket;
  if(document.activeElement?.closest('#reportCalendar, #calendarDetails'))yearPicker.focus({preventScroll:true});
  clearDetails();
  // During a year-only change the old label and inert cards stay together.
  // A different workspace, revision or selection must clear them immediately.
  if(!previous){renderedCalendar=null;grid.replaceChildren();calendarYearStatus.textContent='';}
  if(!Number.isSafeInteger(rev)){setCalendarLoading(false);return;}
  if(!previous)calendarStatus();
  setCalendarLoading(true);
  if(scoped&&(!selection?.data||selection.revision!==rev||selection.workspaceToken!==workspace.workspace_token)){
   calendarStatus('Подготовка выбранных данных…');setCalendarLoading(false);return;
  }
  if(scoped&&!selection.organizations.length){calendarStatus('Выберите подразделения в фильтрах.');setCalendarLoading(false);return;}
  const combined=scoped&&selection.data.source_id==null;
  const current=()=>live(rev,ticket,calendarTicket)&&calendarView()===view;
  try{
   const cached=calendarYears.get(target);
   const prefetched=cached||calendarRead?.target===target;
   const result=cached?cached.result:await fetchYear(target,context);
   if(!current())return;
   // Another PC can publish while this screen is open. Confirm the checkout
   // after any preload, including one that was still pending at click time.
   if(prefetched&&workspace?.mode==='shared'){
    const revision=await api.nativeRevision();
    if(!current())return;
    if(revision!==rev)throw Error('Общая база изменилась. Обновите данные.');
   }
   const y=result.annual,exists=y.available_reports>0;
   const total=exists?(y.complete&&!y.quantity_missing_rows&&!y.amount_missing_rows?'Дневные итоги: ':'Дневные, доступная часть: ')+UI.fmt((y.available_total??y.total)?.amount,'amount'):
    scoped?'Нет дневных отчётов за выбранный год.':'';
   const knownQuality=result.known_quality;
   const quality=combined?'Качество — по всем подразделениям базы':
    knownQuality?'Качество — по выбранному источнику':'Качество по источнику недоступно';
   const cards=[];
   for(let n=0;n<12;n++){
    const month=result.months[n];
    const {point:p,status:kind,loaded,reports,warnings,sources,warned:hasWarnings,unknown_quality:unknownQuality}=month;
    const start=p.start,complete=p.complete,hasError=kind==='error',hasSources=kind!=='missing';
    const label={missing:'Нет отчётов',error:combined?'Ошибки в дневных отчётах по базе':'Есть ошибки в отчётах',
     warn:scoped&&hasWarnings?(combined?'Есть замечания по базе':'Есть замечания по источнику'):
      unknownQuality?'Качество не подтверждено':scoped&&!loaded?'Нет данных по выбранным подразделениям':
      complete?'Есть замечания':'Полнота не подтверждена',complete:'Полнота подтверждена'}[kind];
    const details=[];
    const b=button('',()=>{if(current())return openMonth(n,month,b,label,details);});b.className='calendar-period calendar-'+kind;b.dataset.month=start.slice(0,7);b.setAttribute('aria-expanded','false');b.setAttribute('aria-controls','calendarDetails');
    b.append(el('strong',monthName(n)));
    if(hasSources){
     const count=scoped?'Дней с отчётами: '+loaded:reports+' '+reportNoun(reports);
     const issue=combined?(hasError&&hasWarnings?'Есть замечания по базе':''):
      warnings?warnings+' '+issueNoun(warnings):hasWarnings?'Есть замечания по источникам':'';
     b.append(el('small',issue?count+' · '+issue:count));
     details.push('Дней: '+loaded+' · Пропусков: '+show(p?.missing));
     if(!scoped)details.push('Источники: '+(sources.map(t=>kinds[t]).join(', ')||'нет'));
     if(p?.available_reports){
      const totals=p.available_total??p.total;
      details.push((complete&&!p.quantity_missing_rows&&!p.amount_missing_rows?'Дневные итоги: ':'Дневные, доступная часть: ')+UI.fmt(totals?.count,'count')+' · '+UI.fmt(totals?.amount,'amount'));
     }
    }
    b.append(el('small',unknownQuality&&(hasWarnings||hasError)?label+' · Качество части отчётов не подтверждено':label));
    if(hasSources){const action=el('span','Открыть месяц →','calendar-month-action');action.setAttribute('aria-hidden','true');b.append(action);}
    cards.push(b);
   }
   grid.replaceChildren(...cards);
   calendarStatus(scoped?'Данные: '+selection.dataLabel+' · '+total+' · '+quality:total);
   renderedCalendar={view,year:target,context};
  }catch(error){if(current()){
   pruneYears();renderedCalendar=null;
   calendarStatus('Не удалось прочитать календарь: '+String(error.message||error));grid.replaceChildren();clearDetails();
  }}finally{
   if(ticket===calendarTicket){
    if(!current()){
     // A new workspace token may arrive before the next snapshot event.
     invalidateCalendar();
     if(Number.isSafeInteger(UI.revision))calendarStatus('Данные изменились. Выберите год ещё раз.');
    }else{
     setCalendarLoading(false);
     if(renderedCalendar?.view===view)warmYears(previous&&target>previous.year?1:-1,350);
    }
   }
  }
 }
 async function sourceList(root,filter,rev,{index=0,showOrganizations=false}={}){
  const key=calendarView(),token=detailTicket,current=()=>live(rev,token,detailTicket)&&calendarView()===key&&root.isConnected;
  try{
   const {rows,total_rows:total}=await api.managementReportWindow(rev,reportFilter(filter),index,LIMIT);
   if(!current())return;
   root.replaceChildren(...rows.map(r=>reportCard(r,rev,{showOrganizations,sourceCurrent:current})));
   if(!rows.length)root.append(el('p','Источники не найдены. Отсутствие отчёта не означает нулевые показатели.'));
   root.dataset.sqlScrollHost='report-sources';
   if(!showOrganizations||total>LIMIT)window.sqlRowScroll.attach(root,{index,size:LIMIT,count:rows.length,total,label:'Источники выбранного периода',go:i=>current()&&sourceList(root,filter,rev,{index:i,showOrganizations})});
   else window.sqlRowScroll.reset(root);
  }catch(error){if(current()){window.sqlRowScroll.reset(root);root.replaceChildren(el('p','Не удалось прочитать источники: '+String(error.message||error)));}}
 }
 async function monthReportList(root,rev,from,to,index=0){
  const ticket=detailTicket;
  const key=calendarView(),current=()=>live(rev,ticket,detailTicket)&&calendarView()===key&&root.isConnected;
  try{
   const {rows,total_rows:total}=await api.managementReportWindow(rev,reportFilter({from,to}),index,LIMIT);
   if(!current())return;
   if(!Array.isArray(rows)||rows.length>LIMIT)throw Error('Некорректная страница отчётов.');
   if(!total){root.replaceChildren(el('p','Отчётов за месяц нет.'));return;}
   page(root,'Отчёты за месяц',['Период','Тип отчёта','Замечания','Действие'],rows.map(r=>[
    periodText(r.start,r.end),kinds[r.report_type]||r.report_type,show(r.warnings),qualityAction(r,'Открыть замечания')
   ]));
   if(total>LIMIT)window.sqlRowScroll.attach(root,{index,size:LIMIT,count:rows.length,total,label:'Страницы отчётов месяца',go:i=>current()&&monthReportList(root,rev,from,to,i)});
  }catch(error){if(current())root.replaceChildren(el('p','Не удалось загрузить отчёты месяца: '+String(error.message||error)));}
 }
 async function openMonth(n,month,trigger,label,details){
  clearDetails();const rev=UI.revision,root=$('calendarDetails'),{point:p,days}=month;
  const from=p.start,to=days.at(-1).point.start;
  const scoped=workspaceState()?.daily_source_filters===true;
  const combined=scoped&&calendarScope?.data?.source_id==null;
  trigger.setAttribute('aria-expanded','true');root.append(el('h3',monthName(n)+' '+year+' · '+label),button('Закрыть подробности месяца',()=>clearDetails(trigger)),el('p','Дневные отчёты · пропусков: '+show(p?.missing)+'. Недельные и месячные суммы по дням не распределяются.'));
  if(details.length)root.append(el('p',details.join(' · '),'muted small'));
  const legend=el('ul',undefined,'calendar-day-legend muted small');
  legend.setAttribute('aria-label','Обозначения дней календаря');
  for(const [kind,label] of [['missing','Нет дневного отчёта'],['error','Ошибка в дневных данных'],['warn','Неполнота или замечания'],['complete','Есть данные, включая нулевые итоги']])
   legend.append(el('li',label,'calendar-'+kind));
  const monthReports=el('details',undefined,'calendar-month-list'),table=el('div');
  monthReports.append(el('summary','Отчёты за месяц'),table);
  if(!scoped)root.append(monthReports);
  let loaded=false;
  monthReports.addEventListener('toggle',()=>{
   if(monthReports.open&&!loaded){loaded=true;void monthReportList(table,rev,from,to);}
  });
  root.append(legend);
  const grid=el('div',undefined,'calendar-day-grid'),detail=el('div',undefined,'calendar-day-details');
  detail.id='calendarDayDetails';
  let selectedDay=null;
  for(const name of ['Пн','Вт','Ср','Чт','Пт','Сб','Вс'])grid.append(el('span',name,'calendar-weekday'));
  for(let i=0;i<(new Date(from+'T12:00:00Z').getUTCDay()+6)%7;i++)grid.append(el('span'));
  for(const {point,status:kind,warned,unknown_quality:unknownQuality,outside_selection:outsideSelection,zero} of days){
   const date=point.start,d=Number(date.slice(8)),error=kind==='error';
   const exists=point.available_reports>0,complete=point.complete,totals=point.available_total;
   const partialAmount=Number.isFinite(totals?.amount)&&point.amount_missing_rows;
   const partialCount=Number.isFinite(totals?.count)&&point.quantity_missing_rows;
   const status={missing:'Нет дневного отчёта',error:combined?'Ошибка в дневных данных по базе':'Ошибка в дневных данных',
    warn:scoped&&warned?(combined?'Есть замечания по базе':'Есть замечания по источнику'):
     unknownQuality?'Качество не подтверждено':outsideSelection?'Нет данных по выбранным подразделениям':'Неполнота или замечания',
    complete:'Полнота подтверждена'}[kind];
   const label=unknownQuality&&(warned||error)?status+' · Качество части отчёта не подтверждено':status;
   const b=button('',()=>{
    selectedDay?.setAttribute('aria-expanded','false');
    selectedDay=b;
    b.setAttribute('aria-expanded','true');
    const heading=el('div',undefined,'calendar-day-heading'),title=el('h4',displayDate(date));
    title.tabIndex=-1;
    heading.append(title,button('Закрыть подробности дня',()=>{
     detail.replaceChildren();b.setAttribute('aria-expanded','false');selectedDay=null;b.focus();
    }));
    const message=kind==='error'&&!exists?(combined?label+'. Дневной отчёт сохранён по базе. Пригодных данных по выбранным подразделениям нет.':
     'Дневной отчёт сохранён. Пригодных данных нет.'):zero?'Нулевые итоги. '+label+'.':label+'.';
    detail.replaceChildren(heading,el('p',message,'calendar-day-status calendar-'+kind));
    if(exists)detail.append(el('p',(complete?'':'Доступная часть. ')+(partialCount?'Известное количество: ':'Количество: ')+UI.fmt(totals?.count,'count')+' · '+(partialAmount?'Известная сумма: ':'Сумма: ')+UI.fmt(totals?.amount,'amount')));
    title.focus({preventScroll:true});title.scrollIntoView({block:'start'});
    if(!scoped){
     const list=el('div');detail.append(el('h5','Источники'),list);
     void sourceList(list,{from:date,to:date},rev,{showOrganizations:true});
    }
   });
   b.className='calendar-day calendar-'+kind;
   b.setAttribute('aria-expanded','false');
   b.setAttribute('aria-controls','calendarDayDetails');
   b.append(el('strong',d),el('small',kind==='error'?(combined?'Ошибка по базе':'Ошибка'):zero?'Ноль':
    {missing:'Нет отчёта',warn:scoped&&warned?(combined?'Замечания по базе':'Замечания по источнику'):
     unknownQuality?'Качество не подтверждено':outsideSelection?'Нет данных':complete?'Замечания':'Неполнота',complete:'Есть данные'}[kind]));
   b.setAttribute('aria-label',displayDate(date)+': '+(zero?'Нулевые итоги. ':'')+label);
   if(exists)b.append(el('small',(partialCount?'Изв. кол.: ':'Кол.: ')+UI.fmt(totals?.count,'count')),el('small',(partialAmount?'Изв. сум.: ':'Сум.: ')+UI.fmt(totals?.amount,'amount')));grid.append(b);
  }
  root.append(grid,detail);
  if(scoped){
   root.append(button('Открыть список сохранённых отчётов',e=>openDestination('list',e.currentTarget)));
   return;
  }
  for(const [type,title] of [['week','Недельные источники'],['month','Месячные источники']]){const group=el('details'),list=el('div');group.append(el('summary',title+' — отдельно от дневных итогов'),list);let loaded=false;group.addEventListener('toggle',()=>{if(group.open&&!loaded){loaded=true;const start=new Date(from+'T12:00:00Z');if(type==='week')start.setUTCDate(start.getUTCDate()-6);void sourceList(list,{from:start.toISOString().slice(0,10),to,report_type:type},rev);}});root.append(group);}
 }
 for(const [id,direction] of [['calendarPrev',-1],['calendarNext',1]]){
  const arrow=$(id);
  for(const event of ['pointerenter','focus'])arrow.addEventListener(event,()=>warmYears(direction,60));
  arrow.addEventListener('click',()=>{
   if(year===null||year+direction<1||year+direction>9998)return;
   year+=direction;void loadCalendar(true);
  });
 }
 // Canonical quality filters include native global search and source filename.
 let previewRead=Promise.resolve();
 const savedQualityPeriods=new Set();
 let periodKey=null,extraPreviewPeriods=null;
 async function readQualityPeriods(result,request,next,current,pending,key){
  const periods=new Set(),seen=new Set();
  while(current()){
   for(const date of pendingPeriods({qualityPeriodMonths:result.periods||{}}))periods.add(date);
   if(!result.next_period)break;
   if(typeof result.next_period!=='string'||seen.has(result.next_period))throw Error('Некорректное продолжение периодов.');
   seen.add(result.next_period);
   result=await next({...request,periods_after:result.next_period});
  }
  if(!current())return;
  if(pending)extraPreviewPeriods=periods;
  else{
   savedQualityPeriods.clear();
   for(const value of periods)savedQualityPeriods.add(value);
   periodKey=key;
  }
  syncQualityPeriods();
 }
 const qualityActions=el('div',undefined,'actions quality-export-actions');$('qualitySummary').after(qualityActions);
 const qualityStats=el('div',undefined,'quality-stats'),qualityCategories=el('p',undefined,'muted small');
 qualityCategories.id='qualityCategories';qualityCategories.hidden=true;
 const qualityDataCard=el('div',undefined,'quality-data-card');qualityDataCard.hidden=true;
 let qualityResultContext=null;
 function holdQualityResults(pending){
  qualityCategories.inert=qualityDataCard.inert=pending;
  qualityStats.setAttribute('aria-busy',String(pending));
  qualityDataCard.setAttribute('aria-busy',String(pending));
 }
 function clearQualityResults(){
  qualityResultContext=null;holdQualityResults(false);
  qualityDataCard.hidden=true;qualityCategories.hidden=true;
  qualityCategories.replaceChildren();$('qualityTable').replaceChildren();
  qualityActions.replaceChildren();status('qualityPage','');status('qualitySummary','');
 }
 const qualityFilterSource=el('p',undefined,'muted small quality-filter-source');
 const qualityCoverage=el('div',undefined,'quality-coverage');
 qualityCoverage.id='qualityCoverage';
 const issueDetail=el('section',undefined,'report-issue-detail');
 issueDetail.id='qualityIssueDetail';issueDetail.hidden=true;
 let restoreIssue=null;
 function closeIssueDetail(restore=false){
  issueDetail.hidden=true;issueDetail.replaceChildren();
  if(restore)restoreIssue?.();
  restoreIssue=null;
 }
 function showIssueDetail(issue,address,opener,current){
  if(!current())return;
  restoreIssue=rememberRow($('qualityTable'),opener,current);
  const heading=el('h3',qualityType(issue.kind)),facts=el('dl',undefined,'report-issue-facts');
  heading.tabIndex=-1;
  for(const [name,value] of [['Исходный файл',issue.source_name],['Лист Excel',issue.sheet],['Строка',issue.source_row??issue.row],['Ячейка Excel',address],['Подразделение',issue.organization],['Название работы',issue.work]]){
   if(value!==undefined&&value!==null&&String(value)!=='')facts.append(el('dt',name),el('dd',value));
  }
  issueDetail.replaceChildren(heading,qualityReason(issue,address),facts,button('К контролю качества',()=>closeIssueDetail(true)));
  issueDetail.hidden=false;heading.focus?.({preventScroll:true});issueDetail.scrollIntoView?.({block:'start'});
 }
 if(uploadPanels.quality)uploadPanels.quality.append(issueDetail);
 qualityCoverage.append(el('strong','Полнота периода не подтверждена'),el('p','Отсутствие замечаний само по себе не подтверждает полноту.','muted small'),
  button('Открыть календарь →',()=>{void openUploadView('calendar');$('unifiedUploadCalendar').focus();}));
 $('qualityTable').parentElement.append(qualityCoverage);
 function pendingPeriods(plan=review){
  const periods=new Set();
  if(plan?.qualityPeriodMonths){
   for(const [key,mask] of Object.entries(plan.qualityPeriodMonths)){
    const [type,month]=key.split(':');
    if(!kinds[type]||!/^\d{4}-\d{2}$/.test(month)||!Number.isSafeInteger(mask)||mask<0)continue;
    for(let n=1;n<=31;n++){const date=month+'-'+String(n).padStart(2,'0');if((mask&(1<<(n-1)))&&validDate(date))periods.add(type+':'+date);}
   }
  }else for(const r of plan?.sampleReports||[])if(kinds[r.kind]&&validDate(r.start))periods.add(r.kind+':'+r.start);
  return periods;
 }
 function syncQualityCalendar(){
  const field=$('qualityPeriod'),all=field.children[0];
  if(all?.value==='all')all.textContent=$('qualityFrom')?.value||$('qualityTo')?.value?'Диапазон по датам':'Все периоды';
  window.referenceCalendar?.syncField?.(field);
 }
 function setQualityDates(from='',to=''){
  for(const [id,date] of [['qualityFrom',from],['qualityTo',to]]){
   const field=$(id);field.value=date;window.referenceCalendar?.syncField?.(field);
  }
  syncQualityCalendar();
 }
 function syncQualityPeriods(){
  const field=$('qualityPeriod'),previous=field.value,pending=$('qualitySource').value==='pending';
  const options=pending?(extraPreviewPeriods||pendingPeriods()):savedQualityPeriods;
  const all=el('option','Все периоды');all.value='all';field.replaceChildren(all);
  for(const key of [...options].sort()){const [kind,date]=key.split(':'),o=el('option',kinds[kind]+' · '+displayDate(date));o.value=key;field.append(o);}
  field.value=options.has(previous)?previous:'all';syncQualityCalendar();
  $('qualityPeriodHint').textContent=pending&&review&&!extraPreviewPeriods&&(review.qualityPeriodsPartial===true||(!review.qualityPeriodMonths&&review.reportCount>(review.sampleReports?.length||0)))?'Календарь показывает часть подтверждённых периодов Excel. Другие даты задайте в полях «С» и «По».':'';
 }
 const periodRetry=button('Повторить загрузку периодов',()=>loadQuality());periodRetry.hidden=true;
 const periodHint=el('small',undefined,'muted');periodHint.id='qualityPeriodHint';$('qualityPeriod').after(periodHint);periodHint.after(periodRetry);
 const qualityFilters=$('qualityType').parentElement.parentElement,qualityDetails=el('details',undefined,'quality-extra-filters'),qualityExtraFields=el('div',undefined,'extended-filters');
 qualityDetails.append(el('summary','Дополнительные фильтры'),qualityExtraFields);
 const searchFields=['qualitySearch','qualityReportSource'];
 for(const [id,label] of [['qualitySearch','Поиск замечаний'],['qualityReportSource','Файл источника']]){
  const field=el('div',undefined,'quality-search-field'),title=el('label',label),input=el('input'),group=el('div',undefined,'quality-search-control');
  input.id=id;input.type='search';input.maxLength=1024;title.htmlFor=id;group.append(input);
  const clear=window.referenceCalendar?.clearButton?.(input,id==='qualitySearch'?'Очистить поиск замечаний':'Очистить имя файла источника');
  if(clear)group.append(clear);
  field.append(title,group);qualityExtraFields.append(field);
 }
 $('qualityType').replaceChildren();for(const [value,label] of [['all','Все проблемы'],...Object.entries(types)]){const o=el('option',label);o.value=value;$('qualityType').append(o);}
 function applyQualityDates(id){
  unlinkReport(id);$('qualityPeriod').value='all';syncQualityCalendar();qualityOffset=0;void loadQuality(true);
 }
 for(const [id,title]of [['qualityFrom','С'],['qualityTo','По']]){
  const field=el('label',title),input=el('input');input.id=id;input.type='date';field.append(input);qualityExtraFields.append(field);
  input.addEventListener('change',()=>applyQualityDates(id));
 }
 const sortLabel=el('label','Сортировка'),sortField=el('select');
 sortField.id='qualitySort';
 for(const [value,label] of [['','Исходный порядок'],['date-desc','Сначала новые'],['date-asc','Сначала старые'],['organization-asc','Подразделение · А–Я'],['organization-desc','Подразделение · Я–А'],['kind-asc','По типу проблемы'],['kind-desc','По типу в обратном порядке']]){
  const option=el('option',label);option.value=value;sortField.append(option);
 }
 sortLabel.append(sortField);
 const resetQuality=button('Сбросить фильтры',()=>{
  unlinkReport();
  for(const id of ['qualityPeriod','qualityOrg','qualityType'])$(id).value='all';
  $('qualityReportSource').value=$('qualitySearch').value=sortField.value='';
  setQualityDates();qualityOffset=0;return loadQuality();
 });
 resetQuality.id='qualityReset';
 qualityFilters.append(sortLabel,resetQuality,qualityDetails);
 window.referenceCalendar?.bindRange?.($('qualityFrom'),$('qualityTo'),()=>applyQualityDates('range'));
 if(uploadPanels.quality){
  const sourceLabel=$('qualitySource').parentElement,description=uploadPanels.quality.querySelector('p');
  qualityFilters.prepend(sourceLabel);
  if(description)qualityDetails.append(description);
  qualityFilters.append(qualityFilterSource);
  qualityFilters.before(qualityStats);
  qualityStats.append($('qualitySummary'),qualityCategories);
  $('qualitySummary').setAttribute('aria-describedby',qualityCategories.id);
  $('qualityTable').before(qualityDataCard);
  qualityDataCard.append($('qualityTable'),$('qualityPage').parentElement);
 }
 function qualityFilter(){
  const period=$('qualityPeriod').value,exact=period==='all'?null:period.split(':');
  return {...(sortField.value?{sort:sortField.value}:{}),...(qualityReportId?{report_id:qualityReportId}:{}),from:exact?exact[1]:$('qualityFrom').value||null,to:exact?exact[1]:$('qualityTo').value||null,report_type:exact?exact[0]:null,
   organization:$('qualityOrg').value==='all'?null:$('qualityOrg').value,kind:$('qualityType').value==='all'?null:$('qualityType').value,search:$('qualitySearch').value.trim()||null,source:$('qualityReportSource').value.trim()||null};
 }
 const clearReportFilter=button('Снять фильтр отчёта',()=>{unlinkReport();qualityOffset=0;void loadQuality();});
 clearReportFilter.id='qualityUnlink';clearReportFilter.hidden=true;periodHint.after(clearReportFilter);
 const repairHints={
  'empty-name':'Заполните название работы в указанной ячейке Excel и повторно проверьте файл.',
  invalid:'Проверьте количество и сумму в указанных ячейках Excel, включая формулы, пустые значения и десятичный разделитель.',
  skipped:'Проверьте название работы и ближайший заголовок подразделения в этом наборе столбцов.',
  mismatch:'Сравните контрольные количество и сумму с детализацией подразделения или всего набора. Проверьте также строки над контрольным итогом.',
  missing:'Проверьте, существует ли отчёт за этот период и подразделение. Если он есть, загрузите его.',
  'missing-day':'Проверьте заголовок дня и его столбцы на исходном листе Excel.',
  'missing-period':'Проверьте заголовок периода и его столбцы на исходном листе Excel.',
  duplicate:'Сверьте даты отчётов и проверьте данные перед подтверждением замены.',
  overlap:'Сверьте даты пересекающихся отчётов и повторите импорт с правильными датами.'
 };
 const qualityReasonLabels={
  invalid_rows:'Некорректная структура строк отчёта.',
  invalid_bounds:'Некорректные границы отчётного периода.',
  'Daily columns are blank; no zero report invented':'Столбцы дня пусты. Отчёт за этот день отсутствует.',
  'Day is absent from source header':'Дата отсутствует в заголовках исходного листа Excel.',
  'Daily values do not match source-period controls':'Значения по дням не совпадают с контрольными итогами Excel.'
 };
 function qualityReason(issue,address){
  const reason=el('div'),advice=el('details',undefined,'quality-advice');
  reason.append(el('div',Object.hasOwn(qualityReasonLabels,issue.reason)?qualityReasonLabels[issue.reason]:issue.reason));
  if(issue.expected&&issue.actual)reason.append(el('small','Количество: факт '+UI.fmt(issue.actual.count,'count')+' / итог Excel '+UI.fmt(issue.expected.count,'count')+' · Сумма: факт '+UI.fmt(issue.actual.amount,'amount')+' / итог Excel '+UI.fmt(issue.expected.amount,'amount')));
  if(Array.isArray(issue.raw))reason.append(el('small','Значения при чтении: '+issue.raw.map(v=>v??'[нет значения]').join(' | ')));
  advice.append(el('summary','Как проверить и исправить'),el('p',repairHints[issue.kind]||'Проверьте исходный лист Excel и предупреждения импорта. После исправления повторно проверьте файл.'));
  if(issue.kind==='invalid'&&issue.reason==='Пропущена строка: нет количества или суммы'&&issue.amount_cell&&!issue.count_cell){
   advice.append(el('p','Если количество заполнено, а ячейка суммы пуста, повторно проверьте исходный Excel и подтвердите замену сохранённых отчётов. После замены количество будет учтено, а сумма останется неизвестной.'));
  }
  if(address){
   const copy=button('Скопировать адрес ячейки',async()=>{
    try{await navigator.clipboard.writeText(address);copy.textContent='Адрес скопирован';}
    catch{UI.notice?.('Выделите адрес в столбце «Ячейка Excel» и скопируйте вручную.',true);}
   });advice.append(copy);
  }
  reason.append(advice);return reason;
 }
 function qualitySource(issue){
  const file=[issue.source_name,issue.sheet].filter(Boolean).join(' · ');
  const source=el('div',file||(issue.kind==='missing'?'Отчёт отсутствует':'Источник не указан'));
  if(issue.diagnostic_scope==='source')source.append(el('small','Замечание по всему файлу','muted'));
  return source;
 }
 function qualityType(kind){
  if(kind==='missing-day')return 'Пропущен день в Excel';
  if(kind==='missing-period')return 'Пропущен период в Excel';
  return Object.hasOwn(types,kind)?types[kind]:'Другое замечание';
 }
 function renderQualityIssues(issues,current){
  page($('qualityTable'),'Проблемы отчётов',['Период','Подразделение','Проблема','Источник','Строка Excel','Ячейка Excel','Причина'],issues.map(i=>{
   const cells=[...new Set([...(i.cells||[]),i.work_cell,i.count_cell,i.amount_cell].filter(c=>typeof c==='string'&&/^[A-Z]{1,3}[1-9]\d{0,6}$/.test(c)))];
   const sheet=!i.sheet?'':/^[A-Za-zА-Яа-яЁё0-9_]+$/.test(i.sheet)?i.sheet:"'"+i.sheet.replace(/'/g,"''")+"'";
   const address=cells.map(c=>sheet?sheet+'!'+c:c).join(', ');
   const period=i.date?displayDate(i.date):i.period_start===i.period_end?displayDate(i.period_start):[displayDate(i.period_start),displayDate(i.period_end)].filter(Boolean).join(' — ');
   const issueAction=button(qualityType(i.kind),()=>showIssueDetail(i,address,issueAction,current));
   rowKeys.set(issueAction,JSON.stringify([i.report_id,i.source_anchor,i.source_name,i.sheet,i.source_row??i.row,address,i.kind,i.organization,i.work,i.reason]));
   issueAction.className='quality-issue-link';issueAction.setAttribute('aria-label','Замечание к отчёту · '+qualityType(i.kind)+(i.organization?' · '+i.organization:''));
   return [period||'Даты не сохранены',i.organization||'Не указано / общий итог',issueAction,qualitySource(i),i.source_row||i.row,address||'—',qualityReason(i,address)];
  }),[null,null,null,null,null,
   'Адреса ячеек на исходном листе, если они сохранены. При расхождении итогов указаны контрольные ячейки. Причина расхождения может находиться в строках детализации.',null]);
 }
 let searchTimer=null,composing=false;
 function cancelSearch(){
  clearTimeout(searchTimer);searchTimer=null;
 }
 function qualityView(){
  const filter=qualityFilter(),key=reportContext(),pending=$('qualitySource').value==='pending',checked=review;
  const previewToken=pending?checked?.reviewToken:null;
  const view=pending&&!previewToken?null:JSON.stringify([key,qualityOffset,filter,pending,previewToken]);
  const context=view===null?null:JSON.stringify([key,pending,previewToken,qualityReportId]);
  return {filter,key,pending,checked,view,context};
 }
 function showQualityFilters(filter,current){
  const plain=[
   filter.report_id&&'Выбран отчёт',filter.report_type&&kinds[filter.report_type],
   filter.from&&'С '+displayDate(filter.from),filter.to&&'По '+displayDate(filter.to),
   filter.search&&'Поиск: '+filter.search,filter.source&&'Файл: '+filter.source
  ].filter(Boolean);
  qualityFilterSource.replaceChildren();
  if(plain.length)qualityFilterSource.append(el('span',plain.join(' · ')));
  for(const [id,label]of [
   ['qualityOrg',filter.organization&&'Подразделение: '+filter.organization],
   ['qualityType',filter.kind&&'Тип: '+types[filter.kind]],
   ['qualitySort',filter.sort&&'Сортировка: '+Array.from(sortField.children).find(o=>o.value===filter.sort)?.textContent]
  ]){
   if(!label)continue;
   const condition=el('span',label+' ');
   const reset=button('×',()=>{
    if(!current())return;
    $(id).value=id==='qualitySort'?'':'all';qualityOffset=0;
    $(id).focus({preventScroll:true});void loadQuality(true);
   });
   reset.className='filter-clear-one';reset.setAttribute('aria-label','Снять условие «'+label+'»');
   condition.append(reset);qualityFilterSource.append(condition);
  }
  qualityFilterSource.hidden=!qualityFilterSource.children.length;
 }
 function loadQuality(reuse=false){
  cancelSearch();
  const selection=qualityView(),{view}=selection;
  if(reuse&&view!==null&&renderedQuality===view)return;
  return readOnce('quality',view,()=>readQuality(selection));
 }
 async function readQuality({filter,key,pending,checked,view,context}){
  const rev=UI.revision;
  const needPeriods=pending?checked?.qualityPeriodsPartial===true&&!extraPreviewPeriods:periodKey!==key;
  periodRetry.hidden=true;
  for(const id of searchFields)window.referenceCalendar?.syncField?.($(id));
  renderedQuality=null;
  closeIssueDetail();
  clearReportFilter.hidden=!qualityReportId;
  const ticket=++qualityTicket;
  // A queued workbook scan may outlive the tab that requested it.
  const current=()=>live(rev,ticket,qualityTicket)&&reportContext()===key&&
   (!pending||(review===checked&&uploadMode==='quality'&&reportsVisible()));
  window.referenceDetail?.selectButtons?.('qualitySource','qualitySourceButtons');
  qualityCoverage.hidden=pending;
  const retain=context!==null&&context===qualityResultContext;
  if(retain){
   holdQualityResults(true);
   qualityActions.replaceChildren();
  }else clearQualityResults();
  showQualityFilters(filter,current);
  if(pending&&!checked){window.sqlRowScroll?.reset($('qualityTable'));status('qualitySummary','Сначала проверьте Excel.');return;}
  if(pending&&checked.source){window.sqlRowScroll?.reset($('qualityTable'));status('qualitySummary','Замечания к этому файлу приведены в предпросмотре по источнику.');return;}
  if(!Number.isSafeInteger(rev))return;
  const query=pending?{source:sourcePath,selection:{format:$('importFormat').value==='daily-wide'?'daily-wide':'legacy',options},reviewToken:checked.reviewToken,filter}:null;
  const request=needPeriods?{...filter,periods_after:''}:filter;
  const readPage=(conditions,index)=>{
   if(!pending)return api.unifiedQualityPage(rev,conditions,index,LIMIT);
   // Coalesce superseded scans, including continuations of a large workbook.
   const response=previewRead.then(()=>current()?api.nativePreviewQualityPage({...query,filter:conditions},index):null);
   previewRead=response.then(()=>{},()=>{});
   return response;
  };
  if(needPeriods)periodHint.textContent='';
  const timer=setTimeout(()=>{if(current()&&!retain)status('qualitySummary','Загрузка замечаний…');},220);
  try{
   const offset=qualityOffset;
   const result=await readPage(request,offset);
   if(!current())return;
   if(!Array.isArray(result?.issues)||result.issues.length>LIMIT)throw Error('Некорректная страница качества');
   const reports=new Set(result.issues.map(issue=>issue.diagnostic_scope!=='source'&&issue.report_id));
   const complete=!pending&&!qualityReportId&&!offset&&result.total&&result.issues.length===result.total&&[...reports].every(Boolean);
   const found=complete?'Найдено '+result.total.toLocaleString('ru-RU')+' '+issueNoun(result.total)+' в '+reports.size+
    (plural.select(reports.size)==='one'?' отчёте':' отчётах'):(pending?'Предпросмотр · ':'')+
    (result.total?'Найдено: '+result.total.toLocaleString('ru-RU'):'Замечаний по выбранным условиям нет');
   if(result.issues.length)renderQualityIssues(result.issues,current);
   else $('qualityTable').replaceChildren();
   status('qualitySummary',result.total?found:found+'.');
   qualityDataCard.hidden=!result.total&&!result.issues.length;
   const category=(key,title)=>{
    const choice=button(title,async()=>{
     if(!current())return;
     const next=filter.kind===key?'all':key;
     $('qualityType').value=next;qualityOffset=0;
     const loading=loadQuality(),mine=qualityTicket;
     await loading;
     if(mine===qualityTicket&&document.body&&document.activeElement===document.body)
      (qualityCategories.querySelector('[data-category="'+key+'"]')||qualityCategories.querySelector('[aria-pressed="true"]'))?.focus({preventScroll:true});
    });
    choice.dataset.category=key;
    choice.setAttribute('aria-pressed',String((filter.kind||'all')===key));
    return choice;
   };
   qualityCategories.replaceChildren(category('all','Все проблемы'));
   for(const [key,label] of Object.entries(types)){
    const n=result.counts?.[key]||0;
    if(n||key===filter.kind)qualityCategories.append(category(key,label+' ('+n.toLocaleString('ru-RU')+')'));
   }
   qualityCategories.hidden=!filter.kind&&qualityCategories.children.length<2;
   if(result.total){
    const save=button('Скачать CSV',async()=>{
     if(!current()||save.disabled)return;save.disabled=true;
     try{
      const destination=await api.chooseCsvPath('analiz-quality.csv');
      if(!destination||!current()||uploadMode!=='quality'||!reportsVisible())return;
      const finish=window.exportHint?.(save);
      try{
       if(pending)await api.nativePreviewQualityCsv(query,destination);
       else await api.unifiedQualityCsv(rev,filter,destination);
      }finally{finish?.();}
      UI.notice?.('Замечания сохранены в CSV.');
     }catch(error){UI.notice?.('Не удалось сохранить CSV: '+String(error.message||error),true);}
     finally{save.disabled=false;if(save.isConnected&&current())save.focus();}
    });
    save.hidden=true;save.id='qualityExportCsv';qualityActions.append(save);
   }
   const pageLabel=$('qualityPage');pageLabel.textContent='';
   window.sqlRowScroll.attach($('qualityTable'),{index:Math.floor(offset/LIMIT),size:LIMIT,count:result.issues.length,total:result.total,footer:pageLabel.parentElement,label:'Страницы замечаний к Excel',go:i=>{
    if(!current())return false;
    qualityOffset=i*LIMIT;return loadQuality();
   }});
   qualityResultContext=context;holdQualityResults(false);renderedQuality=view;
   // The page, total, counts, pagination and export are complete. Do not
   // block interaction while loading the independent period selector.
   if(needPeriods){
    const waiting=setTimeout(()=>{if(current())periodHint.textContent='Загрузка периодов…';},220);
    void readQualityPeriods(result,request,f=>readPage(f,0),current,pending,key).catch(()=>{
     if(!current())return;
     renderedQuality=null;
     periodHint.textContent='Не удалось загрузить все периоды. Можно задать даты вручную.';periodRetry.hidden=false;
    }).finally(()=>{
     clearTimeout(waiting);
     // A cancelled continuation must not leave an incomplete selector cached.
     if(pending&&ticket===qualityTicket&&!extraPreviewPeriods)renderedQuality=null;
    });
   }
  }catch(error){if(current()){
    if(needPeriods){
      periodHint.textContent='Не удалось загрузить периоды.';periodRetry.hidden=false;
    }
    clearQualityResults();window.sqlRowScroll?.reset($('qualityTable'));
    status('qualitySummary','Не удалось прочитать замечания: '+String(error.message||error));}}
  finally{clearTimeout(timer);}
 }
 function updateSearch(input,event){
  cancelSearch();
  if(uploadMode!=='quality'||!reportsVisible())return;
  if(input.id==='qualityReportSource')unlinkReport(input.id);
  qualityOffset=0;
  const {key,view,context}=qualityView();
  if(view!==null&&(view===renderedQuality||view===requests.get('quality')?.key))return;
  // No result from the previous filter is actionable during the typing pause.
  ++qualityTicket;requests.delete('quality');renderedQuality=null;
  closeIssueDetail();qualityActions.replaceChildren();
  if(context!==null&&context===qualityResultContext)holdQualityResults(true);
  else clearQualityResults();
  periodRetry.hidden=true;qualityFilterSource.hidden=true;
  if(composing||event.isComposing)return;
  if(!input.value.trim())return loadQuality(true);
  searchTimer=setTimeout(()=>{
   searchTimer=null;
   if(uploadMode==='quality'&&reportsVisible()&&key===reportContext())void loadQuality(true);
  },210);
 }
 for(const id of searchFields){
  const input=$(id);
  input.addEventListener('compositionstart',()=>{composing=true;cancelSearch();});
  input.addEventListener('compositionend',event=>{composing=false;updateSearch(input,event);});
  input.addEventListener('input',event=>updateSearch(input,event));
  input.addEventListener('keydown',event=>{
   if(event.key!=='Enter'||event.isComposing||composing||uploadMode!=='quality'||!reportsVisible())return;
   event.preventDefault();void loadQuality(true);
  });
 }
 for(const id of ['qualitySource','qualityPeriod','qualityOrg','qualityType','qualitySort']){
  $(id).addEventListener('change',()=>{
   if(['qualitySource','qualityPeriod'].includes(id))unlinkReport(id);
   qualityOffset=0;
   if(id==='qualitySource'){$('qualityPeriod').value='all';syncQualityPeriods();}
   if(id==='qualityPeriod')setQualityDates();
   void loadQuality(true);
  });
 }
 // The canonical file input is intercepted before the browser opens a File:
 // Rust needs the real path and owns parsing, review tokens and atomic writes.
 const partsField=el('div',undefined,'report-source-choice'),partsGroup=el('div');
 const partsLabel=el('strong','Источник отчёта'),partsHint=el('p',undefined,'muted small');
 partsLabel.id='f32SourceTitle';partsHint.id='f32SourceHint';partsHint.setAttribute('role','status');
 partsGroup.id='f32ImportSource';partsGroup.setAttribute('role','radiogroup');
 partsGroup.setAttribute('aria-labelledby',partsLabel.id);partsGroup.setAttribute('aria-required','true');
 partsGroup.setAttribute('aria-describedby',partsHint.id);
 const retrySources=button('Повторить загрузку источников',()=>{
  if(importBusy||retrySources.hidden)return;
  partsListKey=null;showPartSources();
 });
 partsField.append(partsLabel,partsGroup,partsHint,retrySources);partsField.hidden=true;
 const partsOtherField=el('label',undefined,'checkline'),partsOther=el('input');
 partsOther.type='checkbox';partsOther.id='f32ImportOtherSource';partsOtherField.append(partsOther,el('span','Подтверждаю совместный учёт вкладов обоих источников за указанные даты'));partsOtherField.hidden=true;
 const periodOverlapField=el('label',undefined,'checkline'),periodOverlap=el('input');
 periodOverlap.type='checkbox';periodOverlap.id='personalPeriodKeepBoth';
 periodOverlapField.append(periodOverlap,el('span','Оставить отчёты обоих типов. Дневные данные и их источники сохранятся.'));
 periodOverlapField.hidden=true;
 let partsListKey=null,partsWorkspace=null,preferredSource='',sourceInputs=[];
 let sourceState='loading',sourceRequest=0,sourceFailure='';
 const missingSource='Выберите источник отчёта';
 const personalParts=()=>workspaceState()?.mode==='personal'&&
  (workspaceState().personal_excel===true||workspaceState().diagnostic_personal_excel===true);
 const partsMode=()=>(workspaceState()?.report_parts===true||personalParts())&&$('importType').value==='day';
 const personalPeriodReview=()=>Boolean(review&&personalParts()&&(options?.kind==='week'||options?.kind==='month'));
 function personalPeriodBlock(){
  if(!personalPeriodReview())return '';
  const {reportCount,conflicts}=review;
  if(review.periodReplacementBlocked)return 'У сохранённого периода неизвестный или неподходящий источник либо несколько совпадений. Замена недоступна.';
  if(!Number.isSafeInteger(reportCount)||reportCount<1||!Number.isSafeInteger(conflicts?.new_reports)||
   !Number.isSafeInteger(conflicts?.replacements)||conflicts.new_reports+conflicts.replacements!==reportCount)
   return 'Не удалось подтвердить план сохранения периодов.';
  return '';
 }
 const workspaceKey=()=>JSON.stringify([workspaceState()?.mode,activeWorkspace(),workspaceState()?.workspace_token]);
 const sourceListKey=()=>JSON.stringify([workspaceKey(),personalParts()?UI.revision:workspaceState()?.generation]);
 const sourceListReady=()=>workspaceReady()&&(!personalParts()||Number.isSafeInteger(UI.revision));
 function selectedSource(){
  if(!sourceListReady()||partsListKey!==sourceListKey()||sourceState!=='ready')return '';
  return sourceInputs.find(input=>input.checked)?.value||'';
 }
 function sourceHint(){
  if(!partsMode())return '';
  if(!sourceListReady())return 'База назначения пока недоступна.';
  if(partsListKey!==sourceListKey()||sourceState==='loading')return 'Загружаем источники отчёта…';
  if(sourceState==='error')return 'Не удалось загрузить источники отчёта. Повторите запрос.';
  if(sourceState==='empty')return 'В этой базе нет доступных источников отчёта.';
  return selectedSource()?'':missingSource;
 }
 function updateSourceControls(){
  partsField.hidden=!partsMode();
  for(const input of sourceInputs)input.disabled=importBusy||!sourceListReady();
  const hint=sourceHint();
  const detail=sourceState==='error'&&sourceFailure&&hint?hint+' '+sourceFailure:hint;
  if(partsHint.textContent!==detail)partsHint.textContent=detail;
  partsHint.hidden=!hint;
  retrySources.hidden=!sourceListReady()||!['error','empty'].includes(sourceState);
  retrySources.disabled=importBusy;
  const inspect=$('inspectFile'),layout=$('importFormat').value;
  inspect.disabled=importBusy||!sourcePath||!layout||Boolean(hint);
  inspectHint.textContent=!sourcePath?'Сначала выберите файл.':!layout?'Сначала выберите структуру Excel.':
   hint===missingSource?'Проверка доступна после выбора источника отчёта.':hint;
  inspectHint.hidden=!inspectHint.textContent;
 }
 function renderSources(sources){
  const labels=sources.map(({id,name})=>{
   const label=el('label'),input=el('input');
   input.type='radio';input.name='report-part-source';input.value=id;
   input.checked=id===preferredSource;
   input.addEventListener('change',()=>{
    if(!input.checked||input.disabled||!sourceInputs.includes(input)||selectedSource()!==id)return;
    preferredSource=id;
    changed();
   });
   label.append(input,el('span',name));
   sourceInputs.push(input);
   return label;
  });
  partsGroup.replaceChildren(...labels);
  if(!sourceInputs.some(input=>input.checked))preferredSource='';
 }
 // Keep a choice only while refreshing the same workspace. The request identity
 // also protects a round trip to a database with the same token and revision.
 function showPartSources(){
  const workspace=workspaceKey(),key=sourceListKey();
  if(partsWorkspace!==workspace){
   partsWorkspace=workspace;partsListKey=null;preferredSource='';
  }
  if(!sourceListReady()||partsListKey!==key){
   partsListKey=null;sourceInputs=[];partsGroup.replaceChildren();sourceState='loading';
  }
  if(!partsMode()||!sourceListReady()||partsListKey===key){updateSourceControls();return;}
  partsListKey=key;
  sourceState='loading';sourceFailure='';
  updateSourceControls();
  const request=++sourceRequest;
  const current=()=>request===sourceRequest&&partsListKey===key&&sourceListKey()===key&&sourceListReady();
  async function load(){
   try{
    const sources=await api.nativePartsImportSources(workspaceState().workspace_token);
    if(!current())return;
    if(!Array.isArray(sources)||sources.some(row=>typeof row?.id!=='string'||!row.id.trim()||
       typeof row.name!=='string'||!row.name.trim())||new Set(sources.map(row=>row.id)).size!==sources.length)
     throw Error('Некорректный список источников.');
    renderSources(sources);
    sourceState=sources.length?'ready':'empty';
   }catch(error){
    if(!current())return;
    sourceState='error';
    sourceFailure=String(error?.message||error);
   }
   if(current())updateSourceControls();
  }
  void load();
 }
 function syncReplacement(result){
  const replace=$('replaceExisting');
  replace.checked=false;replace.parentElement.hidden=!((result?.source?result.replacementCount:result?.conflicts?.replacements)>0);
  const label=$('f32ReplaceLabel');if(label)label.textContent=result?.source?'Заменить прежний вклад выбранного источника':'Заменить уже сохранённый отчёт за совпадающий период';
  partsOther.checked=false;partsOtherField.hidden=!(result?.otherSourceCount>0);
  periodOverlap.checked=false;
  periodOverlapField.hidden=!(result&&personalPeriodReview()&&!personalPeriodBlock()&&result.conflicts?.cross_type_overlaps>0);
 }
 const importStatus=el('p',undefined,'muted small');importStatus.id='unifiedImportStatus';importStatus.setAttribute('aria-live','polite');$('importPreview').before(importStatus);
 let personalImportControl=null;
 const cancelPersonalImport=button('Отменить обработку Excel',()=>{
  cancelPersonalImport.disabled=true;
  personalImportControl?.abort();
  status('unifiedImportStatus','Запрошена отмена. Ожидаем результат операции…');
 });
 cancelPersonalImport.id='cancelPersonalExcel';cancelPersonalImport.hidden=true;
 function startPersonalImport(parts){
  if(!parts||!personalParts())return undefined;
  personalImportControl=new AbortController();
  cancelPersonalImport.hidden=false;cancelPersonalImport.disabled=false;
  return personalImportControl.signal;
 }
 function finishPersonalImport(){
  personalImportControl=null;cancelPersonalImport.hidden=true;
 }
 const personalImportCancelled=error=>personalImportControl?.signal.aborted&&/cancelled|AbortError/i.test(String(error));
 const stepLabel=el('ol',undefined,'upload-step');
 stepLabel.id='uploadStep';stepLabel.setAttribute('aria-label','Шаги загрузки Excel');
 for(const [index,label] of ['Файл','Структура и лист','Проверка','Сохранение'].entries()){
  const item=el('li'),number=el('span',String(index+1));
  number.setAttribute('aria-hidden','true');
  item.append(number,el('span',label));stepLabel.append(item);
 }
 // A snapshot refresh cannot establish whether an earlier Apply was published.
 // Save only a warning bit per destination. The key is not an operation proof.
 function warningKey(target){
  let key=14695981039346656037n;
  for(const c of target.toLowerCase())key=BigInt.asUintN(64,(key^BigInt(c.codePointAt(0)))*1099511628211n);
  return 'excel.pending.'+key.toString(16);
 }
 function needsCheck(target){
  if(!target)return false;
  if(unresolvedImports.has(target))return true;
  try{return window.localStorage?.getItem(warningKey(target))==='1';}catch{return false;}
 }
 function guardWrite(target,waiting){
  if(!target)return;
  if(!waiting)unresolvedImports.delete(target);
  try{
   if(waiting)window.localStorage?.setItem(warningKey(target),'1');
   else window.localStorage?.removeItem(warningKey(target));
  }catch{/* In-memory guard still applies in this session. */}
 }
 const unresolvedImports=new Set();
 const sharedTarget=()=>workspaceState()?.mode==='shared'?(activeWorkspace()||workspaceState().workspace_token):null;
 const unknownImport='Результат записи неизвестен. Не повторяйте запись. Сначала проверьте состояние общей базы и сверьте отчёты.';
 const importWarning=el('section',undefined,'upload-outcome');
 importWarning.id='sharedImportWarning';importWarning.dataset.kind='error';importWarning.tabIndex=-1;
 importWarning.setAttribute('aria-labelledby','sharedImportWarningTitle');
 const warningTitle=el('h3','Результат записи в общую базу неизвестен');
 warningTitle.id='sharedImportWarningTitle';
 const checkedImport=button('Я проверил общую базу и сверил отчёты',()=>{
  if(importBusy||importWarning.hidden||!workspaceReady())return;
  guardWrite(sharedTarget(),false);
  resetReview('Сверка отмечена вручную. Для новой записи заново проверьте Excel.');
  goToControl($('inspectFile').disabled?$('excelFile'):$('inspectFile'));
 });
 checkedImport.id='sharedImportChecked';
 const checkHint=el('p');
 importWarning.append(warningTitle,el('p','Отчёты могли сохраниться. Не повторяйте запись. Проверьте состояние общей базы и сверьте отчёты.'),checkHint,checkedImport);
 const outcome=el('section',undefined,'upload-outcome');
 outcome.hidden=true;
 const reviewHeading=el('h3','Excel проверен');
 reviewHeading.id='importReviewHeading';reviewHeading.tabIndex=-1;
 const consentError=el('p',undefined,'warn import-consent-error');
 consentError.id='importConsentError';consentError.hidden=true;
 let invalidConsent=null;
 function clearConsent(){
  if(invalidConsent){
   invalidConsent.removeAttribute?.('aria-invalid');
   invalidConsent.removeAttribute?.('aria-describedby');
  }
  invalidConsent=null;consentError.hidden=true;
 }
 function requestConsent(field,message){
  clearConsent();
  status('unifiedImportStatus',message);
  if(!field)return;
  consentError.textContent=message;consentError.hidden=false;
  const group=field.name==='f32LegacyBackup'?field.parentElement.parentElement:field.parentElement;
  group.after(consentError);
  invalidConsent=field;
  field.setAttribute('aria-invalid','true');field.setAttribute('aria-describedby',consentError.id);
  goToControl(field);
 }
 for(const field of [partsOther,periodOverlap,$('replaceExisting')])field.addEventListener('change',()=>{if(field===invalidConsent)clearConsent();});
 function showOutcome(kind,title,message,actions,moveFocus=true){
  outcome.dataset.kind=kind;outcome.hidden=false;
  const heading=el('h3',title),commands=el('div',undefined,'actions');
  heading.tabIndex=-1;commands.append(...actions);outcome.replaceChildren(heading,el('p',message),commands);
  if(moveFocus)goToControl(heading);
 }
 function goToControl(control){
  control?.focus?.({preventScroll:true});control?.scrollIntoView?.({block:'center'});
 }
 const selectAnother=()=>button('Выбрать другой файл',()=>chooseSource());
 const inspectHint=el('p',undefined,'muted small');inspectHint.id='inspectFileHint';
 const layoutCards=el('div',undefined,'upload-layout-cards');
 layoutCards.id='importLayoutChoices';
 layoutCards.setAttribute('role','group');layoutCards.setAttribute('aria-label','Выбор структуры Excel');
 layoutCards.setAttribute('aria-describedby','importLayoutHint');
 const layoutHint=el('p',undefined,'muted small');layoutHint.id='importLayoutHint';
 layoutHint.setAttribute('aria-live','polite');
 const layoutExamples=[
  ['daily-wide','Названия слева, периоды в столбцах',[['Работа','Период 1','Период 2'],['Работа А','Кол-во / сумма','Кол-во / сумма']]],
  ['legacy','Названия повторяются для каждого периода',[['Период 1','Период 2'],['Работа А · кол-во / сумма','Работа А · кол-во / сумма']]]
 ];
 function layoutDiagram(rows){
  const diagram=el('span',undefined,'upload-layout-diagram');
  for(const cells of rows){const row=el('span');for(const cell of cells)row.append(el('span',cell));diagram.append(row);}
  return diagram;
 }
 for(const [value,title,rows] of layoutExamples){
  const card=button(undefined,()=>{
   if($('importFormat').value===value)return;
   $('importFormat').value=value;
   formatChanged();
  });
  card.dataset.layout=value;
  const diagram=layoutDiagram(rows);diagram.setAttribute('aria-hidden','true');
  card.append(el('span',title),diagram);layoutCards.append(card);
 }
 function updateImportStep(){
  const layout=$('importFormat').value;
  const activeStep=!outcome.hidden&&outcome.dataset.kind==='saved'?3:!sourcePath?0:!layout?1:review?3:2;
  Array.from(stepLabel.children).forEach((step,index)=>{
   step.setAttribute('aria-current',index===activeStep?'step':'false');
   step.dataset.complete=String(index<activeStep);
   step.children[0].textContent=index<activeStep?'✓':String(index+1);
  });
  const parameters=$('uploadParameterCard'),examples=$('uploadStructureExamples');
  if(parameters)parameters.hidden=!sourcePath;
  if(examples)examples.hidden=Boolean(sourcePath||$('uploadFilePicker').hidden);
  updateSourceControls();
  const confirmation=$('uploadConfirmation');
  if(confirmation)confirmation.hidden=!review;
  $('inspectFile').className='button '+(sourcePath&&layout&&!review?'primary':'secondary');
  const save=$('saveImport'),previewOnly=Boolean(personalPeriodBlock());
  const unresolved=needsCheck(sharedTarget());
  importWarning.hidden=!unresolved;
  checkedImport.disabled=importBusy||!workspaceReady();
  if(unresolved)checkHint.textContent=workspaceReady()?'Отметка о сверке не отправляет данные.':'Отметить сверку можно, когда общая база снова доступна и нет ожидающих операций.';
  save.disabled=importBusy||!review||!workspaceReady()||previewOnly||unresolved;
  save.textContent=unresolved?'Сначала сверьте отчёты':previewOnly?'Только предпросмотр':workspaceReady()?(workspaceState()?.mode==='shared'?'Сохранить в общую базу':'Сохранить в личную базу'):'База назначения недоступна';
  const heading=$('uploadSaveHeading');
  if(heading)heading.textContent=previewOnly?'Режим предпросмотра':'Сохранение отчётов';
  for(const card of layoutCards.children){
   card.disabled=importBusy||!sourcePath;
   card.setAttribute('aria-pressed',String(card.dataset.layout===layout));
  }
 }
 const rememberHint=el('input');rememberHint.type='checkbox';rememberHint.id='rememberFolderHint';
 const rememberLine=el('label',undefined,'checkline');rememberLine.hidden=true;
 rememberLine.append(rememberHint,el('span','Запомнить настройки на этом компьютере'));
 const rememberHelp=el('p','Сохранится только подсказка для последнего файла. После запуска заново выберите папку, файл и источник, проверьте параметры и отдельно включите автоимпорт.','muted small');
 rememberHelp.id='rememberFolderHelp';rememberHelp.hidden=true;
 rememberHint.setAttribute('aria-describedby',rememberHelp.id);
 $('saveDailyFolderRule').before(rememberLine);
 $('saveDailyFolderRule').before(rememberHelp);
 function importLock(){rememberHint.disabled=importBusy;partsOther.disabled=periodOverlap.disabled=importBusy;showPartSources();for(const id of ['excelFile','importType','importWeek','importMonth','sheetSelect','dailyYear','importMappingMode','replaceExisting'])$(id).disabled=importBusy||(id==='sheetSelect'&&!sourcePath);$('addImportMapping').disabled=importBusy;$('saveDailyFolderRule').disabled=importBusy||!review||personalPeriodReview();for(const root of [$('importColumnMappings'),$('importPeriodDates'),$('dailySheetChoices')])for(const control of root.querySelectorAll('input,select,textarea,button'))control.disabled=importBusy;updateImportStep();}
 function resetReview(message){
  rememberHint.checked=false;rememberLine.hidden=rememberHelp.hidden=true;
  if($('qualitySource').value==='pending'){
   renderedQuality=null;requests.delete('quality');++qualityTicket;cancelSearch();
   clearQualityResults();
  }
  extraPreviewPeriods=null;clearConsent();outcome.hidden=true;review=null;reviewContext=null;options=null;$('importPreview').replaceChildren();if(uploadMode==='quality'&&$('qualitySource').value==='pending'){qualityOffset=0;syncQualityPeriods();void loadQuality();}$('saveDailyFolderRule').hidden=true;$('saveImport').disabled=true;syncReplacement();updateImportStep();if(message!==undefined)status('unifiedImportStatus',message);}
 function changed(){++parameterTicket;resetReview(sourceWasChecked?'Настройки изменены. Проверьте Excel заново.':'');}
 function periodLayoutChanged(){
  $('importPeriodDates').replaceChildren(el('p','Даты наборов будут показаны после проверки Excel.','muted small'));
  changed();
 }
 function formatChanged(){
  const layout=$('importFormat').value,wide=layout==='daily-wide',kind=$('importType').value;
  const example={day:'два дня',week:'две недели',month:'два месяца'}[kind]||'два периода';
  layoutHint.textContent=wide?'Названия работ указаны один раз слева. Например, за '+example+' справа идут две пары «Количество / Сумма». Если в файле один период без даты, укажите начало вручную.':layout==='legacy'?'За '+example+' в таблице два набора «Работа / Количество / Сумма». В каждом наборе могут быть свои работы.':'Посмотрите на заголовки Excel. Названия работ указаны один раз слева или повторяются для каждого периода?';
  if($('ordinaryImportHint'))$('ordinaryImportHint').hidden=layout!=='legacy';
  $('sheetSelect').parentElement.hidden=wide;
  if($('importAdvanced'))$('importAdvanced').hidden=layout!=='legacy';
  $('dailyWideOptions').hidden=!wide;$('dailyYear').parentElement.hidden=!wide;$('importType').disabled=importBusy;
  $('weekStartLabel').hidden=!layout||kind==='month';$('monthStartLabel').hidden=!layout||kind!=='month';
  $('importDateCaption').textContent=(kind==='day'?'Дата первого дня':'Начало первой недели')+(wide?' (при необходимости)':'');
  for(const row of wideSheetRows){
   if(kind!=='day')row.period.value='dates';
   row.period.parentElement.hidden=kind!=='day';
  }
  if($('unifiedWideSheetMode'))updateWideSheetSummary();
  periodLayoutChanged();showPartSources();
 }
 function mappingRow(value={}){
  const row=el('div',undefined,'import-date-grid');row.dataset.mapping='true';
  for(const [key,label,placeholder] of [['header_row','Строка заголовка','1'],['work_col','Работа','A'],['count_col','Количество','B'],['amount_col','Сумма','C']]){const field=el('label',label),input=el('input');input.dataset.field=key;input.value=value[key]||'';input.placeholder=placeholder;input.maxLength=6;field.append(input);row.append(field);input.addEventListener('input',periodLayoutChanged);}
  row.append(button('Удалить набор',()=>{row.remove();periodLayoutChanged();}));$('importColumnMappings').append(row);return row;
 }
 function columnName(n){let text='';for(;n>0;n=Math.floor((n-1)/26))text=String.fromCharCode(65+(n-1)%26)+text;return text;}
 function columnSets(){
  if($('importMappingMode').value!=='manual')return null;
  return [...$('importColumnMappings').querySelectorAll('[data-mapping]')].map(row=>{
   const read=key=>row.querySelector('[data-field="'+key+'"]').value;
   return {header:read('header_row'),work:read('work_col'),count:read('count_col'),amount:read('amount_col')};
  });
 }
 $('addImportMapping').addEventListener('click',()=>{mappingRow();periodLayoutChanged();});
 $('importMappingMode').addEventListener('change',()=>{$('importManualWrap').hidden=$('importMappingMode').value!=='manual';if(!$('importColumnMappings').children.length)mappingRow();periodLayoutChanged();});
 for(const id of ['importFormat','importType'])$(id).addEventListener('change',formatChanged);
 for(const id of ['importWeek','importMonth','sheetSelect'])$(id).addEventListener('change',periodLayoutChanged);
 $('dailyYear').addEventListener('change',changed);
 function updateWideSheetSummary(){
  const explicit=$('unifiedWideSheetMode').value==='selected',chosen=wideSheetRows.filter(row=>row.box.checked);
  const summary=$('unifiedWideSheets');summary.value=explicit?chosen.map(row=>row.name).join('; '):'';summary.hidden=!explicit;
  $('unifiedSequentialHint').hidden=!explicit||!chosen.some(row=>row.period.value!=='dates');
 }
 function renderWideSheetChoices(found){
  const root=$('dailySheetChoices');root.replaceChildren();wideSheetRows=[];
  const controls=el('div',undefined,'wide-sheet-controls'),selection=el('div',undefined,'wide-sheet-selection');
  const label=el('label','Листы для загрузки'),mode=el('select');mode.id='unifiedWideSheetMode';
  for(const [value,text] of [['auto','Все листы с единым списком'],['selected','Только отмеченные листы']]){const option=el('option',text);option.value=value;mode.append(option);}
  mode.value='auto';label.append(mode);
  controls.append(label,el('p','Можно выбрать несколько листов. Каждая пара столбцов соответствует одному отчётному периоду.','muted small'));
  mode.addEventListener('change',()=>{updateWideSheetSummary();changed();});
  const summaryLabel=el('label','Отмеченные листы');
  const summary=el('textarea',undefined,'wide-sheet-summary');summary.id='unifiedWideSheets';summary.rows=1;summary.readOnly=true;
  summaryLabel.append(summary);
  const list=el('div',undefined,'wide-sheet-list');
  selection.append(summaryLabel,list);root.append(controls,selection);
  for(const [i,sheet] of found.entries()){
   const row=el('div',undefined,'daily-sheet-option'),checkLabel=el('label',undefined,'checkline'),box=el('input');box.type='checkbox';box.id='unifiedWideSheet'+i;
   checkLabel.append(box,el('span',sheet.name));row.append(checkLabel);
   const periodLabel=el('label',undefined,'wide-sheet-period'),period=el('select');period.id='unifiedWidePeriod'+i;
   period.setAttribute('aria-label','Даты дневных колонок · '+sheet.name);
   for(const [value,text] of [['dates','Даты указаны в Excel'],['q1','I квартал подряд'],['q2','II квартал подряд'],['q3','III квартал подряд'],['q4','IV квартал подряд'],['year','Весь год подряд']]){const option=el('option',text);option.value=value;period.append(option);}period.value='dates';periodLabel.append(period);row.append(periodLabel);
   wideSheetRows.push({name:sheet.name,box,period});
   box.addEventListener('change',()=>{mode.value='selected';updateWideSheetSummary();changed();});
   period.addEventListener('change',()=>{box.checked=true;mode.value='selected';updateWideSheetSummary();changed();});list.append(row);
  }
  const hint=el('p','Для последовательных колонок укажите год выше и квартал каждого отмеченного листа. Требуется ровно одна пара «Количество / Сумма» на каждый день; итог квартала по дням не распределяется. Даты и количество отчётов проверьте до сохранения.','muted small');hint.id='unifiedSequentialHint';root.append(hint);
  const wideMap=el('textarea');wideMap.id='unifiedWideMapping';wideMap.rows=3;wideMap.maxLength=8192;wideMap.placeholder='Ручные столбцы по листам: Имя листа; строка заголовка; работа; первое количество; итог количества; итог суммы';wideMap.addEventListener('input',changed);wideManual.replaceChildren(el('summary','Указать столбцы вручную'),wideMap);
  for(const sheet of found.filter(sheet=>mappingSheetLabel(sheet.name)!==sheet.name)){
   wideManual.append(button('Добавить строку для «'+sheet.name+'»',()=>{
    wideMap.value+=(wideMap.value.trim()?'\n':'')+mappingSheetLabel(sheet.name)+'; 1; A; B';
    changed();wideMap.focus();
   }));
  }
  root.append(wideManual);
  updateWideSheetSummary();return wideMap;
 }
 function applyFolderRule(rule,found,wideMap){
  const autoSheets=rule.sheet?found.filter(sheet=>sheet.name===rule.sheet):found;
  if(rule.format==='daily-wide'||rule.format==='period-pairs'||rule.format==='auto'&&autoSheets.length===1&&autoSheets[0].dailyWide){
   $('importType').value=rule.type||'day';
   $('importWeek').value=rule.start||'';$('importMonth').value=(rule.start||'').slice(0,7);
   $('importFormat').value='daily-wide';
   $('dailyYear').value=String(rule.year||'');
   const available=new Set(found.map(sheet=>sheet.name));
   const mappings=Object.entries(rule.mappings||{});
   const missing=[...(rule.sheets||[]),...mappings.map(([name])=>name)].some(name=>!available.has(name));
   const sourceSheets=rule.format==='auto'?autoSheets.map(sheet=>sheet.name):rule.sheets;
   if(sourceSheets?.length||missing){
    $('unifiedWideSheetMode').value='selected';
    for(const row of wideSheetRows)row.box.checked=!missing&&sourceSheets.includes(row.name);
    updateWideSheetSummary();
   }
   wideMap.value=mappings.filter(([name])=>available.has(name)).map(([name,m])=>
    [mappingSheetLabel(name),m.headerRow+1,columnName(m.workCol+1),columnName(m.firstDayCol+1),
     m.totalCountCol===undefined?'':columnName(m.totalCountCol+1),
     m.totalAmountCol===undefined?'':columnName(m.totalAmountCol+1)].join('; ')).join('\n');
   formatChanged();
   if(missing)status('unifiedImportStatus','Лист из сохранённого правила отсутствует. Отметьте листы для проверки и при необходимости уточните столбцы.');
   return;
  }
  $('importFormat').value='legacy';$('importType').value=rule.type||'week';
  $('importWeek').value=rule.start||'';$('importMonth').value=(rule.start||'').slice(0,7);
  const selected=rule.sheet?found.find(sheet=>sheet.name===rule.sheet):found.length===1?found[0]:null;
  const select=$('sheetSelect');
  if(!selected){
   const prompt=el('option','Выберите лист…');prompt.value='';prompt.disabled=true;select.prepend(prompt);
  }
  select.value=selected?.component||'';formatChanged();
  if(!selected)status('unifiedImportStatus',rule.sheet?'Лист из сохранённого правила отсутствует. Выберите лист для проверки.':'В книге несколько листов. Выберите лист для проверки.');
 }
 function clearSourceOverrides(){
  $('importWeek').value='';$('importMonth').value='';$('dailyYear').value='';
  $('importMappingMode').value='auto';$('importColumnMappings').replaceChildren();$('importManualWrap').hidden=true;
  $('replaceExisting').checked=false;$('importPeriodDates').replaceChildren();
 }
 function selectionError(error){
  const detail=String(error?.message||error);
  const refused='Не удалось выбрать Excel. Данные не записаны. ';
  if(detail.endsWith('ZIP preflight unsupported or oversized entry'))
   return refused+'Часть книги имеет неподдерживаемый формат или превышает 128 МиБ после распаковки. Выберите другой файл или выгрузите только нужные столбцы в новый XLSX.';
  if(detail.endsWith('XLSX archive byte limit'))
   return refused+'Размер файла превышает допустимый. Выгрузите только нужные столбцы в новый XLSX.';
  if(detail.endsWith('cell coordinate limit')||detail.endsWith('row coordinate limit'))
   return refused+'Номер строки или столбца превышает допустимый для этого режима. Перенесите нужные поля ближе к началу нового листа.';
  return 'Не удалось выбрать Excel: '+detail;
 }
 async function chooseSource(event,requestedPath=null){
  event?.preventDefault();event?.stopImmediatePropagation?.();if(importBusy)return;
  let ticket=sourceTicket,retargeting=false;importBusy=true;importLock();
  try{const path=requestedPath||await api.chooseWideXlsx();if(ticket!==sourceTicket)return;if(!path){status('unifiedImportStatus','Выбор файла отменён.');return;}
   ticket=++sourceTicket;retargeting=true;sourceWasChecked=false;sourceFolderContext=null;const previousPath=sourcePath;
   sourcePath=null;sheets=[];resetReview('');updateSelectedBook();
   const context=await api.nativeImportFolderContext(path);if(ticket!==sourceTicket)return;
   const rule=context?.rule;
   if(rule||(previousPath&&previousPath!==path))clearSourceOverrides();
   const found=await api.nativeImportSheets(path,rule?.format==='auto'?rule:null);if(ticket!==sourceTicket)return;if(!Array.isArray(found)||!found.length||found.length>64||found.some(sheet=>typeof sheet.name!=='string'||!sheet.name||typeof sheet.component!=='string'||!sheet.component)||new Set(found.map(sheet=>sheet.name)).size!==found.length)throw Error('В XLSX не найдены доступные листы.');
   sourcePath=path;sourceFolderContext=context;sheets=found;$('sheetSelect').replaceChildren();for(const sheet of found){const o=el('option',sheet.name);o.value=sheet.component;$('sheetSelect').append(o);}
   $('sheetSelect').value=found[0].component;
   status('excelFileStatus',path.split(/[\\/]/).pop());status('unifiedImportStatus','Файл выбран. Проверьте лист и даты, затем нажмите «Проверить Excel».');
   const wideMap=renderWideSheetChoices(found);
   $('importPeriodDates').replaceChildren(el('p','Даты наборов будут показаны после проверки Excel.','muted small'));
   if(rule?.format==='auto'&&found.every(sheet=>sheet.classicDaily===true)){
    applyFolderRule({...rule,format:'daily-wide',type:'day',start:'',sheet:''},found,wideMap);
    status('unifiedImportStatus','Распознаны дневные значения с единым списком работ. Проверьте даты листов.');return;
   }
   if(rule?.format==='auto'){
    const matches=rule.sheet?found.filter(sheet=>sheet.name===rule.sheet):found;
    if(matches.length!==1||typeof matches[0].dailyWide!=='boolean'||matches[0].layout===null){
     $('importType').value=rule.type||'week';$('importFormat').value='';formatChanged();
     status('unifiedImportStatus','Не удалось однозначно определить структуру правила. Выберите структуру и проверьте файл.');return;
    }
   }
   if(rule)applyFolderRule(rule,found,wideMap);
   else if(found.every(sheet=>Object.hasOwn(sheet,'layout'))){
    const layout=found[0].layout,clear=layout&&found.every(sheet=>sheet.layout===layout);
    $('importFormat').value=clear?layout:'';formatChanged();
    status('unifiedImportStatus',clear?'Структура предложена по заголовкам Excel. Проверьте период и при необходимости измените структуру.':'Выберите структуру по заголовкам Excel, затем проверьте файл.');
   }

  }catch(error){if(ticket!==sourceTicket)return;if(retargeting){clearSourceOverrides();sourcePath=null;sourceFolderContext=null;sheets=[];$('sheetSelect').replaceChildren();status('excelFileStatus','Выберите файл');}status('unifiedImportStatus',selectionError(error));}
  finally{importBusy=false;importLock();updateSelectedBook();}
 }
 $('excelFile').addEventListener('click',chooseSource);
 function validDate(text){return /^\d{4}-\d{2}-\d{2}$/.test(text)&&Number.isFinite(Date.parse(text+'T00:00:00Z'))&&new Date(text+'T00:00:00Z').toISOString().slice(0,10)===text;}
 // Preserve native sheet names when the editor uses one mapping per line.
 function mappingSheetLabel(name){return /[\r\n]/.test(name)||name.startsWith('"')?JSON.stringify(name):name;}
 function importForm(wide){
  const kind=$('importType').value,date=$(kind==='month'?'importMonth':'importWeek').value;
  const form={kind,date,organizations:UI.snapshot?.org_names||[]};
  if(!$('importFormat').value)throw Error('Выберите структуру показателей в Excel.');
  if(wide){
   const selected=$('unifiedWideSheetMode').value==='selected'?
    wideSheetRows.filter(row=>row.box.checked).map(row=>({name:row.name,period:row.period.value})):null;
   return {...form,layout:{kind:'wide',form:{selected,year:$('dailyYear').value,sheets:sheets.map(row=>row.name),
    mapping:$('unifiedWideMapping')?.value||''}}};
  }
  const inputs=[...$('importPeriodDates').querySelectorAll('input[data-ordinal]')];
  const periodDates=inputs.some(input=>input.value!==input.dataset.original)?inputs.map(input=>input.value):null;
  const sheet=sheets.find(row=>row.component===$('sheetSelect').value)?.component||'';
  return {...form,layout:{kind:'legacy',form:{sheet,mappings:columnSets(),periodDates}}};
 }
 function renderReview(result,dates){
  const personalPeriod=personalPeriodReview(),periodBlock=personalPeriodBlock(),previewOnly=Boolean(periodBlock);
  syncReplacement(previewOnly?null:result);
  const destination=$('uploadConfirmationNote');
  if(destination)destination.textContent='База назначения: '+databaseScope().label+' · '+result.reportCount+' '+reportNoun(result.reportCount)+' · '+result.rowCount+' '+rowNoun(result.rowCount)+(previewOnly?'. '+periodBlock:'. Перед сохранением Excel будет проверен повторно.');
  const c=result.conflicts||{},q=result.quality||{},root=$('importPreview');root.replaceChildren();const summary=el('div',undefined,'kpi-grid');
  const cells=result.processedCellCount;
  const metrics=[
   ['Отчётов',result.reportCount], ['Строк работ',result.rowCount],
   ['Обработано ячеек в книге',Number.isSafeInteger(cells)&&cells>=0?cells.toLocaleString('ru-RU'):null],
   ['Новых отчётов',c.new_reports], ['Замен',c.replacements], ['Пересечений',c.cross_type_overlaps],
   ['Ошибок',q.issues], ['Замечаний источника',q.relevant_source_issues]
  ];
  if(q.mismatch_reports>0)metrics.push(['Отчётов с расхождениями',q.mismatch_reports]);
  if(q.omitted_rows>0)metrics.push(['Пропущено строк работ',q.omitted_rows]);
  for(const [title,value] of metrics){
   const box=el('div',undefined,'kpi');
   box.append(el('strong',show(value)),el('span',title));
   summary.append(box);
  }
  root.append(summary);
  const rows=el('div');page(rows,'Найденные периоды — ограниченная выборка',['Период','До','Тип','Строк','Замечаний'],(result.sampleReports||[]).map(r=>[displayDate(r.start),displayDate(r.end),kinds[r.kind]||r.kind,r.rows,r.issues]));root.append(rows);if(result.periodRange)root.prepend(el('p','Распознаны периоды: '+displayDate(result.periodRange.from)+' — '+displayDate(result.periodRange.to)+' · '+(kinds[result.periodRange.kind]||result.periodRange.kind)));
  root.append(button('Просмотреть все замечания',()=>{ unlinkReport();$('qualitySource').value='pending';syncQualityPeriods();return openUploadView('quality');}));
  const issues=[...(result.sampleReportIssues||[]),...(result.sampleSourceIssues||[])];
  if(issues.length){
   const details=el('div',undefined,'upload-review-issues');
   page(details,personalPeriod?'Замечания при проверке — выборка':'Замечания при проверке',['Лист','Строка Excel','Ячейка Excel','Замечание'],
    issues.map(issue=>[issue.sheet,issue.source_row??issue.row,[...new Set([...(issue.cells||[]),issue.work_cell,issue.count_cell,issue.amount_cell].filter(Boolean))].join(', ')||null,issue.reason||issue.type||'Замечание']));
   root.append(details);
  }
  renderImportDates(dates);
  const sequential=Object.keys(options.sequential_periods||{}).length>0;
  $('saveDailyFolderRule').hidden=Boolean(workspaceState()?.parts_only)||personalPeriod||$('importFormat').value!=='daily-wide'||!api.nativeSetRuleChecked||!sourceFolderContext||sequential;
  if(sequential)root.append(el('p','Последовательные дневные колонки загружаются вручную после проверки. Настройка автоимпорта для них не сохраняется.','muted small'));
  if(!previewOnly&&result.catalogEntries>0)root.append(el('p','Услуг в справочнике Excel: '+result.catalogEntries+'. Новые названия будут добавлены вместе с отчётами.'));

  status('unifiedImportStatus',previewOnly?'Проверка завершена. Отчёты не изменены. '+periodBlock:'Проверка завершена. Просмотрите периоды, замены, пересечения и замечания до сохранения.');
 }
 function renderImportDates(dates){
  const editor=$('importPeriodDates');
  editor.replaceChildren();
  dates.forEach((original,i)=>{
   const label=el('label','Набор '+(i+1)),input=el('input');
   input.type='date';input.value=options.periodDates?.[i]??original;
   input.dataset.ordinal=String(i);input.dataset.original=original;
   input.addEventListener('change',changed);label.append(input);editor.append(label);
  });
 }
 function previewAmount(full,incomplete){
  const amount=n=>Number.isFinite(n)?amountFormat.format(n):show(n);
  if(full!=null||!incomplete)return amount(full);
  return incomplete.knownAmount==null?'— (нет известных сумм)':
   '— (известная сумма: '+amount(incomplete.knownAmount)+', данные неполные)';
 }
 function replacementTotals(review){
  const legacy=review.legacyReplacement;
  return {
   previous:previewAmount(legacy.previousAmount,review.legacyPreviousIncompleteAmount),
   active:previewAmount(legacy.activeAmount,review.sampleDays[0]?.combinedIncompleteAmount),
  };
 }
 function renderWorkReductions(root,result){
  if(!result.replacementCount)return;
  const incomplete='Неполные данные о замене работ. Проверьте Excel заново перед сохранением.';
  const entries=value=>{
   if(!value||typeof value!=='object'||Array.isArray(value))throw Error(incomplete);
   return Object.entries(value);
  };
  const days=entries(result.workReductions);
  if(days.length!==result.replacementCount)throw Error(incomplete);
  const changes=[];
  let removed=0;
  for(const [day,groups] of days){
   if(!/^\d{4}-\d{2}-\d{2}$/.test(day))throw Error(incomplete);
   const start=changes.length;
   for(const [org,works] of entries(groups)){
    const records=entries(works);
    if(!org||!records.length)throw Error(incomplete);
    for(const [work,pair] of records){
     if(!work||!Array.isArray(pair)||pair.length!==2||!pair.every(Number.isSafeInteger)||
        pair[0]<=pair[1]||pair[1]<0)throw Error(incomplete);
     removed+=pair[0]-pair[1];
     changes.push([displayDate(day),org,work,...pair]);
    }
   }
   if(changes.length===start)changes.push([displayDate(day),'—','Без уменьшения числа строк','—','—']);
  }
  const source='«'+result.source.name+'»';
  if(!removed){
   root.append(el('p','В источнике '+source+' число строк ни по одной работе не уменьшится.'));
   if(result.reportCount<=result.sampleDays.length)return;
  }else{
   root.append(el('h3','Удаляемые строки · '+result.source.name),
    el('p','Строк к удалению: '+removed+'. Вклады других источников сохранятся. Ноль в последнем столбце означает, что у выбранного источника в этом подразделении работа исчезнет полностью.'));
   const label=$('f32ReplaceLabel');
   if(label)label.textContent='Я проверил список удаляемых строк и подтверждаю замену вклада '+source;
  }
  const table=el('div'),size=12;
  let offset=0;
  const previous=button('Предыдущие строки',()=>draw(offset-size));
  const next=button('Следующие строки',()=>draw(offset+size));
  const range=el('span'),jump=el('select');
  range.setAttribute('role','status');
  function draw(start){
   offset=start;
   const slice=changes.slice(start,start+size);
   const {wrap}=page(table,'Изменение числа строк по дням замены',
    ['День','Подразделение','Работа','Было строк','Останется строк'],slice);
   wrap.tabIndex=0;
   wrap.setAttribute('aria-label','Изменения работ по дням');
   for(const cell of wrap.querySelectorAll('td')){
    cell.style.whiteSpace='pre-wrap';
    cell.style.overflowWrap='anywhere';
   }
   range.textContent='Показано '+(start+1)+'–'+(start+slice.length)+' из '+changes.length;
   jump.value=String(start);
   previous.disabled=start===0;
   next.disabled=start+slice.length===changes.length;
  }
  draw(0);
  root.append(table);
  if(changes.length>size){
   const pager=el('div',undefined,'upload-review-actions');
   jump.setAttribute('aria-label','Страница изменений по дням');
   for(let i=0;i<changes.length;i+=size){
    const first=changes[i][0],last=changes[Math.min(i+size,changes.length)-1][0];
    const option=el('option',(i/size+1)+'. '+first+(first===last?'':' — '+last));
    option.value=String(i);jump.append(option);
   }
   jump.addEventListener('change',()=>draw(Number(jump.value)));
   pager.append(previous,jump,range,next);
   root.append(pager);
  }
 }
 function renderJointDays(root,result){
  const days=Object.entries(result.jointDays||{}),other=result.otherSource;
  if(!result.otherSourceCount&&!days.length)return;
  const incomplete='Не удалось проверить полный список дат совместного учёта. Проверьте Excel заново.';
  if(!other?.id||other.id===result.source.id||!other.name||!days.length||
     days.length!==result.otherSourceCount||days.length>result.changedCount)throw Error(incomplete);
  const groups=new Map();
  for(const [day,reason] of days){
   if(!validDate(day)||typeof reason?.manualColumns!=='boolean'||typeof reason.matchingFileOrData!=='boolean'||
      typeof reason.replaces!=='boolean'||!(reason.manualColumns||reason.matchingFileOrData))throw Error(incomplete);
   const why=[reason.manualColumns&&'столбцы выбраны вручную',reason.matchingFileOrData&&'совпадает файл или вклад за день'].filter(Boolean).join(', ');
   const label=(reason.replaces?'Замена':'Добавление')+' · '+why;
   if(!groups.has(label))groups.set(label,[]);
   groups.get(label).push(day);
  }
  root.append(el('h3','Совместный учёт · дней: '+days.length),
   el('p','Вклад «'+result.source.name+'» и сохранённый вклад «'+other.name+'» войдут в общий итог. Проверьте, что работы не будут учтены дважды.'));
  for(const [label,dates] of groups)root.append(el('p',label+' — '+dates.sort().map(displayDate).join(', ')));
 }
 function renderPartsReview(result,dates){
  syncReplacement(result);
  const root=$('importPreview');root.replaceChildren(el('p','Источник: '+result.source.name),
   el('p','Дней: '+result.reportCount+' · новых вкладов: '+(result.changedCount-result.replacementCount)+' · замен: '+result.replacementCount));
  const rows=el('div');
  page(rows,result.reportCount>result.sampleDays.length?'Первые дни предпросмотра':'Вклад по дням',
   ['День','Прежний вклад, сумма','Новый вклад, сумма','Общий итог, сумма'],
   result.sampleDays.map(day=>[displayDate(day.day),
    day.replaces?previewAmount(day.previousAmount,day.previousIncompleteAmount):'Нет части',
    previewAmount(day.sourceAmount,day.sourceIncompleteAmount),
    previewAmount(day.combinedAmount,day.combinedIncompleteAmount)]));
  root.append(rows);
  if(result.reportCount>result.sampleDays.length)root.append(el('p',
   'Суммы показаны только за первые '+result.sampleDays.length+' из '+result.reportCount+' дней.'+
   (result.replacementCount?' Проверка работ охватывает все дни замены.':'')));
  renderWorkReductions(root,result);
  renderJointDays(root,result);
  const quality=result.quality;
  if(quality.issues||quality.mismatch_reports||quality.relevant_source_issues)root.append(el('p','Есть замечания к качеству Excel. Их нужно подтвердить при сохранении.'));
  const legacy=result.legacyReplacement;
  if(legacy){
   const totals=replacementTotals(result);
   root.append(el('h3','Замена отчёта без источника за '+displayDate(legacy.day)),
    el('p','Прежний итог: '+totals.previous+'. Итог после замены: '+totals.active+
     '. Источник «'+legacy.missingSource+'» пока отсутствует. Прежний отчёт перестанет входить в общий итог.'));
   const backup=el('fieldset');backup.append(el('legend','Выберите, сохранять ли копию прежнего отчёта'));
   for(const [value,text] of [['with_backup','С проверенной копией'],['without_backup','Без копии. Восстановление прежнего отчёта не гарантировано.']]){
    const item=el('label',undefined,'checkline'),choice=el('input');
    choice.type='radio';choice.name='f32LegacyBackup';choice.addEventListener('change',clearConsent);choice.value=value;item.append(choice,el('span',text));backup.append(item);
   }
   root.append(backup);
  }
  const destination=$('uploadConfirmationNote');if(destination)destination.textContent='База назначения: '+databaseScope().label+'\nИсточник отчёта: '+result.source.name;
  renderImportDates(dates);
  const watch=$('saveDailyFolderRule');
  watch.hidden=!(workspaceState()?.parts_folder_available&&sourceFolderContext&&$('importFormat').value==='daily-wide'&&
    !legacy&&!options.start&&!Object.keys(options.sequential_periods||{}).length);
  rememberLine.hidden=rememberHelp.hidden=watch.hidden||!workspaceState()?.parts_only;
  if(!watch.hidden)watch.textContent='Задать правило на этот сеанс · '+result.source.name;
  status('unifiedImportStatus','Проверка завершена. Сверьте источник и суммы перед сохранением.');
 }
 function sameFolderRule(left,right){
  if(left===right)return true;
  if(!left||!right||typeof left!=='object'||typeof right!=='object')return false;
  const keys=Object.keys(left);
  return keys.length===Object.keys(right).length&&keys.every(key=>Object.hasOwn(right,key)&&sameFolderRule(left[key],right[key]));
 }
 async function refreshRuleContext(source,rev){
  const previous=sourceFolderContext;
  if(!previous||rev<=previous.revision)return;
  const fresh=await api.nativeImportFolderContext(source);
  if(previous!==sourceFolderContext||!fresh||fresh.revision!==rev||fresh.folder!==previous.folder||fresh.name!==previous.name||
     fresh.nativeSignature!==previous.nativeSignature||!sameFolderRule(previous.rule??null,fresh.rule??null)){
   throw Error('Файл, папка или его правило изменились. Выберите файл заново.');
  }
  sourceFolderContext=fresh;
 }
 $('inspectFile').addEventListener('click',()=>inspectWorkbook(false));
 async function inspectWorkbook(replaceLegacy){
  if(importBusy||!sourcePath||!$('importFormat').value)return;
  const parts=partsMode(),sourceId=parts?selectedSource():null;
  if(parts&&!sourceId){showPartSources();return;}
  importBusy=true;resetReview();importLock();const rev=UI.revision,ticket=sourceTicket,parameters=parameterTicket,epoch=generation,workspace=workspaceState()?.workspace_token;
  const target=sharedTarget(),head=workspaceState()?.generation;
  const current=()=>epoch===generation&&ticket===sourceTicket&&UI.revision===rev&&parameters===parameterTicket&&
   workspace===workspaceState()?.workspace_token&&target===sharedTarget()&&(!target||head===workspaceState()?.generation)&&
   parts===partsMode()&&(!parts||selectedSource()===sourceId);
  const staleMessage='Данные или файл изменились. Проверьте Excel заново.';
  const assertCurrent=()=>{if(!current())throw Error(staleMessage);};
  try{
   const wide=$('importFormat').value==='daily-wide';
   await refreshRuleContext(sourcePath,rev);assertCurrent();
   const parsed=await api.nativeImportForm(importForm(wide));assertCurrent();
   if(parsed?.kind!==(wide?'wide':'legacy')||!parsed.options)throw Error('Некорректные параметры проверки Excel.');
   options=parsed.options;
   let result;
   if(parts){
    if(personalParts())status('unifiedImportStatus','Проверка файла Excel…');
    result=await api.nativePartsImportPreview({source:sourcePath,options:{kind:wide?'wide':'legacy',options},sourceId,workspaceToken:workspaceState().workspace_token,...(replaceLegacy?{replaceLegacy:true}:{})},startPersonalImport(parts));
   }else result=await (wide?api.nativeWideImportPreview(sourcePath,options):api.nativeLegacyImportPreview(sourcePath,options));
   assertCurrent();if(!result||typeof result.reviewToken!=='string'||!(parts?/^[a-f0-9]{128}$/:/^[a-f0-9]{64}$/).test(result.reviewToken)||
    (parts&&result.source?.id!==selectedSource())||replaceLegacy!==Boolean(result.legacyReplacement))throw Error('Некорректный токен проверки импорта.');
   const dates=wide?[]:await api.nativeImportPeriods(options.kind,options.start,result.reportCount);
   assertCurrent();
   if(!wide&&(!Array.isArray(dates)||dates.length!==result.reportCount))throw Error('Некорректные даты наборов Excel.');
   review=result;reviewContext={workspace,rev,target,head};
   if(parts)renderPartsReview(result,dates);else renderReview(result,dates);
   sourceWasChecked=true;
   if(!parts&&uploadMode==='quality'&&$('qualitySource').value==='pending'){syncQualityPeriods();void loadQuality();}
  }
  catch(error){
   if(!current()){resetReview(staleMessage);return;}
   const detail=String(error.message||error);
   resetReview();
   if(personalImportCancelled(error)){status('unifiedImportStatus','Проверка отменена. Отчёты не изменены.');return;}
   const legacyConflict=!replaceLegacy&&partsMode()&&/^\d{4}-\d{2}-\d{2}: За эту дату уже есть дневной отчёт без источника\.$/.test(detail);
   if(legacyConflict){
    status('unifiedImportStatus',detail);
    showOutcome('error','За эту дату уже есть отчёт',detail+' Прежний отчёт сохранится. Для остальных дней выберите копию Excel без этой даты. Сверьте исходные даты наборов, заново проверьте Excel и подтвердите сохранение.',[
     button('Проверить замену за этот день',()=>inspectWorkbook(true)),
     button('Выбрать копию без этой даты',()=>chooseSource()),
     button('Отменить загрузку',()=>{
      resetReview('Загрузка отменена. Отчёты не изменены.');
      void openUploadView('list');goToControl($('unifiedUploadList'));
     })]);
    return;
   }
   if($('importFormat').value==='daily-wide'){if(!/year|год/i.test(detail))wideManual.open=true;}else if($('importAdvanced'))$('importAdvanced').open=true;
   const message='Не удалось проверить Excel: '+detail;
   status('unifiedImportStatus',message);$('importPreview').replaceChildren();
   showOutcome('error','Файл требует исправления',message,[button('Изменить структуру',()=>{outcome.hidden=true;goToControl($('importType'));}),selectAnother()]);}
  finally{finishPersonalImport();importBusy=false;importLock();}
  // Unlocking the form reveals the review. Leave focus alone if the user moved on.
  if(review&&uploadMode==='import'&&reviewHeading.getClientRects?.().length&&
     (document.activeElement===document.body||document.activeElement===$('inspectFile'))){
   goToControl(reviewHeading);
  }
 }
 // The shared daily command returns the reviewed JSON plan including the
 // exact token. Compare it without assuming any object property order.
 function sameImportPlan(a,b){
  if(a===b)return true;
  if(!a||!b||typeof a!=='object'||typeof b!=='object'||Array.isArray(a)!==Array.isArray(b))return false;
  const keys=Object.keys(a);
  return keys.length===Object.keys(b).length&&keys.every(key=>Object.hasOwn(b,key)&&sameImportPlan(a[key],b[key]));
 }
 function matchesSharedImport(result,plan){
  const count=n=>Number.isSafeInteger(n)&&n>=0;
  if(!count(result?.revision)||!count(plan.reportCount)||!plan.reportCount)return false;
  if(plan.source){
   return typeof result.sourceName==='string'&&count(result.changedCount)&&result.changedCount<=plan.reportCount&&
    count(result.replacementCount)&&result.replacementCount<=result.changedCount&&
    count(result.otherSourceCount)&&result.otherSourceCount<=result.changedCount&&sameImportPlan(result,plan);
  }
  // Periods return ImportReceipt. An identical K-038 repeat can write zero reports.
  if(typeof result.operation_id!=='string'||!/^[0-9a-f]{64}$/.test(result.operation_id)||
     !count(plan.revision)||result.revision<plan.revision||!count(result.reports)||result.reports>plan.reportCount||
     !count(result.rows)||result.rows>plan.rowCount||!count(result.replaced)||result.replaced>(plan.conflicts?.replacements??0))return false;
  if(!result.reports)return result.rows===0&&result.replaced===0&&result.revision===plan.revision&&
   plan.conflicts?.new_reports===0&&plan.conflicts.replacements===plan.reportCount;
  return result.reports>=(plan.conflicts?.new_reports??0)&&
   (result.reports<plan.reportCount||result.rows===plan.rowCount);
 }
 // Keep A/B confirmations in the renderer. The modal has been removed by
 // showConfirmation before the next prompt or the native Excel write starts.
 function confirmExcel(message,parts,compatibility=false){
  if(!parts)return window.confirm(message);
  const dialog=el('dialog',undefined,'excel-import-dialog');
  dialog.id='excelImportDialog';
  const title=el('h2',compatibility?'Совместимость общей базы':'Подтверждение импорта');
  const body=el('p',message);
  title.id='excelImportDialogTitle';body.id='excelImportDialogText';
  dialog.setAttribute('aria-labelledby',title.id);
  dialog.setAttribute('aria-describedby',body.id);
  const actions=el('div',undefined,'actions');
  const cancel=el('button','Отмена','button secondary');
  const accept=el('button',compatibility?'Все компьютеры обновлены':'Проверить и сохранить','button primary');
  cancel.type=accept.type='button';
  actions.append(cancel,accept);
  dialog.append(title,body,actions);
  return showConfirmation({dialog,host:$('refNative'),initialFocus:cancel,
   choices:[[cancel,false],[accept,true]],dismissed:false});
 }
 $('saveImport').addEventListener('click',async()=>{
  if(importBusy||!review||!sourcePath||!options||!workspaceReady()||personalPeriodBlock())return;
  const target=sharedTarget(),head=workspaceState()?.generation;
  if(needsCheck(target))return;
  if(reviewContext?.target!==target||(target&&reviewContext.head!==head)){
   resetReview('Данные, файл или параметры изменились. Проверьте Excel заново.');return;
  }
  clearConsent();
  const personalPeriod=personalPeriodReview();
  const replace=$('replaceExisting').checked;
  const parts=Boolean(review.source);
  if(parts&&(reviewContext?.rev!==UI.revision||reviewContext.workspace!==workspaceState()?.workspace_token||review.source.id!==selectedSource())){
   resetReview('База, версия данных или источник изменились. Проверьте Excel заново.');return;
  }
  if(parts&&review.otherSourceCount>0&&!partsOther.checked){requestConsent(partsOther,'Подтвердите совместный учёт вкладов обоих источников.');return;}
  if((parts?review.replacementCount:review.conflicts?.replacements)>0&&!replace){
   requestConsent($('replaceExisting'),parts?'Подтвердите замену вклада источника.':'Подтвердите найденные замены отчётов.');return;
  }
  const crossType=review.conflicts?.cross_type_overlaps>0;
  if(personalPeriod&&crossType&&!periodOverlap.checked){
   requestConsent(periodOverlap,'Подтвердите сохранение отчётов обоих типов.');
   return;
  }
  const legacy=review.legacyReplacement;
  const backupChoice=legacy&&$('importPreview').querySelector('input[name="f32LegacyBackup"]:checked')?.value;
  if(legacy&&backupChoice!=='with_backup'&&backupChoice!=='without_backup'){
   requestConsent($('importPreview').querySelector('input[name="f32LegacyBackup"]'),'Укажите, сохранять ли копию прежнего отчёта.');return;
  }
  const checked={workspace:workspaceState()?.workspace_token,revision:UI.revision,generation,sourceTicket,parameterTicket,source:sourcePath,options,review,sourceId:parts?selectedSource():null,acceptOtherSource:partsOther.checked,wide:$('importFormat').value==='daily-wide'};
  const current=()=>workspaceReady()&&sharedTarget()===target&&(!target||workspaceState()?.generation===head)&&workspaceState()?.workspace_token===checked.workspace&&Number.isSafeInteger(checked.revision)&&UI.revision===checked.revision&&generation===checked.generation&&sourceTicket===checked.sourceTicket&&parameterTicket===checked.parameterTicket&&sourcePath===checked.source&&options===checked.options&&review===checked.review&&(!parts||selectedSource()===checked.sourceId&&review.source.id===checked.sourceId);
  let cancelled=false,awaitingSharedResult=false,sharedReceipt='';
  importBusy=true;importLock();
  try{
   const updateRequired=Boolean(target&&checked.review.requiresUpdatedClients);
   if(updateRequired){
    const message='Некоторые названия работ не поддерживаются старыми версиями. После записи Preview 13 и более ранние версии могут не открыть общую базу. Все компьютеры этой базы уже обновлены до версии с поддержкой расширенных названий работ?';
    if(await confirmExcel(message,parts,true)!==true){
     cancelled=current();partsOther.checked=false;
     status('unifiedImportStatus','Сохранение отменено. Сначала обновите все компьютеры общей базы до версии с поддержкой расширенных названий работ.');
     showOutcome('cancel','Сохранение отменено','Отчёты не записаны. После обновления всех компьютеров проверьте Excel заново.',[],false);
     return;
    }
    if(!current())throw Error('Данные, файл или параметры изменились. Проверьте Excel заново.');
   }
   let legacyChoice,legacyWarning='';
   if(legacy){
    legacyChoice={kind:'without_backup'};
    legacyWarning=' Без копии. Восстановление прежнего отчёта не гарантировано.';
    if(backupChoice==='with_backup'){
     const destination=await api.chooseSqliteBackupPath('analiz-before-'+legacy.day+'.sqlite3');
     if(!destination){cancelled=current();status('unifiedImportStatus','Сохранение отменено.');return;}
     legacyChoice={kind:'with_backup',destination};legacyWarning=' Сначала будет записана и проверена копия '+destination+'.';
    }
    if(!current())throw Error('Данные, файл или параметры изменились. Проверьте Excel заново.');
    const totals=replacementTotals(checked.review);
    legacyWarning=' Замена за '+displayDate(legacy.day)+': прежний итог '+totals.previous+', новый итог '+totals.active+
     '. Источник «'+legacy.missingSource+'» пока отсутствует.'+legacyWarning;
   }
   const quality=checked.review.quality;
   const hasWarnings=quality?.issues>0||quality?.mismatch_reports>0||quality?.relevant_source_issues>0;
   const warningCounts=[
    ['Замечаний в отчётах',quality?.issues],['Пропущено строк работ',quality?.omitted_rows],
    ['Отчётов с расхождениями',quality?.mismatch_reports],['Замечаний источника',quality?.relevant_source_issues],
    ['Принято строк работ',checked.review.rowCount??quality?.rows]
   ].filter(([,n])=>Number.isSafeInteger(n)&&n>=0).map(([label,n])=>label+': '+n);
   const qualityNotice=hasWarnings?' с замечаниями к Excel?\n\n'+warningCounts.join('\n')+'\n\nСохранить с этими замечаниями':'';
   const question='Повторно проверить Excel и сохранить '+checked.review.reportCount+' '+reportNoun(checked.review.reportCount)+
    (checked.review.catalogEntries>0?' и новые названия из справочника Excel':'')+
    (workspaceState()?.mode==='shared'?' в общую базу':' в личную базу')+
    (parts?' · источник «'+checked.review.source.name+'»':'')+qualityNotice+
    '? Данные будут сохранены целиком или не будут записаны.'+legacyWarning;
   if(await confirmExcel(question,parts)!==true){status('unifiedImportStatus','Сохранение отменено.');
    cancelled=current();partsOther.checked=false;
    showOutcome('cancel','Сохранение отменено','Отчёты не записаны. Результаты проверки сохранены.',[],false);return;}
   if(!current())throw Error('Данные, файл или параметры изменились. Проверьте Excel заново.');
   // The final confirmation applies only to issues in this exact preview.
   const flags={replaceExact:replace,acceptCrossType:crossType,
    acceptQuality:hasWarnings,...(updateRequired?{acceptUpdatedClients:true}:{})};
   status('unifiedImportStatus','Повторная проверка файла Excel перед сохранением…');
   if(parts)$('saveImport').textContent='Сохраняем отчёты…';
   const showProgress=update=>{
    if(!importBusy||!current())return;
    if(update.phase==='before_commit'){
     status('unifiedImportStatus','Завершение записи отчётов…');
    }else{
     status('unifiedImportStatus','Запись в SQLite. Подготовлено отчётов: '+update.reports+' из '+checked.review.reportCount+'.');
    }
   };
   const applyImport=checked.wide?api.nativeWideImportApply:api.nativeLegacyImportApply;
   const sharedExcel=Boolean(target&&(parts||workspaceState().report_parts));
   if(sharedExcel&&typeof (parts?api.nativePartsImportApply:applyImport)!=='function')throw Error('Команда сохранения Excel недоступна.');
   const attemptId=sharedExcel&&api.nativePartsImportOutcome&&window.crypto?.getRandomValues?
    Array.from(window.crypto.getRandomValues(new Uint8Array(16)),b=>b.toString(16).padStart(2,'0')).join(''):null;
   awaitingSharedResult=sharedExcel;
   if(sharedExcel)guardWrite(target,true);
   let result;
   try{
    result=parts?await api.nativePartsImportApply({...(attemptId?{attemptId}:{}),source:checked.source,options:{kind:checked.wide?'wide':'legacy',options:checked.options},sourceId:checked.sourceId,reviewToken:checked.review.reviewToken,workspaceToken:checked.workspace,confirmation:{replacePart:replace,acceptOtherSource:checked.acceptOtherSource,acceptQuality:flags.acceptQuality,...(flags.acceptUpdatedClients?{acceptUpdatedClients:true}:{})},...(legacyChoice?{legacyChoice}:{})},startPersonalImport(parts)):await applyImport(checked.source,checked.options,checked.review.reviewToken,flags,showProgress,...(personalPeriod?[startPersonalImport(true)]:attemptId?[undefined,attemptId]:[]));
    if(sharedExcel&&!matchesSharedImport(result,checked.review))throw Error(unknownImport);
   }catch(failure){
    if(!attemptId)throw failure;
    status('unifiedImportStatus','Сверяем результат этой записи без повторной отправки…');
    const evidence=await api.nativePartsImportOutcome({attemptId,workspaceToken:checked.workspace,reviewToken:checked.review.reviewToken});
    if(evidence?.attemptId!==attemptId||evidence.reviewToken!==checked.review.reviewToken||sharedTarget()!==target)throw failure;
    if(evidence.status==='rejected'&&evidence.receipt===null){
     // Only a recognized native refusal bound to this attempt may clear
     // the guard. Never interpolate an IPC error or an arbitrary reason.
     const hints=new Map([
      ['workspace','[XLSX-BASE] Общая база изменилась или недоступна. Проверьте подключение и обновите данные.'],
      ['snapshot','[XLSX-FILE] Не удалось сверить файл и его проверенную копию. Выберите актуальный файл и проверьте Excel заново.'],
      ['stale','[XLSX-STALE] База, файл или параметры изменились после проверки. Обновите данные и проверьте Excel заново.'],
      ['consent','[XLSX-CONSENT] Не все изменения подтверждены. Проверьте Excel заново и сверьте замену, источники и замечания.'],
      ['review','[XLSX-REVIEW] Не удалось сверить данные отчётов. Проверьте Excel заново. При повторном отказе сообщите код ошибки.'],
      ['prepare','[XLSX-PREPARE] Не удалось подготовить изменения для общей базы. Сообщите код ошибки. Повторная проверка того же файла может не помочь.'],
      ['backup','[XLSX-BACKUP] Не удалось подтвердить резервную копию. Проверьте место и права.'],
      ['publish','[XLSX-PUBLISH] Общая база не приняла изменения. Обновите данные и проверьте доступ.']
     ]);
     const hint=hints.get(evidence.reason);
     if(!hint)throw failure;
     awaitingSharedResult=false;guardWrite(target,false);resetReview();
     status('unifiedImportStatus','Отчёты не записаны. '+hint);
     return;
    }
    if(!['confirmed','refresh'].includes(evidence.status)||!matchesSharedImport(evidence.receipt,checked.review))throw failure;
    result=evidence.receipt;
    if(evidence.status==='refresh'){
     awaitingSharedResult=false;guardWrite(target,false);
     sharedReceipt='Запись подтверждена. Не повторяйте импорт. Не удалось обновить локальную копию. Обновите данные общей базы.';
     resetReview();status('unifiedImportStatus',sharedReceipt);
     return;
    }
   }
   if(sharedExcel)guardWrite(target,false);
    // This commit changed reports only. Keep the verified book and its file
    // signature available if the user previews it again to save a folder rule.
    if(!parts&&sourceFolderContext?.revision===checked.revision&&Number.isSafeInteger(result.revision))
     sourceFolderContext={...sourceFolderContext,revision:result.revision};
    const saved=parts?'Источник «'+result.source.name+'». Изменено дней: '+result.changedCount+'.':'Сохранено отчётов: '+result.reports+' · Строк работ: '+result.rows+' · Ревизия: '+result.revision+'.';
    if(sharedExcel)sharedReceipt=saved;
    awaitingSharedResult=false;
    resetReview();
    try{
     let statusFailed=false;
     if(sharedExcel){
      try{await window.sharedWorkspace?.afterManualImport?.(checked.workspace);}
      catch{statusFailed=true;}
     }
     await UI.refresh();
     status('unifiedImportStatus',saved+(statusFailed?' Не удалось обновить состояние общей базы. Нажмите «Обновить данные».':''));
    }
    catch(error){
     const detail=sharedExcel?'':': '+String(error?.message||error);
     status('unifiedImportStatus',saved+' Не удалось обновить отображение'+detail+'. Нажмите «Обновить данные».');
    }
    if(workspaceState()?.workspace_token===checked.workspace){
     showOutcome('saved','Отчёты сохранены',saved,[button('Открыть список отчётов',()=>openUploadView('list')),selectAnother()]);
    }
    const range=checked.review.periodRange;
    if(range&&validDate(range.from)&&validDate(range.to)){
     if(range.kind==='day')$('importPreview').append(button('Открыть загруженный период',()=>{
      window.referenceFilters.openImportedPeriod(range);window.referenceDesktop.navigate('s1');
     }));
     else $('importPreview').append(button('Открыть список отчётов',()=>openUploadView('list')));
    }
  }catch(error){
   if(sharedReceipt){
    status('unifiedImportStatus',sharedReceipt+' Не удалось обновить отображение. Нажмите «Обновить данные».');
    return;
   }
   if(awaitingSharedResult){
    unresolvedImports.add(target);
    resetReview();
    if(sharedTarget()===target){
     status('unifiedImportStatus',unknownImport);
     if(uploadMode==='import')goToControl(importWarning);
    }
    return;
   }
   resetReview();status('unifiedImportStatus',personalImportCancelled(error)?
   'Сохранение отменено. Отчёты не изменены. Проверьте Excel заново.':
   'Не сохранено: '+String(error?.message||error)+'. Проверьте Excel заново.');}
  finally{
   finishPersonalImport();importBusy=false;importLock();
   if(cancelled&&review&&uploadMode==='import')goToControl(reviewHeading);
  }
 });
 $('saveDailyFolderRule').addEventListener('click',async()=>{
  if(importBusy||!review||!options||!sourcePath||personalPeriodReview()||$('saveDailyFolderRule').hidden)return;importBusy=true;importLock();
  try{if(Object.keys(options.sequential_periods||{}).length)throw Error('Последовательные дневные колонки требуют ручной проверки перед импортом.');
   if(!sourceFolderContext)throw Error('Выбранный файл должен находиться в подключённой папке Excel.');
   const {name,revision,folder,nativeSignature}=sourceFolderContext;
   if(review.source){
    if(!workspaceState()?.parts_folder_available||$('importFormat').value!=='daily-wide'||selectedSource()!==review.source.id)
     throw Error('Проверьте настройки источника заново.');
    const checked=review,context=sourceFolderContext,token=workspaceState().workspace_token;
    const isCurrent=()=>review===checked&&sourceFolderContext===context&&reviewContext?.workspace===token&&
     reviewContext.rev===UI.revision&&workspaceReady()&&workspaceState()?.workspace_token===token&&
     selectedSource()===checked.source.id&&(!reviewContext.target||reviewContext.head===workspaceState()?.generation);
    if(!isCurrent())throw Error('Проверьте файл и источник заново.');
    const saved=await window.nativeFolderAutoImport.rememberPartsFile({
     source:sourcePath,options,review,context,token,rememberHint:!rememberLine.hidden&&rememberHint.checked,isCurrent
    });
    if(saved&&isCurrent()){
     rememberHint.checked=false;
     const message=saved==='remembered'?'Подсказка сохранена на этом компьютере. ':
      saved==='unavailable'?'Не удалось сохранить подсказку на этом компьютере. ':'';
     status('unifiedImportStatus',message+'Правило действует до закрытия программы. Сохраните проверенный файл и включите автоимпорт в разделе «Из папки».');
    }
    return;
   }
   const rule={type:options.kind,format:options.kind==='day'&&!options.start?'daily-wide':'period-pairs',start:options.start||'',sheet:'',...(options.year?{year:options.year}:{}),...(options.sheets?.length?{sheets:options.sheets}:{} )};
   if(Object.keys(options.mappings||{}).length){rule.mappings=Object.create(null);for(const [name,m]of Object.entries(options.mappings)){rule.mappings[name]={workCol:m.work_col-1,headerRow:m.header_row-1,firstDayCol:m.first_day_col-1,...(m.total_count_col!==null?{totalCountCol:m.total_count_col-1}:{}),...(m.total_amount_col!==null?{totalAmountCol:m.total_amount_col-1}:{})};}}
   const savedRevision=await api.nativeSetRuleChecked(name,rule,revision,folder,nativeSignature);
   if(Number.isSafeInteger(savedRevision))sourceFolderContext={...sourceFolderContext,revision:savedRevision,rule};
    try{await window.unifiedReports.refreshFolder?.();await UI.refresh();status('unifiedImportStatus','Правило файла сохранено. Автоимпорт включается отдельно на текущий сеанс.');}
    catch(error){status('unifiedImportStatus','Правило файла сохранено в SQLite, но не удалось обновить отображение: '+String(error.message||error)+'. Нажмите «Обновить данные».');}
  }catch(error){status('unifiedImportStatus','Правило не сохранено: '+String(error.message||error));}finally{importBusy=false;importLock();}
 });
 function buildUploadLayout(){
  const panel=uploadPanels.import;
  if(!panel)return;
  const heading=panel.querySelector('h2'),intro=panel.querySelector('p');
  heading.textContent='Загрузка отчётов';
  heading.id='uploadHeading';
  intro.textContent='Выберите книгу Excel, проверьте периоды и сохраните отчёты в активную базу.';
  const layout=el('div',undefined,'upload-layout'),source=el('section'),parameters=el('section'),result=el('section'),examples=el('section');
  source.id='uploadEntryCard';parameters.id='uploadParameterCard';result.id='uploadReviewCard';
  examples.id='uploadStructureExamples';
  const sourceHeading=el('h3','Выберите книгу Excel');
  source.append(sourceHeading,el('p','После выбора укажите период, структуру и лист.','upload-source-intro'));
  parameters.append(el('h3','Настройте чтение Excel'));
  result.append(reviewHeading);
  const fileField=$('excelFile').closest('.import-file-field'),fileGrid=fileField.parentElement;
  const folder=$('desktopSource'),hint=el('p',undefined,'muted small');
  const filePicker=el('div',undefined,'import-grid upload-file-picker');filePicker.id='uploadFilePicker';filePicker.append(fileField);
  const modes=el('div',undefined,'actions upload-sources');
  modes.setAttribute('role','group');modes.setAttribute('aria-label','Способ загрузки Excel');
  const one=button('Один файл',()=>showSource(false)),many=button('Из папки',()=>showSource(true));
  one.id='uploadSourceFile';many.id='uploadSourceFolder';modes.append(one,many);
  function showSource(fromFolder){
   filePicker.hidden=fromFolder;
   if(folder)folder.hidden=!fromFolder;
   const metrics=$('additionalMetrics');
   if(metrics)(fromFolder&&folder?source:$('importAdvanced')).append(metrics);
   one.setAttribute('aria-pressed',String(!fromFolder));many.setAttribute('aria-pressed',String(fromFolder));
   sourceHeading.textContent=fromFolder?'Папка с отчётами Excel':'Выберите книгу Excel';
   hint.textContent='Формат файла .xlsx.';
   examples.hidden=Boolean(sourcePath||fromFolder);
  }
  if(folder)source.append(modes);
  const fileActions=el('div',undefined,'upload-file-actions'),fileInfo=el('div');
  fileInfo.append(hint);
  if(workspacePanel){
   const status=$('sharedWorkspaceMode');
   const shortcut=$('sharedWorkspaceShortcut');
   shortcut.replaceChildren(document.createTextNode('Сохранение: '),status);
   workspacePanel.replaceChildren(shortcut);
   fileInfo.append(workspacePanel);
  }
  fileActions.append(fileInfo,filePicker);source.append(fileActions);
  if(folder)source.append(folder);
  showSource(false);
  const book=el('p',undefined,'upload-selected-book');book.id='uploadSelectedBook';book.hidden=true;source.append(book,importStatus,cancelPersonalImport);
  const exampleGrid=el('div',undefined,'upload-layout-cards');
  for(const [,title,rows] of layoutExamples){
   const card=el('div',undefined,'upload-structure-example');card.append(el('strong',title),layoutDiagram(rows));exampleGrid.append(card);
  }
  examples.append(el('h3','Примеры структуры Excel'),exampleGrid);
  const inspect=$('inspectFile'),save=$('saveImport'),actions=inspect.parentElement;
  inspect.setAttribute('aria-describedby','inspectFileHint');
  fileGrid.append($('dailyYear').parentElement);
  parameters.append(layoutCards,layoutHint,partsField,fileGrid,$('importDateEvidence'),$('dailyWideOptions'),$('ordinaryImportHint'),$('importAdvanced'),inspectHint,inspect);
  const confirmArea=el('div',undefined,'upload-confirmation'),note=el('p',undefined,'muted');
  confirmArea.id='uploadConfirmation';note.id='uploadConfirmationNote';
  const confirmHeading=el('h3','Сохранение отчётов');confirmHeading.id='uploadSaveHeading';confirmHeading.tabIndex=-1;
  const back=button('Изменить параметры импорта',()=>goToControl(layoutCards.children[0]));
  const confirmActions=el('div',undefined,'upload-review-actions');
  confirmActions.append(back,save);
  const replace=$('replaceExisting'),replaceLabel=replace.parentElement;
  const replaceText=el('span','Заменить уже сохранённый отчёт за совпадающий период');replaceText.id='f32ReplaceLabel';
  replaceLabel.replaceChildren(replace,replaceText);
  confirmArea.append(confirmHeading,note,replaceLabel,partsOtherField,periodOverlapField,confirmActions);
  result.append($('importPreview'),confirmArea);
  actions.remove();layout.append(stepLabel,importWarning,outcome,source,examples,parameters,result);
  intro.after(layout);intro.hidden=true;updateImportStep();
 }
 function folderControls(){
  if(!api.list||!api.chooseFolder)return;
  const panel=el('section');panel.id='desktopSource';panel.setAttribute('aria-labelledby','sourceFolderHeading');
  const heading=el('h4','Загрузка отчётов из папки');heading.id='sourceFolderHeading';
  const toolbar=el('div',undefined,'folder-source-toolbar');toolbar.append(heading);panel.append(toolbar);
  window.unifiedReports.openSource=async path=>{await openUploadView('import');await chooseSource(null,path);if(sourcePath===path){const next=$('inspectFile').disabled?layoutCards.children[0]:$('inspectFile');next.focus?.();}};
  const hint=el('section');hint.id='folderHint';hint.hidden=true;
  const detail=el('p');detail.id='folderHintText';
  const forget=el('button','Забыть настройки','button secondary');forget.type='button';forget.id='forgetFolderHint';
  hint.append(el('strong','Подсказка с этого компьютера'),detail,
   el('p','Сверьте базу, выберите папку и файл вручную. Заново проверьте источник, листы и столбцы, задайте правило на сеанс и отдельно включите автоимпорт.'),forget);
  panel.append(hint);
  function text(tag,id,value){const node=el(tag,value);node.id=id;panel.append(node);return node;}
  const label=el('label',undefined,'checkline'),toggle=el('input',undefined,'desktop-switch');toggle.id='sourceAutoImport';toggle.type='checkbox';toggle.setAttribute('role','switch');toggle.setAttribute('aria-describedby','sourceAutoStatus');label.append(toggle,el('span','Автоматически добавлять новые проверенные отчёты в этом сеансе'));
  const autoStatus=text('p','sourceAutoStatus','Автоимпорт включается на текущий сеанс. Для файла нужно сохранённое правило. Замены, пересечения периодов и замечания требуют ручной проверки.');
  const lastSync=text('p','sourceFolderLastSync','');lastSync.hidden=true;
  const actions=el('div',undefined,'actions');for(const [id,title] of [['sourceFolderChoose','Выбрать папку Excel'],['sourceFolderRefresh','Обновить список']]){const b=button(title,()=>{});b.id=id;actions.append(b);}toolbar.append(actions);
  for(const [id,value] of [['sourceFolderLocation','Папка не выбрана.'],['sourceFolderCount',''],['sourceFolderStatus','']])text('p',id,value);
  const editor=el('details');editor.id='sourceRuleEditor';editor.append(el('summary','Правило выбранного файла'));const selectedFile=el('p','Выберите файл для настройки правила.');selectedFile.id='sourceRuleFile';editor.append(selectedFile);const fields=el('div',undefined,'import-grid');
  for(const [id,title,options] of [['sourceRuleType','Период отчёта',[['day','День'],['week','Неделя'],['month','Месяц']]],['sourceRuleFormat','Показатели в Excel',[['legacy','Свои для каждого периода'],['auto','Определить по заголовкам'],['period-pairs','Единый список показателей']]]]){const label=el('label',title),s=el('select');s.id=id;for(const [v,t]of options){const o=el('option',t);o.value=v;s.append(o);}label.append(s);fields.append(label);}
  for(const [id,title,type] of [['sourceRuleStart','Первая дата','date'],['sourceRuleSheet','Лист Excel','text'],['sourceRuleYear','Год в заголовках','number']]){const label=el('label',title),input=el('input');input.id=id;input.type=type;label.append(input);fields.append(label);}editor.append(fields);
  const save=button('Сохранить правило',()=>{});save.id='sourceRuleSave';const ruleStatus=el('p');ruleStatus.id='sourceRuleStatus';editor.append(save,ruleStatus);
  const wrap=el('div',undefined,'table-scroll'),table=el('table'),head=el('thead'),tr=el('tr');for(const title of ['Файл','Размер','Состояние импорта','Действие'])tr.append(el('th',title));head.append(tr);table.append(head);const rows=el('tbody');rows.id='sourceFolderRows';table.append(rows);wrap.append(table);panel.append(wrap);
  const automatic=el('div',undefined,'folder-auto-import');
  automatic.append(label,autoStatus,lastSync);
  panel.append(automatic,editor);
  const importFields=$('excelFile').closest?.('.import-grid');
  if(importFields)importFields.after(panel);else (uploadPanels.import||$('upload')).append(panel);
  // Reuse the audited session/lease and checked-rule controllers after their
  // canonical controls exist. No alternate workspace or browser importer.
  const auto=document.createElement('script');auto.src='native-folder-auto-import.js';auto.onerror=()=>UI.notice('Не удалось загрузить управление автоимпортом. Перезапустите приложение.',true);auto.onload=()=>{const folder=document.createElement('script');folder.src='native-folder-status.js';folder.onerror=()=>UI.notice('Не удалось загрузить список файлов Excel. Перезапустите приложение.',true);document.head.append(folder);};document.head.append(auto);
 }
 UI.onSnapshot(snapshot=>{
  cancelSearch();composing=false;invalidateCalendar();requests.clear();
  renderedQuality=renderedList=null;clearQualityResults();
  closeReportRows(false);
  closeIssueDetail();
  selectedReportIds.clear();reportSummary=null;deletionPeriod=null;syncDeletionActions();
  const databaseVisible=$('refNative')?.dataset.panel==='databases';
  if(databaseVisible&&databaseDeleteScope)updateDatabaseDeleteScope();
  const folder=activeWorkspace();showPartSources();
  if(folder!==workspaceFolder){
   workspaceFolder=folder;sourceWasChecked=false;++sourceTicket;sourcePath=null;sourceFolderContext=null;sheets=[];wideSheetRows=[];
   clearSourceOverrides();$('sheetSelect').replaceChildren();$('dailySheetChoices').replaceChildren();status('excelFileStatus','Выбрать файл Excel…');importLock();updateSelectedBook();
  }
  ++generation;++reportTicket;++qualityTicket;unlinkReport();periodKey=null;savedQualityPeriods.clear();syncQualityPeriods();if(!snapshot){window.sqlRowScroll?.reset($('reports'));window.sqlRowScroll?.reset($('qualityTable'));qualityActions.replaceChildren();reportPageStatus.textContent='Данные обновляются';resetReview();status('unifiedImportStatus',sourceWasChecked?'Обновление данных. Проверьте Excel заново.':'');$('reports').replaceChildren();$('qualityTable').replaceChildren();$('qualityPrev').disabled=$('qualityNext').disabled=true;return;}reportIndex=0;qualityOffset=0;resetReview();status('unifiedImportStatus',sourceWasChecked?'Данные обновлены. Перед импортом выполните новую проверку.':'');
  const selected=$('qualityOrg').value;$('qualityOrg').replaceChildren();for(const [value,label]of [['all','Все подразделения'],...(snapshot.org_names||[]).map(v=>[v,v])]){const o=el('option',label);o.value=value;$('qualityOrg').append(o);}$('qualityOrg').value=(snapshot.org_names||[]).includes(selected)?selected:'all';
  if(reportsVisible())void refreshUpload();
 });
 async function refreshUpload(reuse=false){
  if(uploadMode==='calendar')return loadCalendar(reuse);
  if(uploadMode==='list'&&reportListActive())return loadReports(reportIndex,undefined,reuse);
  if(uploadMode==='quality')return loadQuality(reuse);
 }
 UI.onView('upload',async()=>{
  // Explicit links queue their destination immediately after opening the panel.
  // Let them win before restoring a previous tab and making any reads.
  const before=navigation;await Promise.resolve();
  if(before===navigation&&reportsVisible())return openUploadView(uploadMode,true);
 });
 if(databaseDeleteScope)UI.onView('databases',updateDatabaseDeleteScope);
 importLock();formatChanged();folderControls();buildUploadLayout();status('unifiedImportStatus','');void openUploadView('import');
 window.unifiedReports.refresh=refreshUpload;window.unifiedReports.openView=openUploadView;
 window.unifiedReports.openList=opener=>openDestination('list',opener);
 window.unifiedReports.openImport=opener=>openDestination('import',opener);
 window.unifiedReports.refreshCalendarScope=scope=>{
  const previous=calendarContext();
  calendarScope=scope;
  if(previous!==calendarContext())invalidateCalendar();
  if(uploadMode==='calendar'&&reportsVisible())void loadCalendar(true);
 };
 window.unifiedReports.closeReportRows=closeReportRows;
}
window.unifiedReports={init};
})();
