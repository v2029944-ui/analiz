/* Original groups and settings controls; all report history stays in SQLite. */
(function(){
'use strict';
let initialized=false;
function init(showConfirmation){
 if(initialized)return;initialized=true;
 const U=window.unifiedUI,{api,$,el}=U,LIMIT=50;
 const {workLabel:displayWork}=window.analysisSummary;
 const searchDelay=180;
 let revision=null,busy=false,active=false,editing=null,selected=new Set(),editTicket=0,workMode='edit';
 const controls=new Set(),pages=new Set();
 let organizationDirty=false;
 const valid=r=>Number.isSafeInteger(r)&&r===revision&&r===U.revision;
 async function confirmAction(expected,message,prompt){const generation=U.generation,token=window.sharedWorkspace?.state?.workspace_token;
  const accepted=prompt&&$('groupExchange')?await groupMessage(prompt):await window.confirm(message);if(!valid(expected)||generation!==U.generation||token!==window.sharedWorkspace?.state?.workspace_token)throw Error('База изменилась. Повторите действие.');return accepted===true;}
 async function groupMessage({title,description,filename,primary,danger=false,result=false,recovery}){
  const dialog=el('dialog',null,'group-message'),heading=el('h2',title),actions=el('div',null,'actions');
  dialog.dataset.kind=result?'result':filename?'file':'confirm';
  heading.id='groupMessageHeading';dialog.setAttribute('aria-labelledby',heading.id);dialog.append(heading);
  if(filename){
   const label=el('label','Файл'),field=el('input');field.readOnly=true;field.value=filename;
   label.append(field);dialog.append(label);
  }
  dialog.append(el('p',description));
  let recoveryChoice;
  if(recovery){
   const label=el('label',null,'checkline');
   recoveryChoice=el('input');recoveryChoice.type='checkbox';recoveryChoice.checked=recovery.enabled;
   label.append(recoveryChoice,el('span','Сохранить резервную копию текущих групп'));
   dialog.append(label);
  }
  dialog.append(actions);
  const cancel=el('button','Отмена','button secondary'),accept=el('button',primary,'button '+(danger?'danger-button':'primary'));
  cancel.type=accept.type='button';if(!result)actions.append(cancel);actions.append(accept);
  const accepted=await showConfirmation({dialog,host:$('refNative'),initialFocus:result?accept:cancel,
   choices:result?[[accept,true]]:[[cancel,false],[accept,true]],dismissed:false,opener:document.activeElement});
  if(accepted&&recoveryChoice)recovery.enabled=recoveryChoice.checked;
  return accepted;
 }
 function requestGroupName(anchor,group,create=false){
  const dialog=el('dialog'),form=el('form'),heading=el('h2',create?'Создать подгруппу в «'+group.name+'»':'Переименовать группу');
  dialog.id='groupRenameDialog';heading.id='groupRenameTitle';dialog.setAttribute('aria-labelledby',heading.id);
  const label=el('label',create?'Название подгруппы':'Новое название группы'),input=el('input');
  input.id='groupRenameName';input.type='text';input.required=true;input.value=create?'':group.name;label.append(input);
  const actions=el('div',null,'actions'),cancel=el('button','Отмена','button secondary'),save=el('button','Сохранить','button primary');
  cancel.id='groupRenameCancel';cancel.type='button';save.id='groupRenameSubmit';save.type='submit';
  actions.append(cancel,save);form.append(heading,label,actions);dialog.append(form);
  const host=anchor.closest('dialog[open]')||anchor.closest('#refNative')||document.body;
  return new Promise(resolve=>{
   let answer=null;
   form.addEventListener('submit',event=>{event.preventDefault();const name=input.value.trim();if(!name){input.focus();return;}answer=name;dialog.close();});
   cancel.addEventListener('click',()=>dialog.close());
   dialog.addEventListener('cancel',event=>{event.preventDefault();dialog.close();});
   dialog.addEventListener('close',()=>{dialog.remove();resolve(answer);},{once:true});
   host.append(dialog);dialog.showModal();input.focus();input.select();
  });
 }
 function fail(error){
  const message=window.analizUserError?window.analizUserError(error):(error?.message||String(error));
  if(editorDialog?.open){editorError.hidden=false;editorError.textContent=message;}
  else U.notice(message,true);
 }
 function button(text,run){const n=el('button',text,'button secondary');n.type='button';n.addEventListener('click',run);controls.add(n);return n;}
 function lock(){for(const n of controls){if(n.isConnected===false){controls.delete(n);continue;}n.disabled=busy||revision===null||n.dataset.needsSelection==='true';}for(const p of pages){p.prev.disabled=busy||revision===null||p.loading||!p.offset;p.next.disabled=busy||revision===null||p.loading||p.offset+LIMIT>=p.total;}updateRemovalControls();$('saveOrganizations').disabled=busy||revision===null||!organizationDirty;}
 function bind(id,run,event='click'){const n=$(id);if(!n)return;controls.add(n);n.addEventListener(event,run);}
 function guard(run){return async()=>{if(busy||!valid(revision))return;busy=true;lock();try{await run(revision);}catch(e){fail(e);}finally{busy=false;lock();}};}
 async function mutate(expected,run,message){
  if(!valid(expected))throw Error('База изменилась. Обновите данные.');
  const result=await run(),completed=typeof message==='function'?message(result):message;
  resetEditor(false);revision=null;for(const p of pages)clear(p);
  try{await U.refresh();}catch(e){U.notice(completed+' Не удалось обновить рабочую область. '+(e?.message||String(e)),true);return result;}
  U.notice(completed+((result?.cleanup_warning||result?.cleanup_error)?' Не удалось удалить временные данные редактора.':''));
  return result;
 }
 function pager(root,prefix){const bar=el('div',null,'change-pagination'),prev=button('← Предыдущая',()=>load(p,p.offset-LIMIT)),label=el('span','','muted small'),next=button('Следующая →',()=>load(p,p.offset+LIMIT));bar.append(prev,label,next);window.sqlRowScroll?.retire(prev,next);root.append(bar);const p={prefix,root:null,prev,next,label,offset:0,total:0,ticket:0,loading:false,query:()=>'',kind:'works',group:()=>null,render:()=>{}};pages.add(p);return p;}
 function existingPager(prefix,root){const p={prefix,root,prev:$(prefix+'Prev'),next:$(prefix+'Next'),label:$(prefix+'Page'),offset:0,total:0,ticket:0,loading:false,query:()=>'',kind:'works',group:()=>null,render:()=>{}};window.sqlRowScroll?.retire(p.prev,p.next);p.prev.addEventListener('click',()=>load(p,p.offset-LIMIT));p.next.addEventListener('click',()=>load(p,p.offset+LIMIT));pages.add(p);return p;}
 const auditError=$('groupAuditError');
 function holdAuditResults(p,pending){
  p.root.inert=pending;
  p.root.setAttribute('aria-busy',String(pending));
 }
 function cancelPageSearch(p){
  if(p.searchTimer===undefined)return;
  clearTimeout(p.searchTimer);
  p.searchTimer=undefined;
 }
 function clear(p,retainAudit=false){
  cancelPageSearch(p);
  if(p.prefix==='groupAudit'){
   holdAuditResults(p,retainAudit);
   if(auditError)auditError.hidden=true;
   if(!retainAudit){$('groupAuditCoverage').replaceChildren();auditRendered=null;}
   p.selectAll=null;
  }
  p.actions?.replaceChildren();++p.ticket;p.loading=false;p.loaded=false;
  if(!retainAudit){window.sqlRowScroll?.reset(p.root);p.root?.replaceChildren();}
  p.total=0;p.label.textContent='';lock();
 }
 function markPageLoading(p){
  p.loading=true;
  p.loaded=false;
  p.label.textContent=p.prefix==='groupAudit'?'':'Загрузка…';
  if(p===groups)found.textContent='Загрузка групп…';
  if(p.prefix==='catalog')$('catalogStatus').textContent='Загрузка справочника…';
  lock();
 }
 function searchPage(p,visible){
  p.offset=0;
  if(!p.query().trim()&&visible())return load(p);
  const expected=revision,token=window.sharedWorkspace?.state?.workspace_token;
  // Invalidate the current results and their actions as soon as the query changes.
  clear(p);
  if(!valid(expected)||!visible())return;
  markPageLoading(p);
  p.searchTimer=setTimeout(()=>{
   p.searchTimer=undefined;
   if(valid(expected)&&token===window.sharedWorkspace?.state?.workspace_token&&visible()){
    void load(p);
   }else{
    clear(p);
   }
  },searchDelay);
 }
 function load(p,offset=0){
  return p.prefix==='groupAudit'?loadAudit(offset):readPage(p,offset);
 }
 async function readPage(p,offset){
  cancelPageSearch(p);
  if(p.ready&&!p.ready()){clear(p);$('groupAuditCoverage').textContent=auditEmptyPeriod;return;}
  const expected=revision;
  if(!valid(expected))return;
  const ticket=++p.ticket;
  p.actions?.replaceChildren();
  const isAudit=p.prefix==='groupAudit',key=isAudit?auditKey():null;
  const retain=isAudit&&canRetainAudit();
  const activeFilter=retain&&document.activeElement?.dataset?.auditFilter;
  const current=()=>ticket===p.ticket&&valid(expected)&&(!isAudit||key===auditKey());
  let waiting;
  if(isAudit){
   if(auditError)auditError.hidden=true;
   holdAuditResults(p,retain);
   if(!retain){
    $('groupAuditCoverage').replaceChildren();
    waiting=setTimeout(()=>{if(current())p.label.textContent='Загрузка…';},220);
   }
  }
  p.offset=Math.max(0,offset);if(!retain)p.root.replaceChildren();markPageLoading(p);try{
  const result=p.fetch?await p.fetch(expected,p.offset):await api.unifiedManagementPage(expected,p.kind,p.query(),p.group(),p.offset,LIMIT);
  if(!current())return;
  if(!result||!Array.isArray(result.rows)||result.rows.length>LIMIT||!Number.isSafeInteger(result.total)||result.total<0)throw Error('Получена некорректная страница.');
  if(p.prefix==='catalog'&&p.offset>0&&p.offset>=result.total)return load(p,Math.floor(Math.max(0,result.total-1)/LIMIT)*LIMIT);
  if(retain)p.root.replaceChildren();
  p.total=result.total;p.render(result,expected);p.label.textContent='';
  const label={unifiedGroup:'Группы работ',work:'Работы',catalog:'Справочник',groupAudit:'Проверка групп'}[p.prefix];
  p.root.dataset.sqlScrollHost=p.prefix==='groupAudit'?'groupAuditResults':p.root.id||p.prefix;
  window.sqlRowScroll.attach(p.root,{index:Math.floor(p.offset/LIMIT),size:LIMIT,count:result.rows.length,total:p.total,label,controlsOnly:true,edgeLinks:p.prefix==='catalog',footer:p.label.parentNode,go:i=>{
   if(!current()||busy)return false;
   return load(p,i*LIMIT);
  }});
  p.loaded=true;
 }catch(e){if(current()){
  window.sqlRowScroll?.reset(p.root);p.root.replaceChildren();p.total=0;
  if(isAudit){auditRendered=null;p.selectAll=null;$('groupAuditCoverage').replaceChildren();}
  if(p.prefix==='groupAudit'&&auditError){
   p.label.textContent='';
   const reason=auditError.querySelector('[role="alert"]');
   reason.textContent=window.analizUserError?.(e)||e?.message||String(e);
   auditError.hidden=false;
  }else{
   p.label.textContent='Не удалось загрузить данные.';
   if(p===groups)found.textContent='Не удалось загрузить группы.';
   if(p.prefix==='catalog')$('catalogStatus').textContent='Справочник недоступен.';
   fail(e);
  }
 }}finally{
  if(isAudit)clearTimeout(waiting);
  if(ticket===p.ticket){
   p.loading=false;lock();
   if(isAudit){
    holdAuditResults(p,false);
    if(activeFilter&&document.activeElement===document.body&&current()&&auditVisible())
     p.root.querySelector('[data-audit-filter="'+activeFilter+'"]')?.focus({preventScroll:true});
   }
  }
 }}
 const groupPagination=el('div',null,'group-list-pagination');$('groupList').parentNode.insertBefore(groupPagination,$('groupList').nextSibling);
 const groups=pager(groupPagination,'unifiedGroup');groups.root=$('groupList');groups.kind='groups';groups.query=()=>$('groupSearch').value;
 groups.fetch=(expected,offset,query=groups.query())=>api.unifiedManagementPage(expected,U.snapshot?.work_group_hierarchy?'group_tree':'groups',query,null,offset,LIMIT);
 const maxGroupWorks=15_000,groupWorksLimit=maxGroupWorks.toLocaleString('ru-RU');
 const markedGroups=new Set(),maxGroupSelection=10000;
 let selectingGroups=false;
 const removalBar=el('div',null,'actions group-removal');
 const removalHeading=el('h3','Массовое удаление групп'),removalScope=el('p');
 const selectionStatus=el('span','','muted small');
 selectionStatus.setAttribute('role','status');
 const selectionMode=button('Выбрать группы для удаления',()=>{
  selectingGroups=!selectingGroups;markedGroups.clear();updateRemovalControls();
 });
 const selectVisible=button('Выбрать на странице',()=>{
  if(busy||groups.loading||!selectingGroups)return;
  addMarkedGroups(groupsOnPage());
 });
 const selectFound=button('Выбрать все найденные',guard(async expected=>{
  if(groups.loading||!selectingGroups)return;
  const query=groups.query(),token=window.sharedWorkspace?.state?.workspace_token;
  const allTree=Boolean(U.snapshot?.work_group_hierarchy&&!query.trim());
  const expectedTotal=matchingGroupCount();
  const handles=[];
  for(let offset=0;offset<expectedTotal;){
   const page=allTree?await api.unifiedManagementPage(expected,'groups','',null,offset,LIMIT):await groups.fetch(expected,offset,query);
   if(!valid(expected)||token!==window.sharedWorkspace?.state?.workspace_token||groups.query()!==query)
    throw Error('База или условия поиска изменились. Повторите выбор.');
   if(!validManagementPage(page,offset)||page.total!==expectedTotal)throw Error('Список групп изменился. Повторите выбор.');
   handles.push(...page.rows.map(row=>row.handle));offset+=page.rows.length;
  }
  addMarkedGroups(handles);
 }));
 const unmark=button('Снять выделение',()=>{markedGroups.clear();updateRemovalControls();});
 const removeSelected=button('Удалить выбранные',guard(expected=>removeGroups(expected,[...markedGroups])));
 const clearGroups=button('Удалить все группы…',guard(expected=>removeGroups(expected,null)));
 removeSelected.className=clearGroups.className='button danger-button';
 removalBar.append(removalHeading,removalScope,selectionMode,selectVisible,selectFound,unmark,removeSelected,clearGroups,selectionStatus);
 groups.root.parentNode.append(removalBar);
 function addMarkedGroups(handles){
  const next=new Set([...markedGroups,...handles]);
  if(next.size>maxGroupSelection){fail(Error('Выберите не более 10 000 групп.'));return;}
  for(const handle of handles)markedGroups.add(handle);
  updateRemovalControls();
 }
 function groupsOnPage(){
  return [...groups.root.querySelectorAll('input')].filter(check=>{
   if(!check.dataset.groupHandle)return false;
   // A row is present even when its own details are closed, while its
   // descendants are visible only through open ancestor groups.
   let parent=check.closest('details')?.parentNode?.closest('details');
   while(parent){if(!parent.open)return false;parent=parent.parentNode?.closest('details');}
   return true;
  }).map(check=>check.dataset.groupHandle);
 }
 function matchingGroupCount(){
  const total=U.snapshot?.groups;
  return U.snapshot?.work_group_hierarchy&&!groups.query().trim()&&Number.isSafeInteger(total)?total:groups.total;
 }
 function updateRemovalControls(){
  const db=window.sharedWorkspace?.state;
  const scope=db?.available?(db.mode==='shared'?'Общая база':'Личная база'):'Активная база';
  const total=U.snapshot?.groups;
  removalScope.textContent=scope+(Number.isSafeInteger(total)?' · Групп: '+total:'')+'. Отчёты, справочник услуг и исходные файлы сохранятся.';
  selectionMode.setAttribute('aria-pressed',String(selectingGroups));
  selectionMode.textContent=selectingGroups?'Завершить выбор':'Выбрать группы для удаления';
  selectionStatus.hidden=!selectingGroups;
  selectionStatus.textContent=markedGroups.size?'Выбрано групп: '+markedGroups.size:'Выберите хотя бы одну группу.';
  for(const control of [selectVisible,selectFound,unmark,removeSelected])control.hidden=!selectingGroups;
  selectVisible.disabled=busy||revision===null||groups.loading||!groupsOnPage().length;
  const matching=matchingGroupCount(),allTree=U.snapshot?.work_group_hierarchy&&!groups.query().trim();
  selectFound.disabled=busy||revision===null||groups.loading||!matching||matching>maxGroupSelection;
  selectFound.textContent=(allTree?'Выбрать все группы':'Выбрать все найденные')+' ('+matching+')';
  unmark.disabled=removeSelected.disabled=busy||revision===null||!markedGroups.size;
  for(const check of groups.root.querySelectorAll('input')){
   check.parentNode.hidden=!selectingGroups;
   check.checked=markedGroups.has(check.dataset.groupHandle);
   check.disabled=busy||revision===null;
  }
 }
 const sharedGenerationArgs=workspace=>workspace?.report_parts?[workspace.generation]:[];
 async function removeGroups(expected,handles){
  if(handles&&!handles.length)return;
  const workspace=window.sharedWorkspace?.state;
  const current=()=>valid(expected)&&workspace?.workspace_token===window.sharedWorkspace?.state?.workspace_token&&
   (!workspace?.report_parts||workspace.generation===window.sharedWorkspace?.state?.generation);
  if(!workspace?.available||workspace.pending||!workspace.workspace_token)throw Error('Активная база недоступна.');
  const page=await api.unifiedManagementPage(expected,'groups','',null,0,1);
  const total=U.snapshot?.groups;
  if(!current()||!validManagementPage(page,0)||(Number.isSafeInteger(total)&&total!==page.total))
   throw Error('Не удалось проверить активную базу и список групп.');
  const count=handles?.length??page.total;
  if(!count){U.notice('В активной базе нет групп.');return;}
  const all=count===page.total;
  const location=workspace.mode==='shared'?'Общая база · '+workspace.folder+'\nИзменение увидят все её пользователи.':'Личная база';
  const treeNote=U.snapshot?.work_group_hierarchy&&!all
   ? ' Оставшиеся подгруппы перейдут к ближайшей сохранённой группе выше или на верхний уровень.' : '';
  const description=location+'\n'+(all?'Очистить весь список групп? ':'')+'Удаляемых групп: '+count+'.'+treeNote+' В аналитике работы удаляемых групп снова будут видны под исходными названиями. Отчёты, справочник, количества и суммы сохранятся. Продолжить?';
  if(!await confirmAction(expected,description,handles?null:{
   title:'Удалить все группы?',description:location+' · Групп: '+count+'. '+(Number.isSafeInteger(U.snapshot?.memberships)?'Работ в составе: '+U.snapshot.memberships+'. ':'')+'Отчёты, справочник и исходные файлы сохранятся. В аналитике работы снова будут видны под исходными названиями.',
   primary:'Удалить группы',danger:true
  }))return;
  if(!current())throw Error('Активная база изменилась. Повторите действие.');
  await mutate(expected,()=>api.unifiedGroupsDelete(expected,handles,count,null,...sharedGenerationArgs(workspace)),
   all?'Список групп очищен.':'Группы удалены: '+count+'.');
  if(!handles&&$('groupExchange')&&workspace.workspace_token===window.sharedWorkspace?.state?.workspace_token){
   await groupMessage({title:'Группы удалены',description:'Удалено групп: '+count+'.',primary:'Готово',result:true});
  }
 }
 let groupReload;
 function reloadGroups(offset){groupReload=load(groups,offset);return groupReload;}
 const works=existingPager('work',$('worksList')),workSearch=$('workSearch'),workLabel=workSearch.parentNode;
 const workSearchHome=workLabel.parentNode,workListHome=works.root.parentNode,workListNext=works.root.nextSibling;
 const workSearchCaption=el('span','Поиск работ');workLabel.replaceChildren(workSearchCaption,workSearch);
 const editor=$('groupEditor'),auditPanel=$('groupAuditPanel');
 let editorOpener=null;
 editor.hidden=true;
 const exchange=$('groupExchange'),workspace=$('groupWorkspace');
 let editorDialog,editorHeading,editorError,editorRevision=null,restoreAudit=false;
 function openEditor(opener){
  editorOpener=opener;editorRevision=revision;editor.hidden=false;editor.open=true;
  if(editorDialog){
   editorError.hidden=true;editorHeading.textContent=editing?'Изменить состав':'Создать группу';
   $('saveGroup').textContent=editing?'Сохранить состав':'Сохранить группу';
   editorDialog.showModal();
  }
 }
 const auditSearchLabel=$('groupAuditSearch').parentNode,auditSearchHome=auditSearchLabel.parentNode;
 const auditListHome=$('groupAuditResults');
 auditSearchLabel.remove();
 const found=$('groupSearchCount'),coverage=$('groupCoverage'),counts=el('div',null,'group-result-counts');
 found.parentNode.insertBefore(counts,found);
 coverage.className=found.className='muted small';counts.append(found);groups.root.parentNode.insertBefore(coverage,groups.root);
 if(exchange){
  const firstCard=el('div',null,'group-list-card'),intro=$('groupHeading').nextElementSibling;
  intro.textContent='Группы общие для всех подразделений активной базы.';
  workspace.insertBefore(firstCard,intro);
  const search=$('groupSearch'),field=search.parentNode;
  search.placeholder='Введите название группы';counts.append(coverage);
  firstCard.append(intro,$('createGroup').parentNode,field,counts,groups.root,groupPagination);

  const trigger=exchange.querySelector('summary'),menu=el('div',null,'group-exchange-menu');
  trigger.textContent='Ещё действия';
  const commands=exchange.querySelector('.actions'),importLabel=$('importGroups').parentNode;
  importLabel.firstChild.textContent='Заменить группы из файла…';$('exportGroups').textContent='Экспортировать группы…';
  const jump=button('Удалить группы…',()=>{exchange.open=false;clearGroups.focus();});
  const catalogImport=$('catalogFile').parentNode;
  const catalogSection=$('groupCatalog');
  catalogSection.querySelector('summary').append($('catalogStatus'));
  catalogSection.querySelector(':scope > p').textContent='Импорт справочника не меняет суммы и количество в отчётах.';
  auditSearchHome.className+=' audit-search-block';
  auditSearchHome.parentNode.insertBefore($('groupAuditCoverage'),auditSearchHome);
  auditPanel.querySelector(':scope > p').textContent='Названия из отчётов, справочника и групп. Параметры ниже относятся только к проверке выполнений.';
  commands.append(importLabel,$('exportGroups'),catalogImport,jump);
  catalogSection.querySelector('.catalog-toolbar').remove();
  menu.append(el('h3','Ещё действия'),el('p','Группы и обмен файлами','muted small'),commands,exchange.querySelector('p'));
  exchange.append(menu);
  exchange.addEventListener('keydown',event=>{
   if(event.key==='Escape'&&exchange.open){event.stopPropagation();exchange.open=false;trigger.focus();}
  });
  document.addEventListener('pointerdown',event=>{if(exchange.open&&!exchange.contains(event.target))exchange.open=false;});

  editorDialog=el('dialog',null,'group-editor-dialog');editorHeading=el('h2');
  editorHeading.id='groupEditorTitle';editorDialog.setAttribute('aria-labelledby',editorHeading.id);
  editorError=el('p',null,'group-editor-error');editorError.hidden=true;editorError.setAttribute('role','alert');
  workspace.append(editorDialog);editorDialog.append(editorHeading,editorError,editor);
  editor.addEventListener('input',()=>{editorError.hidden=true;});
  const cancel=el('button','Отмена','button secondary');cancel.type='button';
  $('saveGroup').parentNode.append(cancel,$('saveGroup'));
  cancel.addEventListener('click',()=>{if(!busy)editorDialog.close();});
  editorDialog.addEventListener('cancel',event=>{if(busy)event.preventDefault();});
  editorDialog.addEventListener('close',()=>{
   editor.open=false;editor.hidden=true;editorRevision=null;resetEditor(false);
   if(restoreAudit){restoreAudit=false;auditPanel.open=true;}
   (editorOpener?.isConnected?editorOpener:$('createGroup')).focus({preventScroll:true});editorOpener=null;
  });
 }
 works.query=()=>workSearch.value;
 function count(){return el('p','Выбрано работ: '+selected.size,'muted small');}
 function showWorkTotals(result){if(Number.isSafeInteger(result?.grouped)&&Number.isSafeInteger(result.total))coverage.textContent='В группах: '+result.grouped+' из '+result.total+' уникальных названий работ';}
 works.render=result=>{works.root.append(count());for(const row of result.rows){const label=el('label',null,'work-row'),check=el('input');check.type='checkbox';check.checked=selected.has(row.name);check.disabled=busy;controls.add(check);check.addEventListener('change',()=>{if(busy)return;if(check.checked)selected.add(row.name);else selected.delete(row.name);works.root.children[0].textContent='Выбрано работ: '+selected.size;});label.append(check,el('span',displayWork(row.name)));works.root.append(label);}if(!workSearch.value.trim())showWorkTotals(result);};
 function resetEditor(reload=true){editTicket++;editing=null;selected=new Set();$('groupName').value='';if(workMode==='edit')workSearch.value='';works.offset=0;if(reload&&active&&workMode==='edit')void load(works);}
 async function editGroup(group,expected,opener,status){
  if(busy||!valid(expected))return;
  const ticket=++editTicket,generation=U.generation;
  const current=()=>ticket===editTicket&&valid(expected)&&generation===U.generation&&opener.isConnected!==false;
  const hadFocus=document.activeElement===opener;
  let opened=false;
  busy=true;lock();status.hidden=false;status.textContent='Загрузка состава группы…';
  try{
   const names=await api.unifiedGroupMemberNames(expected,group.handle);
   if(!current())return;
   if(!Array.isArray(names)||names.length>maxGroupWorks||names.some(name=>typeof name!=='string'))
    throw Error('Не удалось загрузить состав группы (лимит '+groupWorksLimit+' работ).');
   editing=group;selected=new Set(names);restoreAudit=auditPanel.open;
   showWorkMode('edit');openEditor(opener);opened=true;
   $('groupName').value=group.name;workSearch.value='';$('groupName').focus();
  }catch(error){if(current())fail(error);}
  finally{
   status.hidden=true;busy=false;lock();
   if(!opened&&hadFocus&&current()&&!opener.disabled)opener.focus({preventScroll:true});
  }
  if(opened)await load(works);
 }
 function requestGroupSelection(anchor,row,expected,current,movingGroup=false,assigning=false){
  const dialog=el('dialog',null,'group-picker'),heading=el('h2',movingGroup?'Переместить группу':assigning?'Назначить группу':'Перенести работу'),work=el('p',displayWork(row.name),'muted small');
  const label=el('label','Поиск по группам'),search=el('input'),status=el('p','','muted small');
  const choices=el('div',null,'group-picker-choices'),more=el('button','Показать ещё','button secondary');
  const cancel=el('button','Отмена','button secondary');
  const confirmName=assigning?'Назначить группу':!movingGroup&&!assigning?'Перенести':null;
  const confirmMove=confirmName?el('button',confirmName,'button primary'):null;
  const actions=el('div',null,'actions');actions.append(cancel);
  if(confirmMove){confirmMove.type='button';confirmMove.disabled=true;actions.append(confirmMove);}
  dialog.id='groupPickerDialog';heading.id='groupPickerTitle';search.id='groupPickerSearch';choices.id='groupPickerChoices';
  dialog.setAttribute('aria-labelledby',heading.id);status.setAttribute('role','status');search.type='search';
  more.type=cancel.type='button';more.hidden=true;search.placeholder='Введите название группы';label.append(search);
  dialog.append(heading,work,label,el('strong',movingGroup?'Родительская группа':'Группа назначения'),status,choices,more,el('p','Изменение применяется во всех подразделениях.','muted small'),actions);
  const host=anchor.closest('dialog[open]')||anchor.closest('#refNative')||document.body;
  return new Promise(resolve=>{
   let answer,pendingTarget,selectedOption,searchTimer,ticket=0,nextOffset=0;
   confirmMove?.addEventListener('click',()=>{if(current()&&pendingTarget!==undefined)answer=pendingTarget;dialog.close();});
   function choice(handle,name){
    const option=el('button',name,'button secondary');option.type='button';
    if(handle===(row.group||null))option.setAttribute('aria-current','true');
    if(confirmMove)option.setAttribute('aria-pressed','false');
    option.addEventListener('click',()=>{
     if(!confirmMove){if(current())answer=handle;dialog.close();return;}
     if(!current()){dialog.close();return;}
     selectedOption?.setAttribute('aria-pressed','false');selectedOption=option;
     option.setAttribute('aria-pressed','true');pendingTarget=handle;confirmMove.disabled=false;
    if(assigning)work.textContent=displayWork(row.name)+' · Группа назначения: «'+name+'». Изменения затронут только указанный выбор.';
    });
    return option;
   }
   function resetChoices(){
    pendingTarget=undefined;selectedOption=null;if(confirmMove)confirmMove.disabled=true;
   if(assigning)work.textContent=displayWork(row.name);
    choices.replaceChildren();if(!assigning)choices.append(choice(null,movingGroup?'Верхний уровень':'Без группы'));
    more.hidden=true;
   }
   async function loadChoices(offset){
    if(!dialog.open||!current())return;
    const request=++ticket,term=search.value.trim();
    const live=()=>dialog.open&&current()&&request===ticket;
    if(offset===0)resetChoices();
    more.disabled=true;status.textContent='Загрузка групп…';
    try{
     const result=await api.unifiedManagementPage(expected,'groups',term,null,offset,LIMIT);
     if(!live())return;
     if(!validManagementPage(result,offset))throw Error('Получен некорректный список групп.');
     choices.append(...result.rows.filter(group=>!movingGroup||group.handle!==row.handle).map(group=>choice(group.handle,group.name)));
     nextOffset=offset+result.rows.length;more.hidden=nextOffset>=result.total;
     status.textContent=result.total?'Найдено групп: '+result.total:'Группы не найдены.';
    }catch(error){
     if(live())status.textContent='Не удалось загрузить группы. '+(error?.message||String(error));
    }finally{if(live())more.disabled=false;}
   }
   search.addEventListener('input',()=>{
    clearTimeout(searchTimer);
    if(!search.value.trim())return loadChoices(0);
    ++ticket;resetChoices();more.disabled=true;status.textContent='Загрузка групп…';
    searchTimer=setTimeout(()=>void loadChoices(0),searchDelay);
   });more.addEventListener('click',()=>{if(!more.disabled)return loadChoices(nextOffset);});
   cancel.addEventListener('click',()=>dialog.close());
   dialog.addEventListener('keydown',event=>{if(event.key==='Escape'){event.preventDefault();event.stopPropagation();dialog.close();}});
   dialog.addEventListener('cancel',event=>{event.preventDefault();dialog.close();});
   dialog.addEventListener('close',()=>{clearTimeout(searchTimer);++ticket;dialog.remove();resolve(answer);},{once:true});
   host.append(dialog);
   try{dialog.showModal();}catch(error){dialog.remove();throw error;}
   search.focus();void loadChoices(0);
  });
 }
 function validManagementPage(page,offset){
  return Array.isArray(page?.rows)&&page.rows.length<=LIMIT&&Number.isSafeInteger(page.total)&&page.total>=0&&
   (page.rows.length>0||offset>=page.total)&&(!page.rows.length||offset+page.rows.length<=page.total);
 }
 let draggedWork=null;
 function allowWorkDrag(node,row,expected,current=()=>valid(expected)){
  node.draggable=true;
  node.addEventListener('dragstart',event=>{
   if(busy||!current()){event.preventDefault();return;}
   draggedWork={row,revision:expected,generation:U.generation,token:window.sharedWorkspace?.state?.workspace_token,current};
   event.dataTransfer.effectAllowed='move';event.dataTransfer.setData('application/x-analiz-work','1');
  });
  node.addEventListener('dragend',()=>{draggedWork=null;});
 }
 function moveControl(row,expected,sourceGroup,compact=false,rowCurrent=()=>true){
  const pick=button('Переместить',async()=>{
   if(!valid(expected)||!rowCurrent())return;
   let moved=false;
   await guard(async()=>{
    const opened=U.generation,workspace=window.sharedWorkspace?.state?.workspace_token;
    const current=()=>valid(expected)&&rowCurrent()&&opened===U.generation&&workspace===window.sharedWorkspace?.state?.workspace_token&&pick.isConnected!==false;
    const target=await requestGroupSelection(pick,row,expected,current);
    if(target===undefined||target===(row.group||null))return;
    if(!current())throw Error('База изменилась. Повторите действие.');
    await mutate(expected,()=>api.unifiedWorkAssign(expected,row.name,target),'Работа перенесена.');
    moved=true;
   })();
   if(!moved){if(pick.isConnected!==false&&!pick.disabled)pick.focus({preventScroll:true});return;}
   await groupReload;
   const desktop=$('refNative');
   if(!valid(revision)||(desktop&&desktop.dataset.panel!=='groups'))return;
   if(sourceGroup===undefined){workSearch.focus({preventScroll:true});return;}
   const replacement=Array.from(groups.root.querySelectorAll('details')).find(details=>details.dataset.groupId===sourceGroup);
   if(replacement){replacement.open=true;replacement.children[0].focus({preventScroll:true});}
   else $('groupSearch').focus({preventScroll:true});
  });
  pick.className='button secondary group-assign';pick.setAttribute('aria-haspopup','dialog');
  pick.setAttribute('aria-label','Перенести работу «'+row.name+'» в другую группу');
  if(compact)return pick;
  const box=el('div',null,'group-member'),name=el('span',displayWork(row.name));
  allowWorkDrag(name,row,expected);box.append(name,pick);return box;
 }
 function expandMembers(details,root,group,expected,openChildren){
  const pageTicket=groups.ticket,status=el('p','','muted small');
  const emptyMessage=group.children?'Нет работ напрямую.':'В этой группе пока нет работ.';
  let offset=0,total=Number.isSafeInteger(group.members)&&group.members>=0?group.members:1,loading=false;
  const more=button('Показать ещё работы',loadNext);
  more.hidden=true;status.textContent=total?'Загрузка состава группы…':emptyMessage;
  status.setAttribute('role','status');root.append(status,more);
  const current=()=>pageTicket===groups.ticket&&valid(expected)&&details.isConnected!==false;
  async function loadNext(){
   if(loading||offset>=total||!details.open||!current())return;
   loading=true;status.hidden=false;status.textContent='Загрузка состава группы…';
   try{
    const result=await api.unifiedManagementPage(expected,'members','',group.handle,offset,LIMIT);
    if(!current())return;
    if(!validManagementPage(result,offset))throw Error('Получен некорректный состав группы.');
    const rows=result.rows.map(row=>moveControl(row,expected,group.id));
    for(const row of rows)root.insertBefore(row,more);
    offset+=rows.length;total=result.total;status.hidden=total>0;
    status.textContent=total?'':emptyMessage;
    more.textContent='Показать ещё работы';
    if(document.activeElement===more)rows[0]?.querySelectorAll('button')[0]?.focus();
    more.hidden=offset>=total;
   }catch(error){
    if(current()){status.textContent='Не удалось загрузить состав группы. '+(error?.message||String(error));more.textContent='Повторить загрузку';more.hidden=false;}
   }finally{loading=false;}
  }
  details.addEventListener('toggle',()=>{
   if(selectingGroups)updateRemovalControls();
   if(!details.open||!current())return;
   const members=offset===0?loadNext():undefined;
   openChildren?.();
   return members;
  });
 }
 function confirmGroupTreeDeletion(anchor,group){
  const dialog=el('dialog'),heading=el('h2','Удалить группу «'+group.name+'»?');
  dialog.id='groupTreeDeletion';heading.id='groupTreeDeletionTitle';dialog.setAttribute('aria-labelledby',heading.id);
  const actions=el('div',null,'actions');
  const buttons=[
   ['Отмена',null,'button secondary'],
   ['Перенести подгруппы на уровень выше',false,'button secondary'],
   ['Удалить группу и подгруппы',true,'button danger-button']
  ];
  const host=anchor.closest('dialog[open]')||anchor.closest('#refNative')||document.body;
  const choices=buttons.map(([label,choice,style])=>{
   const action=el('button',label,style);action.type='button';actions.append(action);
   return [action,choice];
  });
  dialog.append(heading,el('p','Непосредственных подгрупп: '+group.children+'. Исходные работы и отчёты сохранятся.'),actions);
  return showConfirmation({dialog,host,initialFocus:choices[0][0],choices,dismissed:null});
 }
 function renderGroupRow(root,group,expected,hierarchy,depth=0){
  const details=el('details',null,'group-details'),summary=el('summary');
  const title=el('span',group.name,'group-title'),editStatus=el('p','','group-load-status muted small');
  editStatus.hidden=true;editStatus.setAttribute('role','status');summary.append(title);
  const actions=el('div',null,'actions group-heading-actions'),memberRoot=el('div',null,'group-members');
  details.dataset.groupId=group.id;details.dataset.groupHandle=group.handle;
  function acceptsWork(){
   return !busy&&valid(expected)&&draggedWork?.revision===expected&&draggedWork.current()&&draggedWork.generation===U.generation&&
    draggedWork.token===window.sharedWorkspace?.state?.workspace_token&&draggedWork.row.group!==group.handle;
  }
  summary.addEventListener('dragover',event=>{if(acceptsWork()){event.preventDefault();event.dataTransfer.dropEffect='move';}});
  summary.addEventListener('drop',event=>{
   if(!acceptsWork())return;
   event.preventDefault();event.stopPropagation();
   const {row:{name:work},current}=draggedWork;draggedWork=null;
   return guard(async()=>{
    if(await confirmAction(expected,'Перенести «'+work+'» в группу «'+group.name+'» для всех подразделений?')&&current())
     await mutate(expected,()=>api.unifiedWorkAssign(expected,work,group.handle),'Работа перенесена.');
   })();
  });
  summary.append(el('small',(group.children?'Работ напрямую: ':'Работ: ')+group.members+(group.children?' · Подгрупп: '+group.children:'')));
  details.append(summary,actions);
  const rename=button('Переименовать',async()=>{
   if(busy||!valid(expected))return;
   await guard(async()=>{
    const opened=U.generation;
    const name=await requestGroupName(rename,group);
    if(name===null)return;
    if(opened!==U.generation||!valid(expected))throw Error('База изменилась. Повторите действие.');
    await mutate(expected,()=>api.nativeGroupRename(expected,group.handle,name),'Группа переименована.');
    if(active&&valid(revision))await load(groups,groups.offset);
   })();
   if(rename.isConnected!==false&&!rename.disabled){rename.focus({preventScroll:true});return;}
   const current=Array.from(groups.root.querySelectorAll('button')).find(item=>item.dataset.groupRename===group.id);
   if(current){current.closest('details').open=true;current.focus({preventScroll:true});}else $('groupSearch').focus({preventScroll:true});
  });
  rename.dataset.groupRename=group.id;
  const edit=button('Изменить состав',()=>editGroup(group,expected,edit,editStatus));
  const activeScope=()=>{
   const opened=U.generation,token=window.sharedWorkspace?.state?.workspace_token;
   return ()=>valid(expected)&&opened===U.generation&&token===window.sharedWorkspace?.state?.workspace_token;
  };
  const create=button('Создать подгруппу',guard(async ()=>{
   const current=activeScope(),name=await requestGroupName(create,group,true);
   if(name===null)return;
   if(!current())throw Error('База изменилась. Повторите действие.');
   await mutate(expected,()=>api.unifiedGroupTreeEdit(expected,{
    kind:'create',id:window.crypto.randomUUID(),name,parent:group.handle
   }),'Подгруппа создана.');
  }));
  const move=button('Переместить',guard(async ()=>{
   const current=activeScope();
   const parent=await requestGroupSelection(move,group,expected,current,true);
   if(parent===undefined||parent===(group.group||null))return;
   if(!current())throw Error('База изменилась. Повторите действие.');
   await mutate(expected,()=>api.unifiedGroupTreeEdit(expected,{kind:'move',group:group.handle,parent}),'Группа перемещена.');
  }));
  const remove=button('Удалить',guard(async ()=>{
   if(!valid(expected))return;
   const current=activeScope(),workspace=window.sharedWorkspace?.state;
   let deleteDescendants=false;
   if(group.children){
    deleteDescendants=await confirmGroupTreeDeletion(remove,group);
    if(deleteDescendants===null)return;
   }else if(!await confirmAction(expected,'Удалить группу «'+group.name+'»? Исходные работы останутся.'))return;
   if(!current()||(workspace?.report_parts&&workspace.generation!==window.sharedWorkspace?.state?.generation))
    throw Error('База изменилась. Повторите действие.');
   if(!hierarchy){
    await mutate(expected,()=>api.nativeSettingsEdit(expected,{kind:'delete_group',handle:group.handle},...sharedGenerationArgs(workspace)),'Группа удалена.');
    return;
   }
   await mutate(expected,()=>api.unifiedGroupTreeEdit(expected,{
    kind:'delete',group:group.handle,delete_descendants:deleteDescendants,confirmed:true
   },...sharedGenerationArgs(workspace)),'Группа удалена.');
  }));
  remove.className='button danger-button';
  actions.append(edit,create,rename,move,remove,editStatus);
  if(exchange){
   edit.dataset.groupIcon='members';create.dataset.groupIcon='subgroup';
  }
  const checkLabel=el('label',null,'group-selection'),check=el('input');
  check.type='checkbox';check.dataset.groupHandle=group.handle;check.setAttribute('aria-label','Выбрать «'+group.name+'»');
  check.addEventListener('change',()=>{
   if(busy||!valid(expected)||!selectingGroups)return;
   if(check.checked)addMarkedGroups([group.handle]);
   else markedGroups.delete(group.handle);
   updateRemovalControls();
  });
  checkLabel.append(check);summary.append(checkLabel);
  let openChildren;
  if(group.children){
   const subtree=el('div',null,depth<6?'group-children':null),status=el('p','','muted small');
   const pageTicket=groups.ticket;
   let offset=0,loading=false;
   const more=button('Показать ещё подгруппы',loadChildren);
   status.setAttribute('role','status');more.hidden=true;
   details.append(subtree,status,more);
   async function loadChildren(){
    const current=()=>pageTicket===groups.ticket&&valid(expected)&&details.isConnected!==false;
    if(!current()||loading||offset>=group.children)return;
    loading=true;more.hidden=true;status.textContent='Загрузка подгрупп…';
    try{
     const page=await api.unifiedManagementPage(expected,'group_tree','',group.handle,offset,LIMIT);
     if(!current())return;
     if(!validManagementPage(page,offset)||page.total!==group.children)throw Error('Не удалось проверить список подгрупп.');
     for(const row of page.rows)renderGroupRow(subtree,row,expected,hierarchy,depth+1);
     offset+=page.rows.length;status.textContent='';
    }catch(error){if(current())status.textContent=error?.message||String(error);}
    finally{loading=false;if(current()){more.hidden=offset>=group.children;updateRemovalControls();}}
   }
   openChildren=()=>{if(!offset)void loadChildren();};
  }
  details.append(memberRoot);
  expandMembers(details,memberRoot,group,expected,openChildren);
  root.append(details);
 }
 function focusGroupSection(target){
  target.focus({preventScroll:true});
  target.scrollIntoView({block:'start'});
  const toolsHeader=$('toolsPage').firstElementChild;
  const sticky=window.getComputedStyle(toolsHeader).position==='sticky'?toolsHeader:$('sharedHeader');
  const overlap=sticky.getBoundingClientRect().bottom+8-target.getBoundingClientRect().top;
  if(overlap>0)window.scrollBy(0,-overlap);
 }
 async function openAuditGroup(row,expected){
  if(!valid(expected)||busy)return;
  const groupNode=()=>Array.from(groups.root.querySelectorAll('details')).find(item=>item.dataset.groupHandle===row.group);
  let target=groupNode();
  if(!target){
   // Search includes descendants, even when their parents are on other pages.
   const search=$('groupSearch'),name=row.group_name||row.name;
   search.value=name;
   for(let offset=0;;offset+=LIMIT){
    const ticket=groups.ticket+1;
    await load(groups,offset);
    if(!valid(expected)||ticket!==groups.ticket||search.value!==name||$('refNative')?.dataset.panel!=='groups')return;
    target=groupNode();
    if(target||offset+LIMIT>=groups.total)break;
   }
  }
  if(!target){U.notice('Группа не найдена. Обновите список.',true);return;}
  for(let item=target;item;item=item.parentElement?.closest('details'))item.open=true;
  focusGroupSection(target.firstElementChild);
 }
 groups.render=(result,expected)=>{
  found.textContent=result.total?(result.hierarchy&&!groups.query().trim()?'Групп верхнего уровня: ':'Найдено групп: ')+result.total:
   groups.query().trim()?'По запросу групп не найдено':'Групп пока нет';
  for(const group of result.rows)renderGroupRow(groups.root,group,expected,result.hierarchy===true);
 };
 bind('createGroup',()=>{if(busy)return;restoreAudit=auditPanel.open;showWorkMode('edit');resetEditor();openEditor($('createGroup'));$('groupName').focus();});bind('resetGroup',()=>{
  if(busy)return;
  resetEditor();
  if(editorDialog?.open){editorHeading.textContent='Создать группу';$('saveGroup').textContent='Сохранить группу';editorError.hidden=true;}
 });bind('saveGroup',guard(async expected=>{const name=$('groupName').value.trim();if(!name||selected.size>maxGroupWorks)throw Error('Введите название и выберите не более '+groupWorksLimit+' работ.');const id=editing?.id||window.crypto.randomUUID();await mutate(expected,()=>api.unifiedGroupSave(expected,editing?.handle||null,id,name,[...selected]),'Группа сохранена.');if(editorDialog?.open)editorDialog.close();}));
 const groupsView=$('refNative');
 const groupsVisible=()=>!groupsView||groupsView.dataset.panel==='groups';
 bind('groupSearch',()=>searchPage(groups,groupsVisible),'input');
 bind('workSearch',event=>workMode==='audit'?queueAuditSearch(event):load(works),'input');
 const catalogRoot=el('div',null,'catalog-list'),catalogPanel=$('groupCatalog'),catalogControls=el('div',null,'catalog-controls');catalogRoot.id='catalogList';catalogControls.id='catalogControls';
 const catalogSearch=el('input'),searchLabel=el('label','Поиск в справочнике','catalog-field');catalogSearch.id='catalogSearch';catalogSearch.type='search';catalogSearch.placeholder='Введите название услуги';searchLabel.append(catalogSearch);catalogControls.append(searchLabel);
 const form=el('div',null,'catalog-form'),workInput=el('input'),orgInput=el('select'),catalogWorkLabel=el('label','Название услуги','catalog-field'),orgLabel=el('label','Подразделение','catalog-field');workInput.id='catalogWorkName';orgInput.id='catalogOrganization';workInput.placeholder='Название услуги';catalogWorkLabel.append(workInput);orgLabel.append(orgInput);let catalogEdit=null;
 const catalogFeedback=el('p',null,'catalog-feedback');catalogFeedback.id='catalogFeedback';catalogFeedback.hidden=true;catalogFeedback.setAttribute('role','status');catalogFeedback.setAttribute('aria-live','polite');workInput.setAttribute('aria-describedby',catalogFeedback.id);orgInput.setAttribute('aria-describedby',catalogFeedback.id);
 function clearCatalogFeedback(){catalogFeedback.hidden=true;catalogFeedback.textContent='';}
 const formHeading=el('strong'),addCatalog=button('Добавить услугу',()=>openCatalogEditor());
 addCatalog.id='catalogAdd';addCatalog.setAttribute('aria-controls','catalogForm');form.id='catalogForm';form.hidden=true;
 let catalogOrigin=null,catalogFocusRow=null;
 function resetCatalogEditor(){
  catalogEdit=null;catalogOrigin=null;workInput.value='';orgInput.value='';form.hidden=true;
  addCatalog.hidden=false;addCatalog.setAttribute('aria-expanded','false');clearCatalogFeedback();
 }
 function openCatalogEditor(row=null,origin=addCatalog){
  if(busy||!valid(revision))return;
  catalogEdit=row;catalogOrigin=origin;clearCatalogFeedback();form.hidden=false;addCatalog.hidden=true;
  workInput.value=row?.name||'';orgInput.value=row?.organization||'';
  if(row?.organization&&orgInput.value!==row.organization){
   const option=el('option',row.organization);option.value=row.organization;orgInput.append(option);orgInput.value=row.organization;
  }
  formHeading.textContent=row?'Редактирование услуги · '+(row.organization||'Без подразделения'):'Новая услуга';
  saveCatalog.textContent=row?'Сохранить изменения':'Добавить услугу';
  addCatalog.setAttribute('aria-expanded','true');workInput.focus();
 }
 const saveCatalog=button('Добавить услугу',async()=>{
  let focusAfter;
  await guard(async expected=>{
   clearCatalogFeedback();
   try{
    const work=workInput.value.trim(),organization=orgInput.value||null;
    if(!work)throw Error('Введите название услуги.');
    const action={kind:catalogEdit?'update_catalog':'create_catalog',work,organization};
    if(catalogEdit)action.handle=catalogEdit.handle;
    if(!await confirmAction(expected,'Сохранить услугу в справочнике?'))return;
    const offset=catalog.offset,token=window.sharedWorkspace?.state?.workspace_token;
    await mutate(expected,()=>api.nativeSettingsEdit(expected,action),'Справочник сохранён.');
    resetCatalogEditor();
    const refreshed=valid(revision)&&token===window.sharedWorkspace?.state?.workspace_token;
    if(refreshed&&catalogPanel.open){
     await load(catalog,offset);
     focusAfter=catalogFocusRow?.(work,organization)||addCatalog;
    }
    catalogFeedback.dataset.kind=refreshed?'success':'warning';
    catalogFeedback.textContent=refreshed?'Услуга сохранена.':'Услуга сохранена. Не удалось обновить список. Обновите данные.';catalogFeedback.hidden=false;
   }catch(error){
    catalogFeedback.textContent=window.analizUserError?window.analizUserError(error):(error?.message||String(error));
    catalogFeedback.dataset.kind='error';catalogFeedback.hidden=false;throw error;
   }
  })();
  if(focusAfter?.isConnected!==false&&focusAfter&&!focusAfter.disabled)focusAfter.focus({preventScroll:true});
 });saveCatalog.id='catalogSave';saveCatalog.className='button primary';
 const resetCatalog=button('Отменить',()=>{
  if(busy)return;
  const origin=catalogOrigin;resetCatalogEditor();(origin?.isConnected!==false&&origin?origin:addCatalog).focus({preventScroll:true});
 });
 resetCatalog.id='catalogReset';const formActions=el('div',null,'catalog-actions');
 formActions.append(saveCatalog,resetCatalog);form.append(formHeading,catalogWorkLabel,orgLabel,formActions);
 catalogControls.append(addCatalog,form,catalogFeedback);catalogPanel.append(catalogControls,catalogRoot);
 for(const input of [catalogSearch,workInput,orgInput])controls.add(input);
 const catalog=pager(catalogPanel,'catalog');catalog.root=catalogRoot;catalog.kind='catalog_services';catalog.query=()=>catalogSearch.value;
 catalogSearch.addEventListener('input',()=>searchPage(catalog,()=>groupsVisible()&&catalogPanel.open));
 function catalogActions(row,expected,organization){
  const menu=el('details',null,'catalog-menu'),trigger=el('summary','⋯'),actions=el('div',null,'catalog-row-actions');
  trigger.setAttribute('aria-label','Действия · '+row.name+' · '+organization);
  const edit=button('Изменить',()=>{if(!valid(expected)||busy)return;menu.open=false;openCatalogEditor(row,trigger);});
  const remove=button('Удалить',guard(async()=>{
   if(!valid(expected)||!await confirmAction(expected,'Удалить «'+row.name+'» из справочника? Подразделение: '+organization+'.'))return;
   const offset=catalog.offset,token=window.sharedWorkspace?.state?.workspace_token;
   await mutate(expected,()=>api.nativeSettingsEdit(expected,{kind:'delete_catalog',handle:row.handle}),'Услуга удалена.');
   if(valid(revision)&&token===window.sharedWorkspace?.state?.workspace_token&&catalogPanel.open)await load(catalog,offset);
  }));
  remove.className='button danger-button';actions.append(edit,remove);menu.append(trigger,actions);return {menu,trigger};
 }
 catalog.render=(result,expected)=>{
  const entries=[],services=new Map(),search=catalogSearch.value.trim();
  addCatalog.textContent=!result.total&&!search?'Добавить первую услугу':'Добавить услугу';
  const names={one:'название',few:'названия',many:'названий',other:'названия'};
  $('catalogStatus').textContent=(search?'Найдено: ':'')+result.total.toLocaleString('ru-RU')+' '+names[new Intl.PluralRules('ru').select(result.total)];
  catalogFocusRow=(work,org)=>{
   const match=entries.find(entry=>entry.row.name===work&&(entry.row.organization||null)===org);
   if(match?.disclosure){match.disclosure.open=true;match.detailRow.hidden=false;}
   return match?.trigger||services.get(work);
  };
  if(!result.total){
   catalogRoot.append(el('p',search?'Совпадений нет':'Справочник пуст','muted small'));
   if(search)catalogRoot.append(button('Сбросить поиск',()=>{catalogSearch.value='';catalogSearch.focus();return load(catalog);}));
   return;
  }
  const table=el('table',null,'catalog-table'),head=el('thead'),titles=el('tr'),body=el('tbody');
  for(const title of ['Услуга','Подразделение','Действия']){const th=el('th',title);th.setAttribute('scope','col');titles.append(th);}
  const viewport=el('div',null,'table-scroll');
  viewport.tabIndex=0;viewport.setAttribute('role','region');viewport.setAttribute('aria-label','Таблица справочника');
  head.append(titles);table.append(head,body);viewport.append(table);catalogRoot.append(viewport);
  for(const row of result.rows){
   const node=el('tr',null,'catalog-row'),scope=el('td',null,'catalog-organization'),cell=el('td');
   node.append(el('td',displayWork(row.name),'catalog-name'),scope,cell);body.append(node);
   const variants=row.variants||[],orgName=v=>v.organization||'Без подразделения';
   const departments=U.state.settings.orgNames;
   const badges=el('div',null,'catalog-badges');
   const names=new Set(variants.map(orgName));
   for(const name of [...departments,...[...names].filter(name=>!departments.includes(name)).sort((a,b)=>a.localeCompare(b,'ru'))]){
    if(!names.delete(name))continue;
    const badge=el('span',name,'catalog-badge');
    badge.dataset.department=String(departments.indexOf(name));
    badges.append(badge);
   }
   if(row.members>variants.length)badges.append(el('span','…'));
   scope.append(badges);
   function addAction(container,variant,disclosure,detailRow){
    const entry={...variant,name:row.name},action=catalogActions(entry,expected,orgName(entry));
    entries.push({row:entry,trigger:action.trigger,disclosure,detailRow});container.append(action.menu);
   }
   if(row.members===1&&variants.length===1){addAction(cell,variants[0]);continue;}
   const disclosure=el('details'),summary=el('summary','Записи ('+row.members+')'),list=el('div');
   summary.className='catalog-records';
   const detailRow=el('tr'),detailCell=el('td');detailCell.colSpan=3;detailRow.hidden=true;
   detailCell.append(list);detailRow.append(detailCell);body.append(detailRow);
   disclosure.append(summary);cell.append(disclosure);services.set(row.name,summary);
   disclosure.addEventListener('toggle',()=>{detailRow.hidden=!disclosure.open;});
   let cursor=0,fetching=false;
   const more=button('Ещё записи',async()=>{
    if(fetching||busy||!valid(expected))return;
    fetching=true;more.disabled=true;
    try{
     const page=await api.unifiedManagementPage(expected,'catalog_variants','',row.handle,cursor,LIMIT);
     if(!valid(expected)||detailRow.isConnected===false)return;
     if(!validManagementPage(page,cursor)||page.total!==row.members)throw Error('Состав услуги изменился. Обновите список.');
     appendVariants(page.rows);
    }catch(error){fail(error);}finally{fetching=false;more.disabled=false;}
   });
   function appendVariants(batch){
    for(const variant of batch){
     const line=el('div',null,'catalog-variant');line.append(el('span',orgName(variant)));addAction(line,variant,disclosure,detailRow);list.append(line);
    }
    cursor+=batch.length;more.hidden=cursor>=row.members;list.append(more);
   }
   appendVariants(variants);

  }
 };
 catalogPanel.addEventListener('toggle',()=>{
  if(catalogPanel.open)void load(catalog,catalog.offset);
  else if(catalog.loading)clear(catalog);
 });
 function file(id,run){const n=$(id);if(!n)return;controls.add(n);n.addEventListener('click',event=>{event.preventDefault();return guard(run)();});}
 file('importGroups',async expected=>{
  const workspace=window.sharedWorkspace?.state,generation=U.generation;
  const current=()=>valid(expected)&&generation===U.generation&&workspace?.workspace_token===window.sharedWorkspace?.state?.workspace_token&&
   (!workspace?.report_parts||workspace.generation===window.sharedWorkspace?.state?.generation);
  const source=await api.chooseGroupsImport();if(!source)return;
  if(!current())throw Error('База изменилась. Повторите импорт.');
  const review=await api.unifiedGroupsPreview(expected,source);
  if(!current())throw Error('База изменилась. Повторите импорт.');
  const recovery={enabled:true};
  const sharedNotice=workspace?.mode==='shared'
   ?' Перед заменой обновите приложение на всех компьютерах с этой базой. После записи старые версии могут её не открыть.':'';
  const question='Заменить текущие группы? Групп: '+review.groups+', работ: '+review.works+'.'
   +(review.requires_backup?' Приложение автоматически сохранит данные для восстановления.':'')+sharedNotice;
  if(!await confirmAction(expected,question,{
   title:'Заменить текущие группы?',filename:source.split(/[\\/]/).pop(),
   description:'В файле групп '+review.groups+', работ '+review.works+'. Текущий список групп будет заменён.'+sharedNotice,
   primary:'Заменить группы',danger:true,recovery:review.requires_backup?recovery:null
  }))return;
  if(!current())throw Error('База изменилась. Повторите импорт.');
  const options=workspace?.report_parts
   ? [recovery.enabled?undefined:false,workspace.generation]
   : (recovery.enabled?[]:[false]);
  await mutate(expected,()=>api.unifiedGroupsImport(expected,source,review.hash,true,...options),
   result=>'Группы импортированы.'+(result?.recovery_path?' Файл для восстановления — '+result.recovery_path:''));
 });
 bind('exportGroups',guard(async expected=>{const destination=await api.chooseGroupsExport();if(!destination)return;if(!valid(expected))throw Error('База изменилась. Повторите экспорт.');await api.unifiedGroupsExport(expected,destination);U.notice('Группы сохранены.');}));
 file('catalogFile',async expected=>{const source=await api.chooseXlsx();if(!source)return;const review=await api.unifiedCatalogPreview(expected,source);if(!valid(expected))throw Error('База изменилась. Повторите импорт.');if(!await confirmAction(expected,'Добавить услуги из Excel? Найдено: '+review.catalog+'.'))return;await mutate(expected,()=>api.unifiedCatalogApply(expected,source,review.hash,true),'Справочник добавлен.');});
 function organizationDraftChanged(){
  const inputs=$('organizationFields').querySelectorAll('input');
  organizationDirty=Array.from(inputs).some((input,i)=>input.value.trim()!==U.state.settings.orgNames[i]);
  $('organizationSaveStatus').textContent=organizationDirty?'Есть несохранённые изменения':'';
  lock();
 }
 $('organizationFields').addEventListener('input',organizationDraftChanged);
 function organizationFields(){
  const root=$('organizationFields');root.replaceChildren();orgInput.replaceChildren();
  const none=el('option','Без подразделения');none.value='';orgInput.append(none);
  for(const [i,name] of U.state.settings.orgNames.entries()){
   const label=el('label','Подразделение '+(i+1)),input=el('input');
   input.value=name;input.dataset.org=i;label.append(input);root.append(label);
   controls.add(input);
   const option=el('option',name);option.value=name;orgInput.append(option);
  }
  organizationDraftChanged();
 }
 bind('saveOrganizations',guard(async expected=>{
  const names=Array.from($('organizationFields').querySelectorAll('input'),n=>n.value.trim());
  if(names.every((name,i)=>name===U.state.settings.orgNames[i]))return;
  const normalize=s=>s.toLowerCase().replace(/[.,;:]+$/,'').replace(/\s+/g,' ');
  if(names.length!==4||names.some(n=>!n)||new Set(names.map(normalize)).size!==4)throw Error('Нужны четыре непустых разных названия подразделений.');
  const token=window.sharedWorkspace?.state?.workspace_token,generation=U.generation;
  const current=()=>valid(expected)&&U.generation===generation&&window.sharedWorkspace?.state?.workspace_token===token;
  if(!await confirmAction(expected,'Изменить названия подразделений во всех отчётах и справочнике? Сначала будет создана резервная копия SQLite.'))return;
  if(!current())throw Error('База изменилась. Повторите переименование.');
  const destination=await api.chooseSqliteBackupPath('analiz-before-rename.sqlite3');
  if(!destination)return;
  if(!current())throw Error('База изменилась. Повторите переименование.');
  await mutate(expected,()=>api.unifiedRenameOrganizations(expected,names,destination),'Названия сохранены. Резервная копия создана.');
  $('organizationSaveStatus').textContent='Названия сохранены';
 }));
 const clearReports=$('clearReports');
 function confirmClearReports(workspace,reports){
  const dialog=el('dialog'),heading=el('h2','Удалить все импортированные отчёты?');
  dialog.id='clearReportsDialog';heading.id='clearReportsHeading';dialog.setAttribute('aria-labelledby',heading.id);
  const header=el('div',null,'clear-reports-header'),close=el('button','×','button secondary');
  close.type='button';close.setAttribute('aria-label','Закрыть');header.append(heading,close);
  const shared=workspace.mode==='shared';
  const location=el('p',shared?'Общая база · '+workspace.folder:'Личная база на этом компьютере.');
  const details=el('p','Отчётов к удалению: '+reports+'. '+(shared?'Они будут удалены для всех пользователей общей базы. ':'')+
   ((workspace.personal_excel||workspace.report_parts)?'У составных дней будут удалены все части. Отчёты метрик и исходные файлы Excel сохранятся. ':'')+
   'Группы останутся.');
  location.id='clearReportsLocation';details.id='clearReportsDetails';dialog.setAttribute('aria-describedby',location.id+' '+details.id);
  const actions=el('div',null,'actions'),cancel=el('button','Отмена','button secondary'),remove=el('button','Удалить отчёты','button danger-button');
  cancel.type='button';remove.type='button';cancel.autofocus=true;
  actions.append(cancel,remove);dialog.append(header,location,details,actions);
  const host=clearReports.closest('dialog[open]')||clearReports.closest('#refNative')||document.body;
  return showConfirmation({dialog,host,initialFocus:cancel,choices:[[close,false],[cancel,false],[remove,true]],dismissed:false});
 }
 bind('clearReports',async()=>{
  if(busy||!valid(revision))return;
  await guard(async expected=>{
   const snapshot=U.snapshot,workspace=window.sharedWorkspace?.state;
   if(!workspace?.available||workspace.pending||!snapshot||snapshot.revision!==expected||
      !Number.isSafeInteger(snapshot.reports)||snapshot.reports<0)throw Error('Не удалось проверить активную базу и число отчётов. Обновите данные.');
   if(snapshot.reports===0){U.notice('В этой базе нет импортированных отчётов.');return;}
   if(!await confirmClearReports(workspace,snapshot.reports))return;
   if(!valid(expected)||U.snapshot!==snapshot||window.sharedWorkspace.state?.workspace_token!==workspace.workspace_token||
      (workspace.report_parts&&workspace.generation!==window.sharedWorkspace.state?.generation))
    throw Error('База изменилась. Повторите действие.');
   await mutate(expected,()=>api.unifiedClearReports(expected,...sharedGenerationArgs(workspace)),'Отчёты удалены.');
  })();
  if(!clearReports.disabled&&(!document.activeElement||document.activeElement===document.body))clearReports.focus({preventScroll:true});
 });
 clearReports.title='Удалить загруженные отчёты после подтверждения';
 const auditEmptyPeriod='Выберите корректный период в аналитике.';
 const audit=existingPager('groupAudit',works.root);audit.query=works.query;
 audit.ready=()=>Boolean(U.scope&&U.scope.revision===revision&&
  (U.scope.workspaceToken===undefined||U.scope.workspaceToken===window.sharedWorkspace?.state?.workspace_token));
 const auditVisible=()=>groupsVisible()&&workMode==='audit'&&auditPanel.open;
 let auditPending=null,auditComposing=false,appliedAuditScope=null;
 function loadAudit(offset){
  cancelPageSearch(audit);
  const key=auditKey();
  if(auditPending?.ticket===audit.ticket&&auditPending.key===key&&audit.offset===offset)return auditPending.promise;
  if(audit.loaded&&auditRendered?.key===key&&audit.offset===offset)return;
  const pending={key,promise:readPage(audit,offset),ticket:audit.ticket};
  auditPending=pending;
  return pending.promise.finally(()=>{if(auditPending===pending)auditPending=null;});
 }
 function queueAuditSearch(event){
  const key=auditKey();
  if(audit.loaded&&auditRendered?.key===key)return;
  if(auditPending?.ticket===audit.ticket&&auditPending.key===key)return;
  auditSelected.clear();clear(audit,auditVisible()&&canRetainAudit());audit.offset=0;
  if(!auditVisible()||event.isComposing||auditComposing)return;
  if(!workSearch.value.trim())return load(audit);
  audit.searchTimer=setTimeout(()=>{
   audit.searchTimer=undefined;
   if(auditVisible()&&key===auditKey())void load(audit);
  },searchDelay);
 }
 workSearch.addEventListener('compositionstart',()=>{
  if(workMode==='audit'){auditComposing=true;cancelPageSearch(audit);}
 });
 workSearch.addEventListener('compositionend',event=>{
  auditComposing=false;if(workMode==='audit')queueAuditSearch(event);
 });
 workSearch.addEventListener('keydown',event=>{
  if(event.key!=='Enter'||auditComposing||event.isComposing||!auditVisible())return;
  event.preventDefault();return load(audit);
 });
 const auditWorkSearch=el('div',null,'audit-work-search');
 const clearWorkSearch=window.referenceCalendar?.clearButton?.(workSearch,'Очистить поиск по названиям');
 bind('groupAuditRetry',async()=>{
  if(audit.loading||!valid(revision))return;
  await load(audit,audit.offset);
  if(auditError?.hidden&&$('groupAuditPanel')?.open)$('groupAuditPanel').querySelector('summary')?.focus();
 });
 audit.actions=el('div',null,'actions');$('groupAuditPanel').append(audit.actions);
 const auditNames=new Set(),activityNames={any:'Все состояния',active:'Есть выполнения',inactive:'Нет выполнений',unknown:'Недостаточно данных'};
 const auditSelected={all:false,key:null,clear(){this.key=null;this.all=false;auditNames.clear();}};
 function auditScope(scope){
  const w=window.sharedWorkspace?.state;
  return [revision,U.generation,w?.workspace_token,w?.generation,w?.mode,w?.folder,w?.available,w?.pending,
   scope?.revision,scope?.workspaceToken,scope?.source,scope?.data,scope?.displayType,scope?.organizations];
 }
 function auditKey(){
  return JSON.stringify([...auditScope(U.scope),workSearch.value,$('groupAuditFrom').value,$('groupAuditTo').value,auditMode()]);
 }
 function canRetainAudit(){
  return auditRendered?.context===JSON.stringify(auditScope(U.scope));
 }
 let mode='all',activity='any',showUnused=false;
 function auditMode(){return showUnused?'unused':activity==='any'?mode:mode+':'+activity;}
 function drawAuditToolbar(result,expected,checks){
  const ticket=audit.ticket;
  const matches=()=>ticket===audit.ticket&&result.key===auditKey()&&auditVisible()&&valid(expected);
  const tools=el('div',null,'audit-tools'),states=el('div',null,'audit-filters');
  const chooseState=(key,name,selected,count,run)=>{
   const control=button(count===undefined?name:name+' ('+count+')',()=>matches()&&run());
   control.dataset.auditFilter=key;
   control.setAttribute('aria-pressed',String(selected));
   if(count===0&&!selected)control.className+=' audit-zero';
   states.append(control);
   return control;
  };
  const counts=showUnused?null:result.counts;
  const ungrouped=chooseState('ungrouped','Без группы',!showUnused&&mode==='ungrouped',counts?.ungrouped,()=>{
   if(showUnused)return;
   mode=mode==='ungrouped'?'all':'ungrouped';auditSelected.clear();return load(audit);
  });
  const label=el('label','Состояние'),select=el('select');
  select.id='groupAuditActivity';
  for(const [key,name] of Object.entries(activityNames)){
   const count=counts?.[key==='any'?'all':key];
   const option=el('option',count===undefined?name:name+' ('+count+')');
   option.value=key;
   option.disabled=count===0&&key!==activity;
   select.append(option);
  }
  select.value=showUnused?'any':activity;
  if(showUnused){
   controls.delete(ungrouped);
   ungrouped.disabled=select.disabled=true;
   ungrouped.title=select.title='Фильтр доступен при проверке работ';
  }else controls.add(select);
  select.addEventListener('change',async()=>{
   if(showUnused||!matches())return;
   activity=select.value;auditSelected.clear();
   const loading=load(audit),ticket=audit.ticket;
   await loading;
   if(valid(expected)&&ticket===audit.ticket&&document.activeElement===document.body)$('groupAuditActivity')?.focus({preventScroll:true});
  });
  label.append(select);states.append(label);
  chooseState('unused','Группы без выполнений',showUnused,undefined,()=>{
   showUnused=!showUnused;auditSelected.clear();return load(audit);
  });
  states.append(button('Сбросить фильтры',()=>{
   if(!matches())return;
   mode='all';showUnused=false;activity='any';workSearch.value='';window.referenceCalendar?.syncField?.(workSearch);
   const scope=U.scope;
   if(scope){
    U.setPeriodInput('groupAuditFrom',scope.displayType,scope.from);
    U.setPeriodInput('groupAuditTo',scope.displayType,scope.to);
    for(const id of ['groupAuditFrom','groupAuditTo'])window.referenceCalendar?.syncField?.($(id));
   }
   if(result.key===auditKey()&&!audit.offset){
    auditSelected.all=false;auditNames.clear();updateSelection();return;
   }
   auditSelected.clear();return load(audit);
  }));
  states.setAttribute('role','group');states.setAttribute('aria-label','Фильтры названий');
  tools.append(states);audit.root.append(tools);
  if(showUnused)return;
  const selection=el('div',null,'actions'),status=el('span',null,'muted small');
  status.setAttribute('role','status');
  const selectedCount=()=>auditSelected.all?result.total-auditNames.size:auditNames.size;
  const selectWholeResult=()=>{auditNames.clear();auditSelected.all=true;};
  const selectPage=button('Выбрать страницу',()=>{
   if(!matches())return;
   const names=[...checks.keys()];
   if(!auditSelected.all&&new Set([...auditNames,...names]).size>maxGroupWorks){
    fail(Error('На странице больше работ, чем можно добавить. Ограничение: '+groupWorksLimit+'.'));return;
   }
   for(const name of names){if(auditSelected.all)auditNames.delete(name);else auditNames.add(name);}
   updateSelection();
  });
  const selectAll=button('Выбрать все найденные ('+result.total+')',()=>{
   if(!matches())return;
   selectWholeResult();updateSelection();
  });
  const selectUngrouped=button('Выбрать все без группы',async()=>{
   if(!matches())return;
   auditSelected.clear();mode='ungrouped';
   const loading=load(audit),ticket=audit.ticket;
   await loading;
   if(valid(expected)&&ticket===audit.ticket){
    const options=[...audit.root.querySelectorAll('button')];
    audit.selectAll?.();
    options.find(control=>control.dataset.auditClear)?.focus();
   }
  });
  const clear=button('Снять выбор',()=>{
   if(!matches())return;
   // Only clear names and exclusions. The current filter still owns this page.
   auditSelected.all=false;auditNames.clear();updateSelection();
  });
  clear.dataset.auditClear='true';audit.selectAll=()=>{if(matches()&&result.total){selectWholeResult();updateSelection();}};
  const assign=button('Назначить группу…',guard(async()=>{
   const count=selectedCount();
   if(!count||count>maxGroupWorks||!matches())return;
   const current=()=>matches()&&auditSelected.all===all&&works.length===auditNames.size&&works.every(name=>auditNames.has(name));
   const all=auditSelected.all,works=[...auditNames],description={name:'Выбрано '+count+' из '+result.total+(all?' · Исключено: '+works.length:' · Ручной выбор')};
   const target=await requestGroupSelection(assign,description,expected,current,false,all?'filtered':true);
   if(target===undefined)return;
   if(!current())throw Error('База или выборка изменилась. Повторите назначение.');
   await mutate(expected,()=>all
    ?api.unifiedGroupAuditAssign(result.request,result.mode,result.search,works,count,target)
    :api.unifiedWorksAssign(expected,works,target),'Группа назначена.');
  }));
  assign.setAttribute('aria-haspopup','dialog');
  function updateSelection(){
   const count=selectedCount();
   const disableAssignment=!count||count>maxGroupWorks;
   assign.dataset.needsSelection=String(disableAssignment);
   selectPage.dataset.needsSelection=String(!checks.size||[...checks.keys()].every(name=>auditSelected.all!==auditNames.has(name)));
   selectAll.dataset.needsSelection=String(!result.total||count===result.total);
   selectUngrouped.dataset.needsSelection=String(counts?.ungrouped===0);
   clear.dataset.needsSelection=String(!count);
   lock();
   for(const [name,check] of checks)check.checked=auditSelected.all!==auditNames.has(name);
   status.id='auditSelectionCount';
   status.textContent='Выбрано '+count+' из '+result.total+
    (auditSelected.all?' · Все найденные. Исключено '+auditNames.size+' из 500 допустимых.':'')+
    (!count?' · Выберите работы в таблице или всю выборку.':count>maxGroupWorks?' · Для назначения одной группы отберите не более '+groupWorksLimit+' работ.':'');
   assign.setAttribute('aria-describedby',status.id);
  }
  selection.className+=' audit-selection';
  selection.setAttribute('role','group');selection.setAttribute('aria-label','Выбор и назначение группы');
  selection.append(selectPage,selectAll);
  if(mode!=='ungrouped')selection.append(selectUngrouped);
  selection.append(clear,assign,status);tools.append(selection);
  return updateSelection;
 }
 let auditRendered=null;
 audit.render=(result,expected)=>{
  if(result.key!==auditKey()){auditSelected.clear();throw Error('Выборка изменилась. Повторите проверку.');}
  auditRendered=result;
  if(auditSelected.key!==result.key){auditSelected.clear();auditSelected.key=result.key;}
  const unused=showUnused,checks=new Map(),ticket=audit.ticket;
  const current=()=>valid(expected)&&ticket===audit.ticket&&auditVisible()&&result.key===auditKey();
  const updateSelection=drawAuditToolbar(result,expected,checks);
  const table=el('table',null,'audit-table'),head=el('thead'),titles=el('tr'),body=el('tbody');
  table.dataset.auditKind=unused?'groups':'works';
  for(const text of (unused?['Группа','Работ','Выполнения','Действия']:['Работа','Группа','Выполнения','Действия'])){
   const th=el('th',text);th.setAttribute('scope','col');titles.append(th);
  }
  const viewport=el('div',null,'table-scroll');
  viewport.tabIndex=0;viewport.setAttribute('role','region');viewport.setAttribute('aria-label','Таблица проверки групп');
  head.append(titles);table.append(head,body);viewport.append(table);audit.root.append(viewport);
  for(const row of result.rows){
   const line=el('tr'),name=el('td'),group=el('td',unused?String(row.members):(row.group_name||'Без группы'));
   if(!unused&&row.group&&row.group_name){
    const open=button(row.group_name,()=>current()&&openAuditGroup(row,expected));
    open.className='audit-group-link';
    open.setAttribute('aria-label','Открыть группу «'+row.group_name+'»');
    group.replaceChildren(open);
   }
   const state=row.active===true?'active':row.active===false?'inactive':'unknown';
   const status=el('td',activityNames[state]);status.dataset.activity=state;
   const actions=el('td');
   if(unused){
    name.textContent=displayWork(row.name);actions.append(button('Открыть группу',()=>current()&&openAuditGroup(row,expected)));
   }else{
    const label=el('label'),check=el('input');check.type='checkbox';controls.add(check);checks.set(row.name,check);
    check.addEventListener('change',()=>{
     if(busy||!current()||!checks.has(row.name)||auditRendered!==result)return;
     const add=check.checked!==auditSelected.all;
     const limit=auditSelected.all?500:maxGroupWorks;
     if(add&&auditNames.size>=limit&&!auditNames.has(row.name)){
      updateSelection();fail(Error(auditSelected.all?'Можно исключить до 500 работ. Уточните отбор.':'Можно выбрать до '+groupWorksLimit+' работ вручную.'));return;
     }
     if(add)auditNames.add(row.name);else auditNames.delete(row.name);updateSelection();
    });
    const title=el('span',displayWork(row.name));allowWorkDrag(title,row,expected,current);label.append(check,title);name.append(label);actions.append(moveControl(row,expected,undefined,true,current));
   }
   line.append(name,group,status,actions);body.append(line);
  }
  updateSelection?.();
  if(!result.rows.length)audit.root.append(el('p','Совпадений нет','muted small'));
  if(result.total){
  const save=button('Скачать CSV',async()=>{
   await guard(async()=>{
    if(!current())return;
    const destination=await api.chooseCsvPath('analiz-group-audit.csv');
    if(!destination||!current())return;
    const finish=window.exportHint?.(save);
    try{await api.unifiedGroupAuditCsv(result.request,result.mode,result.search,destination);}finally{finish?.();}
    U.notice('Результаты проверки групп сохранены в CSV.');
   })();
   if(save.isConnected&&valid(expected)&&ticket===audit.ticket)save.focus();
  });save.hidden=true;save.id='groupAuditExportCsv';audit.actions.append(save);
  }
 const coverage=result.coverage,summary=$('groupAuditCoverage');
 summary.replaceChildren(el('span','Найдено: '+result.total));
 if(coverage){
  const label=el('span',coverage.complete?'Полные данные':'Неполные данные','audit-coverage-label');
     if(!coverage.complete)label.title='Без отчёта нельзя сделать вывод, выполнялась ли работа.';
  summary.append(label,el('span','Периодов: '+coverage.periods),el('span','Нет отчёта за период у подразделения: '+coverage.missing+' раз. '+(coverage.complete?'':'Это недостаток данных, а не отсутствие выполнений.')));
 }
 };
 function auditRequest(){
  const range=U.range(U.scope.displayType,$('groupAuditFrom').value,$('groupAuditTo').value,U.scope.source);
  if(!range)throw Error('Укажите корректный диапазон проверки.');
  const {excludedGroupKeys,...scope}=U.scope;
  return U.request({...scope,...range,selectedNames:[],selectedKeys:[],allNames:true});
 }
 audit.fetch=async(_expected,offset)=>{
  const request=auditRequest(),mode=auditMode(),search=workSearch.value,key=auditKey(),context=JSON.stringify(auditScope(U.scope));
  const page=await api.unifiedGroupAuditPage(request,mode,search,offset,LIMIT);
  return {...page,request,mode,search,key,context};
 };
 function showWorkMode(mode){
  if(mode===workMode)return false;
  clear(works);clear(audit);workMode=mode;auditComposing=false;
  if(mode==='audit'){
   editor.hidden=true;editor.open=false;editorOpener=null;workSearchCaption.textContent='Поиск по названиям';
   auditWorkSearch.append(workLabel);if(clearWorkSearch)auditWorkSearch.append(clearWorkSearch);
   auditSearchHome.append(auditWorkSearch);auditListHome.append(works.root);
   window.referenceCalendar?.syncField?.(workSearch);
  }else{
   auditWorkSearch.remove();
   auditPanel.open=false;workSearchCaption.textContent='Поиск работ';workSearchHome.append(workLabel);workListHome.insertBefore(works.root,workListNext??null);
  }
  return true;
 }
 function applyAuditRange(){
  if(!auditVisible()||!valid(revision))return;
  // The audit needs a finite range. Reset one side to the analysis default.
  const scope=U.scope;
  if(scope){
   if(!$('groupAuditFrom').value)U.setPeriodInput('groupAuditFrom',scope.displayType,scope.from);
   if(!$('groupAuditTo').value)U.setPeriodInput('groupAuditTo',scope.displayType,scope.to);
  }
  if(auditSelected.key!==auditKey())auditSelected.clear();
  return load(audit);
 }
 for(const id of ['groupAuditFrom','groupAuditTo'])bind(id,applyAuditRange,'change');
 window.referenceCalendar?.bindRange?.($('groupAuditFrom'),$('groupAuditTo'),applyAuditRange);
 editor.addEventListener('toggle',()=>{
  if(!editor.open&&!editor.hidden){
   editor.hidden=true;
   const opener=editorOpener && editorOpener.isConnected!==false && !editorOpener.disabled ? editorOpener : $('createGroup');
   editorOpener=null;opener.focus({preventScroll:true});
  }
 });
 auditPanel.addEventListener('toggle',()=>{
  if(!auditPanel.open){cancelPageSearch(audit);auditComposing=false;return;}
  const entering=showWorkMode('audit');
  if(auditVisible())return load(audit,entering||auditRendered?.key!==auditKey()?0:audit.offset);
 });
 function readGroupTotals(expected){
  const generation=U.generation;
  return api.unifiedManagementPage(expected,'works','',null,0,1).then(result=>{
   if(valid(expected)&&generation===U.generation)showWorkTotals(result);
  },error=>{if(valid(expected)&&generation===U.generation)fail(error);});
 }
 U.onScope(scope=>{
  const next=JSON.stringify([...auditScope(scope),scope?.from,scope?.to]);
  if(scope&&appliedAuditScope===next)return;
  appliedAuditScope=next;auditSelected.clear();
  const type={day:'День',week:'Неделя',month:'Месяц',year:'Год'};
  $('groupAuditScope').textContent=scope?(type[scope.displayType]||scope.displayType)+' · '+scope.organizations.join(', '):'';
  if(scope){U.setPeriodInput('groupAuditFrom',scope.displayType,scope.from);U.setPeriodInput('groupAuditTo',scope.displayType,scope.to);}
  $('groupAuditCoverage').textContent=scope?'':auditEmptyPeriod;
  if(workMode==='audit'){
   clear(audit);
   if(!scope)$('groupAuditCoverage').textContent=auditEmptyPeriod;
   else if(active&&auditVisible())void load(audit);
  }
 });
 U.onSnapshot(snapshot=>{
  if(editorDialog?.open&&editorRevision!==snapshot?.revision)editorDialog.close();
  auditSelected.clear();auditComposing=false;markedGroups.clear();selectingGroups=false;
  revision=Number.isSafeInteger(snapshot?.revision)?snapshot.revision:null;
  editTicket++;editing=null;selected=new Set();resetCatalogEditor();
  for(const p of pages)clear(p);
  found.textContent='';coverage.textContent='';$('catalogStatus').textContent='';
  $('groupAuditCoverage').textContent=U.scope?'':auditEmptyPeriod;organizationFields();lock();
  if(active&&groupsVisible()&&valid(revision)){
   void reloadGroups();
   if(auditPanel.open)void load(audit);else if(!exchange||editor.open)void load(works);
   if(exchange||auditPanel.open)void readGroupTotals(revision);
   if(catalogPanel.open)void load(catalog);
  }
 });
 U.onView('groups',()=>{
  active=true;
  if(!valid(revision))return;
  if(!groups.loaded&&!groups.loading)void reloadGroups(groups.offset);
  const visiblePage=auditPanel.open?audit:(!exchange||editor.open?works:null);
  if(visiblePage===audit){
   if(audit.searchTimer===undefined)void load(audit,auditRendered?.key===auditKey()?audit.offset:0);
  }else if(visiblePage&&!visiblePage.loaded&&!visiblePage.loading)void load(visiblePage,visiblePage.offset);
  if(!coverage.textContent&&(exchange||auditPanel.open||workSearch.value.trim()))void readGroupTotals(revision);
  if(catalogPanel.open&&!catalog.loaded&&!catalog.loading)void load(catalog,catalog.offset);
 });U.onView('storage',()=>{organizationFields();});
}
window.unifiedManagement={init};
})();
