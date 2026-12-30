'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
class Node{
 constructor(tag='div',text=''){this.tagName=tag;this.textContent=text??'';this.children=[];this.events={};this.value='';this.dataset={};this.open=false;this.disabled=false;}
 append(...nodes){for(const n of nodes){if(n.parentNode)n.parentNode.children=n.parentNode.children.filter(child=>child!==n);n.parentNode=this;this.children.push(n);}}
 insertBefore(node,before){if(node.parentNode)node.parentNode.children=node.parentNode.children.filter(child=>child!==node);node.parentNode=this;const i=this.children.indexOf(before);if(i<0)this.children.push(node);else this.children.splice(i,0,node);}
 replaceChildren(...nodes){this.children=[];this.append(...nodes);}
 addEventListener(type,fn){this.events[type]=fn;}
 querySelectorAll(tag){return this.children.flatMap(n=>[...(n.tagName===tag?[n]:[]),...n.querySelectorAll(tag)]);}
 setAttribute(key,value){this[key]=value;}
 closest(selector){let node=this;while(node){if(selector==='dialog[open]'&&node.tagName==='dialog'&&node.open||selector==='details'&&node.tagName==='details')return node;node=node.parentNode;}return null;}
 showModal(){this.open=true;}
 close(){this.open=false;this.fire('close');}
 remove(){if(this.parentNode)this.parentNode.children=this.parentNode.children.filter(n=>n!==this);this.parentNode=null;this.isConnected=false;}
 focus(){this.focused=true;}
 select(){this.selected=true;}
 fire(type='click',event={}){return this.events[type]?.({preventDefault(){},stopPropagation(){},...event});}
}
const tick=()=>new Promise(resolve=>setImmediate(resolve));
function mount({groupPanel=false,referenceCalendar}={}){
 const html=fs.readFileSync(path.resolve(__dirname,'../../index.html'),'utf8'),nodes={};for(const [,id]of html.matchAll(/id="([^"]+)"/g))nodes[id]=new Node();
 if(groupPanel){nodes.refNative=new Node();nodes.refNative.dataset.panel='groups';}
 const body=new Node(),groupsParent=new Node(),backupPanel=new Node(),backupActions=new Node(),backupLabel=new Node();body.append(groupsParent,backupPanel);groupsParent.append(nodes.groupList,nodes.groupSearchCount,nodes.groupCoverage,nodes.groupEditor,nodes.groupAuditPanel);
 const editListParent=new Node(),editSearchParent=new Node(),auditFilters=new Node(),auditSearchLabel=new Node('label'),searchLabel=new Node('label');
 nodes.groupEditor.append(editSearchParent,editListParent);editSearchParent.append(searchLabel);nodes.workSearch.tagName='input';searchLabel.append(nodes.workSearch);editListParent.append(nodes.worksList);
 nodes.groupAuditPanel.append(auditFilters,nodes.groupAuditResults);auditFilters.append(auditSearchLabel);auditSearchLabel.append(nodes.groupAuditSearch);backupPanel.append(backupActions);backupActions.append(backupLabel);backupLabel.append(nodes.importBackup);
 const reads=[],writes=[],messages=[],questions=[],pickers=[],snapshots=[],views={},scopes=[];let confirm=true,prompt=null,backup=null,source=null,handler=null;
 const api={unifiedManagementPage:async(...args)=>{reads.push(args);if(handler)return handler(...args);const kind=args[1];return {rows:kind==='works'?[{name:'Работа '+args[4],group:'g1'}]:kind==='groups'?[{handle:'g1',id:'group-1',name:'Группа',members:1}]:kind==='members'?[{name:'Работа 0',group:'g1'}]:[],total:kind==='works'?101:1,grouped:1,ungrouped:100};},
  unifiedGroupMemberNames:async()=>['Работа 0'],unifiedGroupSave:async(...args)=>{writes.push(['save',...args]);return {revision:8};},unifiedWorkAssign:async(...args)=>{writes.push(['assign',...args]);return {revision:8};},nativeSettingsEdit:async(...args)=>{writes.push(['settings',...args]);return {revision:8};},nativeGroupRename:async(...args)=>{writes.push(['rename',...args]);return {revision:8};},
  chooseSqliteBackupPath:async()=>{pickers.push('backup');return backup;},unifiedClearReports:async(...args)=>{writes.push(['clear',...args]);return {revision:8};},unifiedRenameOrganizations:async(...args)=>{writes.push(['org',...args]);return {revision:8};},chooseGroupsImport:async()=>source,unifiedGroupsPreview:async()=>({hash:'hash',groups:2,works:3}),unifiedGroupsImport:async(...args)=>{writes.push(['import',...args]);return {revision:8};},chooseXlsx:async()=>source,unifiedCatalogPreview:async()=>({hash:'catalog-hash',catalog:3}),unifiedCatalogApply:async(...args)=>{writes.push(['catalog',...args]);return {revision:8};},chooseRestoreBackupPath:async()=>source,nativeRestorePreview:async()=>({verification:'a'.repeat(64),reportCount:2}),chooseRestoreDestination:async()=>{pickers.push('restore');return backup;},nativeRestoreCopy:async(...args)=>{writes.push(['copy',...args]);return {verification:'a'.repeat(64),reportCount:2};},nativeRestoreSchedule:async(...args)=>{writes.push(['schedule',...args]);return {restartRequired:true,reportCount:2};},nativeRestoreCancel:async()=>{writes.push(['cancel']);return true;},nativeBackupSqlite:async(...args)=>{writes.push(['backup',...args]);return 7;}};
 const UI={api,$:id=>nodes[id],el:(tag,text,cls)=>Object.assign(new Node(tag,text),{className:cls}),revision:null,state:{reports:[],settings:{orgNames:['А','Б','В','Г']}},notice:(...x)=>messages.push(x),onSnapshot:fn=>snapshots.push(fn),onView:(view,fn)=>views[view]=fn,onScope:fn=>scopes.push(fn),setPeriodInput:(id,kind,date)=>{nodes[id].value=date;},range:(kind,from,to,source)=>({displayType:kind,from,to,source}),scope:{revision:7,displayType:'day',source:'daily',organizations:['А'],selectedNames:['Only selected'],from:'2024-01-01',to:'2024-01-31'},request:scope=>scope,refresh:async()=>snapshot(8)};
 const sharedWorkspace={state:{mode:'personal',workspace_token:'personal',available:true,pending:false}};
 const window={sharedWorkspace,referenceCalendar,sqlRowScroll:require('./scroll-window-fixture.cjs'),unifiedUI:UI,confirm:text=>{questions.push(text);return confirm;},prompt:(...args)=>{questions.push(args[0]);return prompt;},crypto:{randomUUID:()=> 'new-id'}};
 function snapshot(revision,reports=12,work_group_hierarchy=false,groups){UI.revision=revision;UI.snapshot={revision,reports,work_group_hierarchy,groups};for(const fn of snapshots)fn(UI.snapshot);}
 vm.runInNewContext(fs.readFileSync(path.resolve(__dirname,'../analysis-summary.js'),'utf8'),{window});
 const searchTimers=new Map();
 let nextSearchTimer=0;
 const setTimeout=run=>{const id=++nextSearchTimer;searchTimers.set(id,run);return id;};
 const clearTimeout=id=>searchTimers.delete(id);
 async function finishSearch(){
  for(const [id,run] of searchTimers){searchTimers.delete(id);run();}
  await tick();
 }
 vm.runInNewContext(fs.readFileSync(path.resolve(__dirname,'../unified-confirmation.js'),'utf8'),{window});
 vm.runInNewContext(fs.readFileSync(path.resolve(__dirname,'../unified-management.js'),'utf8'),{window,document:{body},setTimeout,clearTimeout});window.unifiedManagement.init(window.showDesktopConfirmation);window.unifiedManagement.init(window.showDesktopConfirmation);
 return {nodes,body,backupPanel,UI,sharedWorkspace,api,reads,writes,messages,questions,pickers,snapshot,views,scopes,finishSearch,setConfirm:v=>confirm=v,setPrompt:v=>prompt=v,setBackup:v=>backup=v,setSource:v=>source=v,setHandler:fn=>handler=fn};
}
test('no snapshot causes no reads or writes, and search/pagination stay on server',async()=>{const m=mount();await m.nodes.saveGroup.fire();assert.equal(m.writes.length,0);assert.equal(m.reads.length,0);m.snapshot(7);m.views.groups();await tick();m.nodes.workSearch.value='вся база';await m.nodes.workSearch.fire('input');assert.deepEqual(m.reads.at(-1),[7,'works','вся база',null,0,50]);await m.nodes.worksList.scrollWindow.go(1);assert.deepEqual(m.reads.at(-1),[7,'works','вся база',null,50,50]);});
test('empty group list distinguishes initial setup from an unsuccessful search',async()=>{
 const m=mount();
 m.setHandler(()=>({rows:[],total:0,grouped:0,ungrouped:0}));
 m.snapshot(7);m.views.groups();await tick();
 assert.equal(m.nodes.groupSearchCount.textContent,'Групп пока нет');
 m.nodes.groupSearch.value='Ремонт';await m.nodes.groupSearch.fire('input');await m.finishSearch();
 assert.equal(m.nodes.groupSearchCount.textContent,'По запросу групп не найдено');
});
test('catalog search and labelled editor precede the bounded list and keep SQL search on each page',async()=>{
 const m=mount(),panel=m.nodes.groupCatalog;
 const tools=panel.children.find(n=>n.id==='catalogControls'),list=panel.children.find(n=>n.id==='catalogList');
 assert.ok(panel.children.indexOf(tools)<panel.children.indexOf(list));
 const search=panel.querySelectorAll('input').find(n=>n.id==='catalogSearch');
 assert.equal(search.parentNode.tagName,'label');
 assert.equal(panel.querySelectorAll('input').find(n=>n.id==='catalogWorkName').parentNode.tagName,'label');
 m.setHandler((rev,kind,query,group,offset)=>({rows:kind==='catalog_services'?[{handle:'c1',name:'Работа '+offset,members:1,variants:[{handle:'c1',organization:'А'}]}]:[],total:kind==='catalog_services'?101:0}));
 m.snapshot(7);panel.open=true;await panel.fire('toggle');await tick();search.value='Точное название';await search.fire('input');await m.finishSearch();
 assert.deepEqual(m.reads.at(-1),[7,'catalog_services','Точное название',null,0,50]);
 await list.scrollWindow.go(2);assert.deepEqual(m.reads.at(-1),[7,'catalog_services','Точное название',null,100,50]);
});
test('group and catalog searches coalesce typing, discard stale results and cancel on closing the catalog',async()=>{
 const m=mount({groupPanel:true}),panel=m.nodes.groupCatalog;
 const catalog=panel.querySelectorAll('input').find(node=>node.id==='catalogSearch');
 const stale=deferred();
 m.setHandler((_revision,kind,query)=>{
  if(kind==='groups'&&query==='С')return stale.promise;
  return {rows:[],total:0,grouped:0,ungrouped:0};
 });
 m.snapshot(7);m.views.groups();panel.open=true;await panel.fire('toggle');await tick();
 m.nodes.groupSearch.value='С';await m.nodes.groupSearch.fire('input');await m.finishSearch();
 const readsBeforeTyping=m.reads.length;
 for(const query of ['СМ','СМУ','СМУ1','СМУ16']){
  m.nodes.groupSearch.value=query;await m.nodes.groupSearch.fire('input');
  catalog.value=query;await catalog.fire('input');
 }
 stale.resolve({total:1,rows:[{handle:'stale',id:'stale',name:'Устаревшая группа',members:0}]});
 await tick();
 assert.equal(m.reads.length,readsBeforeTyping);
 assert.equal(m.nodes.groupList.children.length,0);
 await m.finishSearch();
 assert.deepEqual(m.reads.slice(readsBeforeTyping),[
  [7,'groups','СМУ16',null,0,50],
  [7,'catalog_services','СМУ16',null,0,50]
 ]);
 const beforeClose=m.reads.length;
 catalog.value='Новый';await catalog.fire('input');
 panel.open=false;await panel.fire('toggle');
 await m.finishSearch();
 assert.equal(m.reads.length,beforeClose);
 panel.open=true;await panel.fire('toggle');await tick();
 assert.deepEqual(m.reads.at(-1),[7,'catalog_services','Новый',null,0,50]);
 const beforeClear=m.reads.length;
 catalog.value='Не отправлять';await catalog.fire('input');
 catalog.value='';await catalog.fire('input');
 await m.finishSearch();
 assert.deepEqual(m.reads.slice(beforeClear),[[7,'catalog_services','',null,0,50]]);
 const beforeLeaving=m.reads.length;
 m.nodes.groupSearch.value='После ухода';await m.nodes.groupSearch.fire('input');
 delete m.nodes.refNative.dataset.panel;
 await m.finishSearch();
 assert.equal(m.reads.length,beforeLeaving);
});
test('catalog validation, cancelled confirmation and failed writes retain the draft; reset clears edit and organization',async()=>{
 const m=mount(),panel=m.nodes.groupCatalog;
 const work=panel.querySelectorAll('input').find(n=>n.id==='catalogWorkName'),org=panel.querySelectorAll('select')[0];
 const save=panel.querySelectorAll('button').find(n=>n.id==='catalogSave'),reset=actionByText(panel,'Отменить');
 const feedback=panel.querySelectorAll('p').find(n=>n.id==='catalogFeedback');
 m.snapshot(7);await actionByText(panel,'Добавить услугу').fire();await save.fire();assert.equal(m.writes.length,0);assert.match(m.messages.at(-1)[0],/Введите название/);assert.equal(feedback.hidden,false);assert.match(feedback.textContent,/Введите название/);
 work.value='  Новая услуга  ';org.value='А';m.setConfirm(false);await save.fire();assert.equal(m.writes.length,0);assert.equal(work.value,'  Новая услуга  ');assert.equal(org.value,'А');
 m.setConfirm(true);const original=m.api.nativeSettingsEdit;m.api.nativeSettingsEdit=async()=>{throw Error('storage failure');};await save.fire();
 assert.equal(m.writes.length,0);assert.equal(work.value,'  Новая услуга  ');assert.equal(org.value,'А');assert.match(m.messages.at(-1)[0],/storage failure/);assert.equal(feedback.hidden,false);assert.match(feedback.textContent,/storage failure/);
 await reset.fire();assert.equal(work.value,'');assert.equal(org.value,'');assert.equal(panel.querySelectorAll('button').find(n=>n.id==='catalogAdd').focused,true);assert.equal(feedback.hidden,true);
 m.setHandler((rev,kind)=>({rows:kind==='catalog_services'?[{handle:'c1',name:'Existing',members:1,variants:[{handle:'c1',organization:'А'}]}]:[],total:kind==='catalog_services'?1:0}));
 panel.open=true;await panel.fire('toggle');await tick();await actionByText(panel,'Изменить').fire();assert.equal(work.value,'Existing');assert.equal(org.value,'А');
 await reset.fire();await panel.querySelectorAll('button').find(n=>n.id==='catalogAdd').fire();work.value='После сброса';org.value='Б';m.api.nativeSettingsEdit=original;await save.fire();
 assert.deepEqual(JSON.parse(JSON.stringify(m.writes.at(-1))),['settings',7,{kind:'create_catalog',work:'После сброса',organization:'Б'}]);assert.equal(work.value,'');assert.equal(org.value,'');assert.equal(feedback.hidden,false);assert.equal(feedback.dataset.kind,'success');assert.match(feedback.textContent,/Услуга сохранена/);
});
test('catalog name and organization cannot change during the asynchronous save confirmation',async()=>{
 const m=mount(),panel=m.nodes.groupCatalog; m.snapshot(7);
 await actionByText(panel,'Добавить услугу').fire();const work=panel.querySelectorAll('input').find(n=>n.id==='catalogWorkName'),org=panel.querySelectorAll('select')[0];work.value='Черновик';org.value='А';
 const answer=deferred();m.setConfirm(answer.promise);const pending=panel.querySelectorAll('button').find(n=>n.id==='catalogSave').fire();await tick();
 assert.equal(work.disabled,true);assert.equal(org.disabled,true);await actionByText(panel,'Отменить').fire();assert.equal(work.value,'Черновик');
 answer.resolve(false);await pending;assert.equal(work.disabled,false);assert.equal(org.disabled,false);assert.equal(work.value,'Черновик');assert.equal(org.value,'А');assert.equal(m.writes.length,0);
});
test('catalog committed before refresh failure stays saved and requires refreshing before another write',async()=>{
 const m=mount(),panel=m.nodes.groupCatalog;m.snapshot(7);m.UI.refresh=async()=>{throw Error('refresh failure');};await actionByText(panel,'Добавить услугу').fire();
 const work=panel.querySelectorAll('input').find(n=>n.id==='catalogWorkName'),save=panel.querySelectorAll('button').find(n=>n.id==='catalogSave');work.value='Сохранённая услуга';await save.fire();
 const feedback=panel.querySelectorAll('p').find(n=>n.id==='catalogFeedback');assert.equal(m.writes.length,1);assert.match(feedback.textContent,/Услуга сохранена.*Обновите данные/);assert.equal(feedback.dataset.kind,'warning');assert.equal(save.disabled,true);
 await save.fire();assert.equal(m.writes.length,1);
});
test('selected works survive pages and search and save through one atomic API',async()=>{const m=mount();m.snapshot(7);m.views.groups();await tick();const check=m.nodes.worksList.children[1].children[0];check.checked=true;await check.fire('change');await m.nodes.worksList.scrollWindow.go(1);const other=m.nodes.worksList.children[1].children[0];other.checked=true;await other.fire('change');m.nodes.workSearch.value='unknown';await m.nodes.workSearch.fire('input');m.nodes.groupName.value='Новая';await m.nodes.saveGroup.fire();assert.deepEqual(JSON.parse(JSON.stringify(m.writes)),[['save',7,null,'new-id','Новая',['Работа 0','Работа 50']]]);});
test('deferred stale pages cannot resurrect rows after snapshot invalidation',async()=>{const m=mount();let resolve;m.setHandler((r,kind)=>kind==='works'?new Promise(done=>resolve=done):({rows:[],total:0}));m.snapshot(7);m.views.groups();await tick();m.snapshot(null);resolve({rows:[{name:'stale'}],total:1});await tick();assert.equal(m.nodes.worksList.children.length,0);assert.equal(m.nodes.workNext.disabled,true);});
test('moving a member uses the Group picker and cannot assign from a stale dialog',async()=>{
 const m=mount();m.snapshot(7);m.views.groups();await tick();const group=m.nodes.groupList.children[0];group.open=true;await group.fire('toggle');await tick();
 const assignment=actionByText(group.children[2],'Переместить');
 const opening=assignment.fire();await tick();
 const picker=m.body.querySelectorAll('dialog').find(n=>n.id==='groupPickerDialog');
 assert.equal(picker.open,true);
 await actionByText(picker,'Без группы').fire();assert.equal(m.writes.length,0);
 await actionByText(picker,'Перенести').fire();await opening;
 assert.deepEqual(m.writes[0],['assign',7,'Работа 0',null]);
 await assignment.fire();assert.equal(m.writes.length,1);
});
test('group picker returns focus on Escape and selecting the current group does not write',async()=>{
 const m=mount();m.snapshot(7);m.views.groups();await tick();
 const group=m.nodes.groupList.children[0];group.open=true;await group.fire('toggle');
 const assignment=actionByText(group.children[2],'Переместить');
 for(const action of ['cancel','escape','current']){
  assignment.focused=false;
  const opening=assignment.fire();await tick();
  const picker=m.body.querySelectorAll('dialog').find(n=>n.id==='groupPickerDialog');
  const search=picker.querySelectorAll('input')[0];
  assert.equal(search.focused,true);
  const beforeClose=m.reads.length;
  if(action==='cancel')await picker.fire('cancel');
  else if(action==='escape'){
   search.value='Север';await search.fire('input');
   await picker.fire('keydown',{key:'Escape'});
   await m.finishSearch();
   assert.equal(m.reads.length,beforeClose);
  }
  else {await actionByText(picker,'Группа').fire();await actionByText(picker,'Перенести').fire();}
  await opening;
  assert.equal(assignment.focused,true);
  assert.equal(m.writes.length,0);
 }
});
test('confirmed group move focuses the refreshed group or the group search if it disappeared',async()=>{
 for(const survives of [true,false]){
  const m=mount();m.snapshot(7);m.views.groups();await tick();
  const group=m.nodes.groupList.children[0];group.open=true;await group.fire('toggle');
  const assignment=actionByText(group.children[2],'Переместить'),refresh=m.UI.refresh;
  m.UI.refresh=async()=>{
   assignment.isConnected=false;
   if(!survives)m.setHandler(()=>({rows:[],total:0,grouped:0}));
   await refresh();
  };
  const opening=assignment.fire();await tick();
  const picker=m.body.querySelectorAll('dialog').find(n=>n.id==='groupPickerDialog');
  await actionByText(picker,'Без группы').fire();assert.equal(m.writes.length,0);
  await actionByText(picker,'Перенести').fire();await opening;
  assert.equal(m.writes.length,1);
  if(survives)assert.equal(m.nodes.groupList.children[0].children[0].focused,true);
  else assert.equal(m.nodes.groupSearch.focused,true);
 }
});
test('expanded groups load one member page on demand and reuse loaded rows when reopened',async()=>{
 const m=mount();
 m.setHandler((_rev,kind,_query,_group,offset,limit)=>{
  if(kind==='groups')return {total:1,rows:[{name:'Group',handle:'g0',id:'id0',members:101}]};
  if(kind==='members')return {total:101,rows:Array.from({length:Math.min(101-offset,limit)},(_,i)=>({name:'Work '+(offset+i),group:'g0'}))};
  return {total:210,grouped:101,ungrouped:109,rows:[{name:'Work 0'}]};
 });
 m.snapshot(7);m.views.groups();await tick();
 assert.equal(m.nodes.groupCoverage.parentNode,m.nodes.groupList.parentNode);
 assert.equal(m.nodes.groupSearchCount.parentNode.className,'group-result-counts');
 assert.equal(m.nodes.groupSearchCount.className,m.nodes.groupCoverage.className);
 assert.match(m.nodes.groupCoverage.textContent,/101/);
 const group=m.nodes.groupList.children[0],members=group.children[2],before=m.reads.length;
 group.open=true;await group.fire('toggle');await tick();
 const rows=()=>members.children.filter(row=>row.className==='group-member');
 const more=actionByText(members,'Показать ещё работы');
 assert.deepEqual(m.reads.slice(before),[[7,'members','','g0',0,50]]);
 assert.equal(rows().length,50);
 assert.equal(more.hidden,false);
 group.open=false;await group.fire('toggle');group.open=true;await group.fire('toggle');
 assert.equal(m.reads.length,before+1);
 await Promise.all([more.fire(),more.fire()]);
 assert.equal(rows().length,100);
 await more.fire();
 assert.equal(more.hidden,true);
 assert.deepEqual(rows().map(row=>row.children[0].textContent),Array.from({length:101},(_,i)=>'Work '+i));
 assert.deepEqual(m.reads.slice(before),[[7,'members','','g0',0,50],[7,'members','','g0',50,50],[7,'members','','g0',100,50]]);
 assert.equal(members.children.filter(row=>row.className==='group-member').length,101);
 assert.equal(members.scrollWindow,undefined);
 assert.equal(members.querySelectorAll('button').filter(row=>row.textContent==='Переместить').length,101);
 assert.equal(members.querySelectorAll('input').length,0);
});
test('group picker searches across SQLite pages and applies only an explicit choice',async()=>{
 const m=mount();m.setHandler((_rev,kind,query,_group,offset)=>{
  if(kind==='groups')return query==='Север'?{total:1,rows:[{name:'Север',handle:'g51',id:'id51',members:1}]}:{total:60,rows:Array.from({length:Math.min(50,60-offset)},(_,i)=>({name:'Group '+(offset+i),handle:'g'+(offset+i),id:'id'+(offset+i),members:1}))};
  return {total:1,grouped:1,ungrouped:0,rows:[{name:'A',group:'g0'}]};
 });
 m.snapshot(7);m.views.groups();await tick();const group=m.nodes.groupList.children[0];group.open=true;await group.fire('toggle');await tick();
 const opening=actionByText(group.children[2],'Переместить').fire();await tick();
 const picker=m.body.querySelectorAll('dialog').find(n=>n.id==='groupPickerDialog');
 const search=picker.querySelectorAll('input')[0];
 await actionByText(picker,'Показать ещё').fire();
 assert.deepEqual(m.reads.at(-1),[7,'groups','',null,50,50]);
 const beforeSearch=m.reads.length;
 search.value='Се';await search.fire('input');
 search.value='Север';await search.fire('input');
 assert.equal(m.reads.length,beforeSearch);
 await m.finishSearch();
 assert.equal(m.reads.length,beforeSearch+1);
 assert.deepEqual(m.reads.at(-1),[7,'groups','Север',null,0,50]);
 assert.equal(m.writes.length,0);
 await actionByText(picker,'Север').fire();assert.equal(m.writes.length,0);
 await actionByText(picker,'Перенести').fire();await opening;
 assert.deepEqual(m.writes[0],['assign',7,'A','g51']);
});
test('editing and audit share one visible search and result list',async()=>{
 const m=mount();
 m.api.unifiedGroupAuditPage=async()=>({rows:[{key:'work:a',name:'Работа А',group:'g1',active:true}],total:1,coverage:{complete:true}});
 m.snapshot(7);m.views.groups();await tick();
 assert.equal(m.nodes.groupEditor.hidden,true);
 await m.nodes.createGroup.fire();await tick();
 assert.equal(m.nodes.groupEditor.hidden,false);
 assert.equal(m.nodes.groupEditor.open,true);
 m.nodes.groupAuditPanel.open=true;await m.nodes.groupAuditPanel.fire('toggle');await tick();
 assert.equal(m.nodes.groupEditor.open,false);
 assert.equal(m.nodes.groupEditor.hidden,true);
 assert.equal(m.nodes.worksList.parentNode,m.nodes.groupAuditResults);
 assert.ok(m.nodes.groupAuditPanel.querySelectorAll('input').includes(m.nodes.workSearch));
 assert.ok(!m.nodes.groupEditor.querySelectorAll('input').includes(m.nodes.workSearch));
 const opening=actionByText(m.nodes.worksList,'Переместить').fire();await tick();
 const picker=m.body.querySelectorAll('dialog').find(n=>n.id==='groupPickerDialog');
 assert.ok(picker);
 await actionByText(picker,'Отмена').fire();await opening;
 await m.nodes.createGroup.fire();await tick();
 assert.equal(m.nodes.groupAuditPanel.open,false);
 assert.equal(m.nodes.groupEditor.hidden,false);
 assert.notEqual(m.nodes.worksList.parentNode,m.nodes.groupAuditResults);
 assert.ok(m.nodes.groupEditor.querySelectorAll('input').includes(m.nodes.workSearch));
 m.nodes.groupEditor.open=false;await m.nodes.groupEditor.fire('toggle');
 assert.equal(m.nodes.groupEditor.hidden,true);
 assert.equal(m.nodes.createGroup.focused,true);
 assert.equal(m.writes.length,0);
});
test('a member page finishing while the group is collapsed is available when it reopens',async()=>{
 const m=mount();
 let resolve;
 m.setHandler((revision,kind,query,handle,offset,limit)=>{
  if(kind==='groups')return {rows:[{handle:'g1',id:'group-1',name:'Группа',members:51}],total:1};
  if(kind==='members'&&offset)return new Promise(done=>{resolve=done;});
  if(kind==='members')return {rows:Array.from({length:limit},(_,i)=>({name:'Работа '+i,group:'g1'})),total:51};
  return {rows:[],total:0};
 });
 m.snapshot(7);m.views.groups();await tick();
 const group=m.nodes.groupList.children[0],members=group.children[2];
 const status=members.children[0],more=actionByText(members,'Показать ещё работы');
 group.open=true;await group.fire('toggle');
 const pending=more.fire();
 group.open=false;await group.fire('toggle');
 resolve({rows:[{name:'Последняя работа',group:'g1'}],total:51});
 await pending;
 group.open=true;await group.fire('toggle');
 assert.equal(status.hidden,true);
 assert.equal(more.hidden,true);
 assert.equal(members.querySelectorAll('span').at(-1).textContent,'Последняя работа');
 assert.equal(m.reads.filter(args=>args[1]==='members').length,2);
});
test('closing an existing group editor returns focus to its edit button',async()=>{
 const m=mount();m.snapshot(7);m.views.groups();await tick();
 const edit=actionByText(m.nodes.groupList,'Изменить состав');
 await edit.fire();
 assert.equal(m.nodes.groupEditor.hidden,false);
 m.nodes.groupEditor.open=false;await m.nodes.groupEditor.fire('toggle');
 assert.equal(edit.focused,true);
 assert.deepEqual(m.writes,[]);
});
test('the editor loads a large group selection once and shows progress before it arrives',async()=>{
 const m=mount(),names=Array.from({length:10000},(_,i)=>'Работа '+i),calls=[];
 let resolve;
 m.api.unifiedGroupMemberNames=(...args)=>{
  calls.push(args);
  return new Promise(done=>{resolve=done;});
 };
 m.snapshot(7);m.views.groups();await tick();
 const edit=actionByText(m.nodes.groupList,'Изменить состав');
 const status=edit.parentNode.children.find(node=>node.role==='status');
 const readsBefore=m.reads.length,pending=edit.fire();
 assert.equal(status.hidden,false);
 assert.match(status.textContent,/Загрузка состава/);
 assert.equal(m.nodes.groupEditor.hidden,true);
 resolve(names);
 await pending;
 assert.deepEqual(calls,[[7,'g1']]);
 assert.deepEqual(m.reads.slice(readsBefore).map(args=>args[1]),['works']);
 assert.equal(status.hidden,true);
 assert.equal(m.nodes.groupEditor.hidden,false);
 assert.equal(m.nodes.worksList.children[1].children[0].checked,true);
 await m.nodes.saveGroup.fire();
 assert.deepEqual(Array.from(m.writes[0][5]),names);
});
test('failure to open a group editor leaves the active audit results intact',async()=>{
 const m=mount();
 m.api.unifiedGroupAuditPage=async()=>({rows:[{key:'work:a',name:'Проверенная работа',group:'g1',active:true}],total:101});
 m.snapshot(7);m.views.groups();await tick();
 m.nodes.groupAuditPanel.open=true;await m.nodes.groupAuditPanel.fire('toggle');
 const original=m.nodes.worksList.children[0],pager=m.nodes.worksList.scrollWindow;
 m.api.unifiedGroupMemberNames=async()=>{throw Error('Не удалось прочитать состав');};
 await actionByText(m.nodes.groupList,'Изменить состав').fire();
 assert.equal(m.nodes.worksList.children[0],original);
 assert.equal(m.nodes.worksList.scrollWindow,pager);
 assert.equal(m.nodes.groupAuditPanel.open,true);
 assert.equal(m.nodes.groupEditor.open,false);
 assert.match(m.messages.at(-1)[0],/Не удалось прочитать состав/);
});
function clearDialog(m){return m.body.querySelectorAll('dialog').find(n=>n.id==='clearReportsDialog');}
async function confirmClear(m){
 const action=m.nodes.clearReports.fire();
 await actionByText(clearDialog(m),'Удалить отчёты').fire();
 await action;
}
test('clear dialog shows the selected personal database and actual whole-database count',async()=>{
 const m=mount();m.snapshot(7,15);
 const action=m.nodes.clearReports.fire(),dialog=clearDialog(m);
 assert.equal(dialog.open,true);
 assert.equal(actionByText(dialog,'Отмена').focused,true);
 assert.match(dialog.querySelectorAll('p').map(x=>x.textContent).join(' '),/Личная база.*15.*Группы останутся/);
 assert.equal(m.writes.length,0);
 await actionByText(dialog,'Отмена').fire();await action;
 assert.equal(m.writes.length,0);assert.equal(m.nodes.clearReports.focused,true);
 await confirmClear(m);assert.deepEqual(m.writes,[['clear',7]]);assert.deepEqual(m.pickers,[]);
});
test('organization form tracks edits, reverting, a failed write and a successful retry',async()=>{
 const m=mount();m.snapshot(7);
 const fields=m.nodes.organizationFields,save=m.nodes.saveOrganizations,status=m.nodes.organizationSaveStatus;
 const edit=value=>{fields.querySelectorAll('input')[0].value=value;fields.fire('input');};
 assert.equal(save.disabled,true);edit('АА');assert.equal(save.disabled,false);assert.equal(status.textContent,'Есть несохранённые изменения');
 edit('А');assert.equal(save.disabled,true);assert.equal(status.textContent,'');
 edit('АА');m.setBackup('/org-backup.sqlite3');
 m.api.unifiedRenameOrganizations=async()=>{throw Error('Нет доступа');};
 await save.fire();assert.equal(fields.querySelectorAll('input')[0].value,'АА');assert.equal(save.disabled,false);
 m.api.unifiedRenameOrganizations=async(_revision,names)=>{m.UI.state.settings.orgNames=names;};
 await save.fire();assert.equal(status.textContent,'Названия сохранены');assert.equal(save.disabled,true);
 m.views.storage();assert.equal(fields.querySelectorAll('input')[0].value,'АА');assert.equal(save.disabled,true);
});
test('organization rename validates exactly four names and backs up before native mutation',async()=>{const m=mount();m.snapshot(7);const inputs=m.nodes.organizationFields.querySelectorAll('input');inputs[0].value='Б';await m.nodes.saveOrganizations.fire();assert.equal(m.writes.length,0);assert.equal(m.messages.at(-1)[1],true);inputs[0].value='АА';m.setBackup('/org-backup.sqlite3');await m.nodes.saveOrganizations.fire();assert.deepEqual(JSON.parse(JSON.stringify(m.writes)),[['org',7,['АА','Б','В','Г'],'/org-backup.sqlite3']]);assert.equal(m.UI.state.reports.length,0);});
test('both A/B modes require confirmation and a backup path for organization rename',async()=>{
 for(const capabilities of [{mode:'personal',personal_excel:true},{mode:'shared',report_parts:true}]){
  const m=mount();m.snapshot(7);
  m.sharedWorkspace.state={...m.sharedWorkspace.state,...capabilities};
  const input=m.nodes.organizationFields.querySelectorAll('input')[0];
  input.value='Новое подразделение';
  await m.nodes.organizationFields.fire('input');
  m.setConfirm(false);
  await m.nodes.saveOrganizations.fire();
  assert.match(m.questions[0],/резервная копия SQLite/);
  assert.equal(m.pickers.length,0);
  assert.equal(m.writes.length,0);
  m.setConfirm(true);
  await m.nodes.saveOrganizations.fire();
  assert.equal(m.writes.length,0);
  m.setBackup('/before-organization-rename.sqlite3');
  await m.nodes.saveOrganizations.fire();
  assert.deepEqual(JSON.parse(JSON.stringify(m.writes)),[
   ['org',7,['Новое подразделение','Б','В','Г'],'/before-organization-rename.sqlite3']
  ]);
 }
});
test('organization rename refuses a changed workspace while the backup picker is open',async()=>{
 const m=mount();m.snapshot(7);
 const fields=m.nodes.organizationFields, input=fields.querySelectorAll('input')[0];
 input.value='Новое подразделение';
 await fields.fire('input');
 let complete;
 m.api.chooseSqliteBackupPath=()=>new Promise(resolve=>{complete=resolve;});
 const pending=m.nodes.saveOrganizations.fire();
 await tick();
 m.sharedWorkspace.state={...m.sharedWorkspace.state,workspace_token:'another-database'};
 complete('/backup.sqlite3');
 await pending;
 assert.equal(m.writes.length,0);
 assert.match(m.messages.at(-1)[0],/База изменилась/);
});
test('group file import is previewed and hash-confirmed; cancelled picker and denial never write',async()=>{const m=mount();m.snapshot(7);await m.nodes.importGroups.fire();assert.equal(m.writes.length,0);m.setSource('/groups.json');m.setConfirm(false);await m.nodes.importGroups.fire();assert.equal(m.writes.length,0);m.setConfirm(true);await m.nodes.importGroups.fire();assert.deepEqual(m.writes,[['import',7,'/groups.json','hash',true]]);});

test('audit uses whole-name SQL query, custom dates, scoped coverage and never moves unused group labels',async()=>{
 const m=mount(),calls=[];
 m.api.unifiedGroupAuditPage=async(...args)=>{
  calls.push(args);
  return {rows:args[1]==='unused'?[{key:'group:one',name:'Unused group',group:'9007199254740999',members:2,active:null}]:[],
   total:1,coverage:{complete:false,periods:2,missing:1}};
 };
 m.snapshot(7);for(const fn of m.scopes)fn(m.UI.scope);
 m.nodes.groupAuditFrom.value='2024-01-02';m.nodes.groupAuditTo.value='2024-01-20';m.nodes.workSearch.value='all search';
 m.nodes.groupAuditPanel.open=true;await m.nodes.groupAuditPanel.fire('toggle');await tick();
 const groups=()=>actionByText(m.nodes.worksList,'Группы без выполнений');
 await groups().fire();
 assert.deepEqual(JSON.parse(JSON.stringify(calls.at(-1))),[{revision:7,displayType:'day',source:'daily',organizations:['А'],selectedNames:[],selectedKeys:[],allNames:true,from:'2024-01-02',to:'2024-01-20'},'unused','all search',0,50]);
 assert.equal(groups()['aria-pressed'],'true');
 assert.equal(actionByText(m.nodes.worksList,'Открыть группу').parentNode.tagName,'td');
 assert.equal(m.nodes.worksList.querySelectorAll('input').length,0);
 assert.match(m.nodes.groupAuditCoverage.children.map(node=>node.textContent).join(' '),/Неполные данные/);
 await groups().fire();assert.equal(calls.at(-1)[1],'all');
});

test('successful mutation followed by refresh failure clears stale rows and prevents duplicate writes',async()=>{const m=mount();m.snapshot(7);m.views.groups();await tick();m.UI.refresh=async()=>{throw Error('read failure');};m.setBackup('/safe.sqlite3');await confirmClear(m);assert.equal(m.writes.length,1);assert.equal(m.nodes.groupList.children.length,0);await m.nodes.clearReports.fire();assert.equal(m.writes.length,1);assert.match(m.messages.at(-1)[0],/Отчёты удалены.*Не удалось обновить/);});

function deferred(){let resolve,reject;const promise=new Promise((yes,no)=>{resolve=yes;reject=no;});return {promise,resolve,reject};}
function actionByText(root,text){const action=root.querySelectorAll('button').find(n=>n.textContent===text);assert.ok(action,'Missing action: '+text);return action;}
test('shared clear names scope and folder, cancellation, Escape and close never write',async()=>{
 const m=mount();m.snapshot(7,23);m.sharedWorkspace.state={mode:'shared',folder:'//server/reports',workspace_token:'shared-A',available:true,pending:false};
 for(const method of ['cancel','escape','close']){
  const action=m.nodes.clearReports.fire(),dialog=clearDialog(m),text=dialog.querySelectorAll('p').map(x=>x.textContent).join(' ');
  assert.match(text,/Общая база/);assert.match(text,/server\/reports/);assert.match(text,/23/);assert.match(text,/всех пользователей/);
  assert.equal(m.nodes.clearReports.disabled,true);await m.nodes.clearReports.fire();assert.equal(clearDialog(m),dialog);
  if(method==='escape')await dialog.fire('cancel');
  else if(method==='cancel')await actionByText(dialog,'Отмена').fire();
  else await dialog.querySelectorAll('button').find(b=>b['aria-label']==='Закрыть').fire();
  await action;
  assert.equal(m.nodes.clearReports.focused,true);assert.equal(m.nodes.clearReports.disabled,false);assert.equal(clearDialog(m),undefined);assert.equal(m.writes.length,0);
 }
 await confirmClear(m);assert.deepEqual(m.writes,[['clear',7]]);assert.deepEqual(m.pickers,[]);
});
test('clear rejects a stale snapshot and a switch to a different workspace with the same revision',async()=>{
 const m=mount();m.snapshot(7);
 let pending=m.nodes.clearReports.fire();m.snapshot(8);await actionByText(clearDialog(m),'Удалить отчёты').fire();await pending;
 assert.match(m.messages.at(-1)[0],/База изменилась/);assert.equal(m.writes.length,0);
 pending=m.nodes.clearReports.fire();m.sharedWorkspace.state={...m.sharedWorkspace.state,workspace_token:'other'};
 await actionByText(clearDialog(m),'Удалить отчёты').fire();await pending;
 assert.match(m.messages.at(-1)[0],/База изменилась/);assert.equal(m.writes.length,0);assert.equal(m.nodes.clearReports.disabled,false);
});
test('clear refuses unknown or empty counts and a dialog that fails to open',async()=>{
 const m=mount();
 for(const n of [null,0,NaN,-1]){m.snapshot(7,n);await m.nodes.clearReports.fire();assert.equal(clearDialog(m),undefined);assert.equal(m.writes.length,0);}
 m.snapshot(7);const original=Node.prototype.showModal;
 try{Node.prototype.showModal=()=>{throw Error('dialog unavailable');};await m.nodes.clearReports.fire();}finally{Node.prototype.showModal=original;}
 assert.match(m.messages.at(-1)[0],/dialog unavailable/);assert.equal(clearDialog(m),undefined);assert.equal(m.nodes.clearReports.disabled,false);assert.deepEqual(m.writes,[]);
});
test('group rename inside an open workspace discards Cancel and Escape, restores the trigger and reopens',async()=>{
 const m=mount();m.snapshot(7);m.views.groups();await tick();
 const workspace=new Node('dialog');workspace.open=true;m.body.append(workspace);workspace.append(m.nodes.groupList.parentNode);
 const rename=actionByText(m.nodes.groupList,'Переименовать');
 assert.deepEqual(rename.parentNode.children.filter(node=>node.tagName==='button').map(node=>node.textContent),
  ['Изменить состав','Создать подгруппу','Переименовать','Переместить','Удалить']);
 assert.equal(rename.dataset.groupRename,'group-1');
 for(const method of ['cancel','escape']){
  rename.focused=false;const action=rename.fire();await tick();
  const dialog=workspace.querySelectorAll('dialog').find(n=>n.id==='groupRenameDialog');
  assert.equal(dialog.open,true);const input=dialog.querySelectorAll('input')[0];
  assert.equal(input.value,'Группа');assert.equal(input.focused,true);assert.equal(input.parentNode.tagName,'label');
  assert.equal(actionByText(dialog,'Сохранить').className,'button primary');input.value='Черновик';
  if(method==='cancel')await actionByText(dialog,'Отмена').fire();else await dialog.fire('cancel');
  await action;assert.equal(dialog.isConnected,false);assert.equal(workspace.open,true);
  assert.equal(rename.focused,true);assert.equal(rename.disabled,false);assert.equal(m.writes.length,0);
 }
});
test('group rename submits a trimmed name once and rejects a stale revision before writing',async()=>{
 const m=mount();m.snapshot(7);m.views.groups();await tick();
 let rename=actionByText(m.nodes.groupList,'Переименовать');const stale=rename.fire();await tick();
 let dialog=m.body.querySelectorAll('dialog')[0];dialog.querySelectorAll('input')[0].value='Устарело';
 m.snapshot(8);dialog.querySelectorAll('form')[0].fire('submit');await stale;
 assert.equal(m.writes.length,0);assert.match(m.messages.at(-1)[0],/База изменилась/);
 await tick();rename=actionByText(m.nodes.groupList,'Переименовать');const accepted=rename.fire();await tick();
 dialog=m.body.querySelectorAll('dialog')[0];const input=dialog.querySelectorAll('input')[0],form=dialog.querySelectorAll('form')[0];
 assert.equal(actionByText(dialog,'Сохранить').type,'submit');
 input.value='   ';form.fire('submit');assert.equal(dialog.open,true);assert.equal(m.writes.length,0);
 input.value=' New name ';form.fire('submit');await accepted;
 assert.deepEqual(m.writes,[['rename',8,'g1','New name']]);assert.equal(m.body.querySelectorAll('dialog').length,0);
});
test('all management destructive confirmations await native false promises',async()=>{
 for(const name of ['delete group','save catalog','delete catalog','import groups','import catalog','rename organizations']){
  const m=mount();m.snapshot(7);m.views.groups();await tick();m.setBackup('/safe.sqlite3');m.setSource('/source');
  let action;
  if(name==='delete group')action=actionByText(m.nodes.groupList,'Удалить');
  if(name==='save catalog'){await actionByText(m.nodes.groupCatalog,'Добавить услугу').fire();const field=m.nodes.groupCatalog.querySelectorAll('input').find(n=>n.placeholder==='Название услуги');field.value='Service';action=m.nodes.groupCatalog.querySelectorAll('button').find(n=>n.id==='catalogSave');}
  if(name==='delete catalog'){m.setHandler((r,kind)=>({rows:kind==='catalog_services'?[{handle:'c1',name:'Service',members:1,variants:[{handle:'c1',organization:'А'}]}]:[],total:kind==='catalog_services'?1:0}));m.nodes.groupCatalog.open=true;await m.nodes.groupCatalog.fire('toggle');await tick();action=actionByText(m.nodes.groupCatalog,'Удалить');}
  if(name==='import groups')action=m.nodes.importGroups;
  if(name==='import catalog')action=m.nodes.catalogFile;
  if(name==='rename organizations'){m.nodes.organizationFields.querySelectorAll('input')[0].value='Новое название';action=m.nodes.saveOrganizations;}
  const answer=deferred();m.setConfirm(answer.promise);const pending=action.fire();await tick();assert.equal(m.questions.length,1,name);assert.equal(m.writes.length,0,name+' wrote before answer');assert.equal(m.pickers.length,0,name+' opened destination before answer');answer.resolve(false);await pending;assert.equal(m.writes.length,0,name+' ignored denial');assert.equal(m.pickers.length,0,name+' opened destination after denial');
 }
});

test('audit export captures the filter for all pages and rejects a stale destination choice',async()=>{
 const m=mount(),writes=[];m.api.unifiedGroupAuditPage=async()=>({rows:[],total:64,coverage:{complete:false}});
 m.api.chooseCsvPath=async()=>'/tmp/audit.csv';m.api.unifiedGroupAuditCsv=async(...args)=>writes.push(args);
 m.snapshot(7);for(const fn of m.scopes)fn(m.UI.scope);
 m.nodes.workSearch.value='игла';
 m.nodes.groupAuditPanel.open=true;await m.nodes.groupAuditPanel.fire('toggle');await tick();
 await actionByText(m.nodes.worksList,'Группы без выполнений').fire();
 await actionByText(m.nodes.groupAuditPanel,'Скачать CSV').fire();
 assert.equal(writes[0][0].from,m.UI.scope.from);assert.deepEqual(writes[0].slice(1),['unused','игла','/tmp/audit.csv']);
 const picker=deferred();m.api.chooseCsvPath=()=>picker.promise;
 const opened=actionByText(m.nodes.groupAuditPanel,'Скачать CSV').fire();
 m.snapshot(8);picker.resolve('/tmp/stale.csv');await opened;assert.equal(writes.length,1);
});

test('an open audit without a valid period explains the selection and never requests SQL or CSV',async()=>{
 const m=mount();let reads=0;m.api.unifiedGroupAuditPage=async()=>{reads++;throw Error('should not read');};
 m.UI.scope=null;m.snapshot(7);for(const fn of m.scopes)fn(null);m.views.groups();m.nodes.groupAuditPanel.open=true;
 await m.nodes.groupAuditPanel.fire('toggle');await m.nodes.workSearch.fire('input');await tick();
 assert.equal(reads,0);assert.equal(m.nodes.groupAuditCoverage.textContent,'Выберите корректный период в аналитике.');
 assert.equal(m.nodes.groupAuditPage.textContent,'');assert.equal(m.nodes.groupAuditPrev.disabled,true);
 assert.equal(m.nodes.groupAuditNext.disabled,true);assert.equal(m.nodes.worksList.children.length,0);
 assert.equal(m.messages.length,0);
});

test('bulk selection spans search pages, and deletion confirms the active workspace', async()=>{
 const m=mount();
 const groups=Array.from({length:52},(_,i)=>({handle:String(i+1),id:'g'+i,name:'Ремонт '+i,members:0}));
 groups.push({handle:'53',id:'other',name:'Монтаж',members:0});
 m.setHandler((revision,kind,query,group,offset,limit)=>{
  const rows=kind==='groups'?groups.filter(item=>item.name.includes(query)):[];
  return {rows:rows.slice(offset,offset+limit),total:rows.length,grouped:0};
 });
 m.api.unifiedGroupsDelete=async(...args)=>{m.writes.push(['groups',...JSON.parse(JSON.stringify(args))]);return {revision:8};};
 m.sharedWorkspace.state={mode:'shared',folder:'//team/data',workspace_token:'shared',available:true};
 m.snapshot(7);m.views.groups();await tick();
 await actionByText(m.body,'Выбрать группы для удаления').fire();
 m.nodes.groupSearch.value='Ремонт';await m.nodes.groupSearch.fire('input');await m.finishSearch();
 await actionByText(m.body,'Выбрать все найденные (52)').fire();
 await m.nodes.groupList.scrollWindow.go(1);
 assert.equal(m.nodes.groupList.querySelectorAll('input').length,2);
 assert.ok(m.nodes.groupList.querySelectorAll('input').every(item=>item.checked));
 m.setConfirm(false);await actionByText(m.body,'Удалить выбранные').fire();
 assert.equal(m.writes.length,0);
 assert.match(m.questions.at(-1),/Общая база · \/\/team\/data.*52/s);
 m.setConfirm(true);await actionByText(m.body,'Удалить выбранные').fire();
 assert.deepEqual(m.writes,[['groups',7,groups.slice(0,52).map(item=>item.handle),52,null]]);
});

test('clear all counts the entire workspace and skips the backup picker after confirmation', async()=>{
 const m=mount();
 m.api.unifiedGroupsDelete=async(...args)=>{m.writes.push(args);return {revision:8};};
 m.snapshot(7);m.views.groups();await tick();
 m.nodes.groupSearch.value='поиск';await m.nodes.groupSearch.fire('input');await m.finishSearch();
 await actionByText(m.body,'Удалить все группы…').fire();
 assert.equal(m.pickers.length,0);
 assert.equal(m.questions.length,1);
 assert.match(m.questions[0],/Личная база.*Очистить весь список групп.*Удаляемых групп: 1/s);
 assert.deepEqual(m.writes,[[7,null,1,null]]);
});

test('work group tree requests nested pages and offers explicit choices for descendants',async()=>{
 const m=mount();
 m.setHandler((revision,kind,query,parent,offset)=>{
  const rows=kind==='group_tree'?(parent?[{handle:'child',id:'child-id',name:'Подгруппа',children:0,members:0,group:'root'}]:
   [{handle:'root',id:'root-id',name:'Родитель',children:1,members:0}]):[];
  return {rows,total:rows.length,hierarchy:true};
 });
 m.api.unifiedGroupTreeEdit=async(...args)=>{m.writes.push(JSON.parse(JSON.stringify(args)));return {revision:8};};
 m.snapshot(7,12,true);m.views.groups();await tick();
 const parent=m.nodes.groupList.children[0];
 parent.open=true;await parent.fire('toggle');await tick();
 assert.ok(m.reads.some(args=>args[1]==='group_tree'&&args[3]==='root'));
 let pending=actionByText(parent,'Удалить').fire();
 const dialog=m.body.querySelectorAll('dialog').find(d=>d.id==='groupTreeDeletion');
 await dialog.fire('cancel');await pending;
 assert.equal(m.writes.length,0);
 pending=actionByText(parent,'Удалить').fire();
 const next=m.body.querySelectorAll('dialog').find(d=>d.id==='groupTreeDeletion');
 await actionByText(next,'Перенести подгруппы на уровень выше').fire();await pending;
 assert.deepEqual(m.writes,[[7,{kind:'delete',group:'root',delete_descendants:false,confirmed:true}]]);
});

test('tree bulk picking includes expanded children and uses the whole tree for clear-all',async()=>{
 const m=mount(),root={handle:'r',id:'root',name:'Родитель',members:0,children:1};
 const child={handle:'c',id:'child',name:'Подгруппа',members:0,children:0,group:'r'};
 m.setHandler((revision,kind,query,parent,offset,limit)=>{
  const all=kind==='group_tree'?(parent?[child]:[root]):kind==='groups'?[root,child]:[];
  return {rows:all.slice(offset,offset+limit),total:all.length,hierarchy:kind==='group_tree'};
 });
 m.api.unifiedGroupsDelete=async(...args)=>{m.writes.push(JSON.parse(JSON.stringify(args)));return {revision:8};};
 m.snapshot(7,12,true,2);m.views.groups();await tick();
 const tools=m.nodes.groupList.parentNode;
 await actionByText(tools,'Выбрать группы для удаления').fire();
 await actionByText(tools,'Выбрать на странице').fire();
 assert.match(tools.querySelectorAll('span').find(node=>node.role==='status').textContent,/групп: 1/);
 const displayed=m.nodes.groupList.children[0];
 displayed.open=true;await displayed.fire('toggle');await tick();
 await actionByText(tools,'Выбрать на странице').fire();
 assert.match(tools.querySelectorAll('span').find(node=>node.role==='status').textContent,/групп: 2/);
 await actionByText(tools,'Снять выделение').fire();
 await actionByText(tools,'Выбрать все группы (2)').fire();
 await actionByText(tools,'Удалить выбранные').fire();
 assert.deepEqual(m.writes,[[7,['r','c'],2,null]]);
});

test('removing the sole root subtree uses the confirmed choice without opening a backup picker',async()=>{
 const m=mount(),root={handle:'r',id:'root',name:'Родитель',members:0,children:1};
 m.setHandler((revision,kind,query,parent)=>({rows:kind==='group_tree'&&!parent?[root]:[],total:kind==='group_tree'&&!parent?1:0,hierarchy:true}));
 m.api.unifiedGroupTreeEdit=async(...args)=>{m.writes.push(JSON.parse(JSON.stringify(args)));return {revision:8};};
 m.snapshot(7,12,true,2);m.views.groups();await tick();
 const remove=actionByText(m.nodes.groupList,'Удалить');
 async function attempt(){
  const pending=remove.fire();
  await actionByText(m.body.querySelectorAll('dialog').at(-1),'Удалить группу и подгруппы').fire();
  await pending;
 }
 await attempt();
 assert.equal(m.pickers.length,0);
 assert.deepEqual(m.writes,[[7,{kind:'delete',group:'r',delete_descendants:true,confirmed:true}]]);
});

test('import replacement keeps confirmation and uses automatic recovery without a backup picker', async()=>{
 const m=mount();m.snapshot(7);m.setSource('/new-groups.json');
 m.api.unifiedGroupsPreview=async()=>({hash:'hash',groups:3,works:5,requires_backup:true});
 const importGroups=m.api.unifiedGroupsImport;
 m.api.unifiedGroupsImport=async(...args)=>({...await importGroups(...args),recovery_path:'/private/groups.json'});
 m.setConfirm(false);
 await m.nodes.importGroups.fire();
 assert.match(m.questions.at(-1),/автоматически сохранит данные для восстановления/);
 assert.doesNotMatch(m.questions.at(-1),/обновите приложение/);
 assert.equal(m.writes.length,0);
 m.setConfirm(true);
 await m.nodes.importGroups.fire();
 assert.deepEqual(m.pickers,[]);
 assert.deepEqual(m.writes,[['import',7,'/new-groups.json','hash',true]]);
 assert.match(m.messages.at(-1)[0],/Группы импортированы.+private\/groups\.json/);
});

test('group import can skip recovery only on explicit acceptance of the unchecked option',async()=>{
 const m=mount({groupPanel:true});
 m.nodes.groupExchange=new Node();
 m.sharedWorkspace.state={...m.sharedWorkspace.state,mode:'shared',report_parts:true,generation:12};
 m.snapshot(7);m.setSource('/new-groups.json');
 m.api.unifiedGroupsPreview=async()=>({hash:'hash',groups:3,works:5,requires_backup:true});
 for(const accept of [false,true]){
  const pending=m.nodes.importGroups.fire();
  await tick();
  const dialog=m.nodes.refNative.querySelectorAll('dialog')[0];
  assert.match(dialog.querySelectorAll('p').map(n=>n.textContent).join(' '),/обновите приложение на всех компьютерах/);
  const choice=dialog.querySelectorAll('input').find(node=>node.type==='checkbox');
  assert.equal(choice.checked,true);
  choice.checked=false;
  await actionByText(dialog,accept?'Заменить группы':'Отмена').fire();
  await pending;
  assert.equal(m.writes.length,Number(accept));
 }
 assert.deepEqual(m.writes,[['import',7,'/new-groups.json','hash',true,false,12]]);
});

test('identical service names expose only scoped edit and deletion of a single exact catalog record',async()=>{
 const m=mount(),panel=m.nodes.groupCatalog,entries=[
  {handle:'9007199254740901',organization:'АВТО'},
  {handle:'9007199254740902',organization:'СМУ16'},
  {handle:'9007199254740903',organization:null},
 ];
 m.UI.state.settings.orgNames=['СМУ16','АВТО','ЦЕНТР','ТРАК'];
 m.setHandler((rev,kind)=>({rows:kind==='catalog_services'?[{name:'Услуга',handle:entries[0].handle,members:3,variants:entries}]:[],total:kind==='catalog_services'?1:0}));
 m.snapshot(7);panel.open=true;await panel.fire('toggle');await tick();
 const badges=panel.querySelectorAll('span').filter(node=>node.className==='catalog-badge');
 assert.deepEqual(badges.map(node=>node.textContent),['СМУ16','АВТО','Без подразделения']);
 const remove=panel.querySelectorAll('button').filter(n=>n.textContent==='Удалить');
 assert.equal(remove.length,3);m.setConfirm(false);
 for(const [index,entry] of entries.entries()){
  await remove[index].fire();
  assert.equal(m.questions.at(-1),'Удалить «Услуга» из справочника? Подразделение: '+(entry.organization||'Без подразделения')+'.');
 }
 assert.equal(m.writes.length,0);m.setConfirm(true);await remove[1].fire();
 assert.deepEqual(JSON.parse(JSON.stringify(m.writes)),[['settings',7,{kind:'delete_catalog',handle:entries[1].handle}]]);
});
test('audit combines status and group filters before paging, then assigns both selected pages in one write',async()=>{
 const m=mount(),reads=[],assignments=[];
 m.api.unifiedGroupAuditPage=async(_request,mode,search,offset,limit)=>{
  reads.push([mode,search,offset,limit]);
  return {rows:[{name:'Работа '+offset,group:null,active:null}],total:51,counts:{all:51,unknown:51,inactive:0,active:0,ungrouped:51}};
 };
 m.api.unifiedWorksAssign=async(...args)=>{assignments.push(args);return {revision:8};};
 m.snapshot(7);m.views.groups();m.nodes.groupAuditPanel.open=true;await m.nodes.groupAuditPanel.fire('toggle');await tick();
 const list=m.nodes.worksList;
 await actionByText(list,'Без группы (51)').fire();
 const activity=list.querySelectorAll('select').find(node=>node.id==='groupAuditActivity');
 assert.equal(activity.children.find(option=>option.value==='unknown').textContent,'Недостаточно данных (51)');
 activity.value='unknown';await activity.fire('change');
 assert.deepEqual(reads.at(-1),['ungrouped:unknown','',0,50]);
 for(const offset of [0,1]){
  if(offset)await list.scrollWindow.go(offset);
  const checkbox=list.querySelectorAll('input')[0];checkbox.checked=true;await checkbox.fire('change');
 }
 assert.deepEqual(reads.at(-1),['ungrouped:unknown','',50,50]);
 const assigning=actionByText(list,'Назначить группу…').fire();await tick();
 const picker=m.body.querySelectorAll('dialog').find(n=>n.id==='groupPickerDialog');
 await actionByText(picker,'Группа').fire();assert.equal(assignments.length,0);
 assert.match(picker.querySelectorAll('p')[0].textContent,/Выбрано .*Группа назначения: «Группа»/);
 await actionByText(picker,'Назначить группу').fire();await assigning;
 assert.deepEqual(JSON.parse(JSON.stringify(assignments)),[[7,['Работа 0','Работа 50'],'g1']]);
});
test('audit can select every matching page and assign 15 000 works after excluding an excess row',async()=>{
 const m=mount(),reads=[],assignments=[];
 m.api.unifiedGroupAuditPage=async(_request,mode,search,offset,limit)=>{
  reads.push([mode,search,offset,limit]);
  return {rows:[{name:'Работа '+offset,group:null,active:true}],total:15001};
 };
 m.api.unifiedGroupAuditAssign=async(...args)=>{assignments.push(args);return {revision:8};};
 m.snapshot(7);m.views.groups();m.nodes.groupAuditPanel.open=true;await m.nodes.groupAuditPanel.fire('toggle');await tick();
 const list=m.nodes.worksList,check=()=>list.querySelectorAll('input')[0];
 m.nodes.workSearch.value='Работа';await m.nodes.workSearch.fire('input');await m.finishSearch();
 assert.equal(actionByText(list,'Переместить').parentNode.tagName,'td');
 assert.ok(list.querySelectorAll('th').some(node=>node.textContent==='Выполнения'));
 await actionByText(list,'Выбрать все найденные (15001)').fire();
 assert.equal(check().checked,true);
 assert.equal(actionByText(list,'Назначить группу…').disabled,true);
 assert.deepEqual(reads.at(-1),['all','Работа',0,50]);
 await list.scrollWindow.go(1);assert.equal(check().checked,true);
 check().checked=false;await check().fire('change');
 await list.scrollWindow.go(0);assert.equal(check().checked,true);
 assert.equal(actionByText(list,'Назначить группу…').disabled,false);
 const assigning=actionByText(list,'Назначить группу…').fire();await tick();
 const picker=m.body.querySelectorAll('dialog').find(n=>n.id==='groupPickerDialog');
 assert.match(picker.querySelectorAll('p')[0].textContent,/15000/);
 await actionByText(picker,'Группа').fire();assert.equal(assignments.length,0);
 await actionByText(picker,'Назначить группу').fire();await assigning;
 assert.equal(assignments[0][0].revision,7);
 assert.deepEqual(JSON.parse(JSON.stringify(assignments[0].slice(1))),['all','Работа',['Работа 50'],15000,'g1']);
 assert.equal(assignments.length,1);
});
test('one click selects only ungrouped works across pages and preserves the other filters',async()=>{
 const m=mount(),reads=[],assignments=[];
 m.api.unifiedGroupAuditPage=async(_request,mode,search,offset,limit)=>{
  reads.push([mode,search,offset,limit]);
  const rows=[{name:'Работа '+offset,group:null,active:true}];
  if(mode.startsWith('all'))rows.push({name:'Уже в группе',group:'g1',active:true});
  return {rows,total:mode.startsWith('ungrouped')?101:102,
   counts:{all:102,ungrouped:101,active:102,inactive:0,unknown:0}};
 };
 m.api.unifiedGroupAuditAssign=async(...args)=>{assignments.push(args);return {revision:8};};
 m.snapshot(7);m.views.groups();m.nodes.groupAuditPanel.open=true;await m.nodes.groupAuditPanel.fire('toggle');
 const list=m.nodes.worksList;
 m.nodes.workSearch.value='Работа';await m.nodes.workSearch.fire('input');await m.finishSearch();
 const activity=list.querySelectorAll('select').find(node=>node.id==='groupAuditActivity');
 activity.value='active';await activity.fire('change');
 await actionByText(list,'Выбрать все без группы').fire();
 assert.deepEqual(reads.at(-1),['ungrouped:active','Работа',0,50]);
 assert.ok(!list.querySelectorAll('button').some(node=>node.textContent==='Выбрать все без группы'));
 assert.equal(list.querySelectorAll('input').length,1);
 assert.equal(list.querySelectorAll('input')[0].checked,true);
 assert.equal(actionByText(list,'Снять выбор').focused,true);
 await list.scrollWindow.go(2);
 assert.equal(list.querySelectorAll('input')[0].checked,true);
 const assigning=actionByText(list,'Назначить группу…').fire();await tick();
 const picker=m.body.querySelectorAll('dialog').find(n=>n.id==='groupPickerDialog');
 await actionByText(picker,'Группа').fire();
 assert.equal(assignments.length,0);
 await actionByText(picker,'Назначить группу').fire();await assigning;
 assert.equal(assignments.length,1);
 assert.deepEqual(JSON.parse(JSON.stringify(assignments[0].slice(1))),['ungrouped:active','Работа',[],101,'g1']);
});
test('audit can manually add more than 500 works and assign them together',async()=>{
 const m=mount(),assignments=[];
 m.api.unifiedGroupAuditPage=async(_request,_mode,_search,offset,limit)=>({
  rows:Array.from({length:Math.min(limit,501-offset)},(_,index)=>({name:'Работа '+(offset+index),group:null})),
  total:501
 });
 m.api.unifiedWorksAssign=async(...args)=>{assignments.push(args);return {revision:8};};
 m.snapshot(7);m.views.groups();m.nodes.groupAuditPanel.open=true;await m.nodes.groupAuditPanel.fire('toggle');
 const list=m.nodes.worksList;
 for(let page=0;page<=10;page++){
  if(page)await list.scrollWindow.go(page);
  for(const checkbox of list.querySelectorAll('input')){
   checkbox.checked=true;await checkbox.fire('change');
  }
 }
 const assigning=actionByText(list,'Назначить группу…').fire();await tick();
 const picker=m.body.querySelectorAll('dialog').find(n=>n.id==='groupPickerDialog');
 await actionByText(picker,'Группа').fire();assert.equal(assignments.length,0);
 assert.match(picker.querySelectorAll('p')[0].textContent,/Выбрано .*Группа назначения: «Группа»/);
 await actionByText(picker,'Назначить группу').fire();await assigning;
 assert.equal(assignments.length,1);
 const [revision,works,target]=assignments[0];
 assert.equal(revision,7);assert.equal(target,'g1');
 assert.equal(works.length,501);assert.equal(works[0],'Работа 0');assert.equal(works.at(-1),'Работа 500');
});
test('work dragging requires a current internal source, confirmation, and the exact target handle',async()=>{
 const m=mount();
 m.setHandler((r,k)=>k==='groups'?{rows:[{id:'a',handle:'a',name:'Источник',members:1},{id:'b',handle:'b',name:'Цель',members:0}],total:2}:
  k==='members'?{rows:[{name:'Услуга,',group:'a'}],total:1}:{rows:[],total:0});
 m.snapshot(7);m.views.groups();await tick();
 const [source,target]=m.nodes.groupList.children;source.open=true;await source.fire('toggle');await tick();
 const title=source.children[2].querySelectorAll('span').find(n=>n.draggable),summary=target.children[0];
 const event={dataTransfer:{setData(){}}};
 await summary.fire('drop',event);assert.equal(m.writes.length,0);
 await title.fire('dragstart',event);m.setConfirm(false);await summary.fire('drop',event);
 assert.equal(m.writes.length,0);assert.match(m.questions.at(-1),/«Услуга,».*«Цель»/);
 await title.fire('dragstart',event);m.setConfirm(true);await summary.fire('drop',event);
 assert.deepEqual(m.writes,[['assign',7,'Услуга,','b']]);
});

test('group-file review is tied to the workspace across a same-revision switch', async () => {
 const m=mount();
 m.snapshot(7);
 m.setSource('/groups.json');
 const preview=deferred();
 m.api.unifiedGroupsPreview=()=>preview.promise;
 const pending=m.nodes.importGroups.fire();
 await tick();
 m.sharedWorkspace.state={...m.sharedWorkspace.state,workspace_token:'other-profile'};
 preview.resolve({hash:'hash',groups:1,works:1,requires_backup:true});
 await pending;
 assert.equal(m.questions.length,0);
 assert.equal(m.writes.length,0);
 assert.match(m.messages.at(-1)[0],/База изменилась/);
});

test('personal A/B clear confirms all parts while keeping metrics and Excel outside its scope', async () => {
 const m=mount();
 m.snapshot(7,2);
 m.sharedWorkspace.state={...m.sharedWorkspace.state,personal_excel:true};
 const pending=m.nodes.clearReports.fire();
 const dialog=clearDialog(m);
 const text=dialog.querySelectorAll('p').map(node=>node.textContent).join(' ');
 assert.match(text,/Отчётов к удалению: 2/);
 assert.match(text,/у составных дней будут удалены все части/i);
 assert.match(text,/отчёты метрик и исходные файлы Excel сохранятся/i);
 assert.equal(m.writes.length,0);
 await actionByText(dialog,'Удалить отчёты').fire();
 await pending;
 assert.deepEqual(m.writes,[['clear',7]]);
});

test('audit distinguishes page, all, cancelled assignment and changed filters across all states',async()=>{
 const m=mount(),calls=[],writes=[],list=m.nodes.worksList;
 let delay;
 m.api.unifiedGroupAuditPage=async(request,mode,search,offset,limit)=>{
  calls.push([mode,search,offset,limit]);
  const result={total:10002,rows:[{name:'One '+search+offset},{name:'Two '+search+offset}],
   counts:{all:10002,ungrouped:9000,active:100,inactive:100,unknown:9802}};
  if(delay){const gate=delay;delay=null;await gate.promise;}
  return result;
 };
 m.api.unifiedWorksAssign=m.api.unifiedGroupAuditAssign=async(...args)=>writes.push(args);
 m.snapshot(7);m.views.groups();m.nodes.groupAuditPanel.open=true;await m.nodes.groupAuditPanel.fire('toggle');
 const press=name=>actionByText(list,name).fire(),checks=()=>list.querySelectorAll('input');
 for(const search of ['','узел']){
  m.nodes.workSearch.value=search;await m.nodes.workSearch.fire('input');await m.finishSearch();
  for(const group of ['all','ungrouped']){
   if(group==='ungrouped')await press('Без группы (9000)');
   for(const state of ['any','active','inactive','unknown']){
    const select=list.querySelectorAll('select').find(n=>n.id==='groupAuditActivity');
    select.value=state;await select.fire('change');
    assert.deepEqual(calls.at(-1),[group+(state==='any'?'':':'+state),search,0,50]);
    assert.ok(checks().every(c=>!c.checked));
    await press('Выбрать страницу');assert.ok(checks().every(c=>c.checked));
    await list.scrollWindow.go(1);assert.ok(checks().every(c=>!c.checked));
    await press('Выбрать все найденные (10002)');assert.ok(checks().every(c=>c.checked));
    const check=checks()[0];check.checked=false;await check.fire('change');
    await list.scrollWindow.go(0);assert.ok(checks().every(c=>c.checked));
    await list.scrollWindow.go(1);assert.deepEqual(checks().map(c=>c.checked),[false,true]);
    await press('Снять выбор');assert.ok(checks().every(c=>!c.checked));
    await press('Выбрать страницу');
    await list.scrollWindow.go(0);assert.ok(checks().every(c=>!c.checked));
    await list.scrollWindow.go(1);assert.ok(checks().every(c=>c.checked));
    await press('Снять выбор');
   }
  }
  await press('Выбрать страницу');
  const pending=press('Назначить группу…');await tick();
  const picker=m.body.querySelectorAll('dialog').find(n=>n.id==='groupPickerDialog');
  await actionByText(picker,'Группа').fire();
  assert.match(picker.querySelectorAll('p')[0].textContent,/Выбрано 2 из 10002/);
  await picker.fire('cancel');await pending;
  await press('Сбросить фильтры');
  assert.deepEqual(calls.at(-1),['all','',0,50]);assert.ok(checks().every(c=>!c.checked));
 }
 const stale=delay=deferred(),late=press('Выбрать все без группы');
 await tick();m.snapshot(8);await tick();stale.resolve();await late;
 assert.ok(checks().every(c=>!c.checked));
 assert.equal(writes.length,0);
});

function responsiveAudit(){
 let apply;
 const m=mount({groupPanel:true,referenceCalendar:{
  bindRange(from,to,done){apply=(first,last)=>{from.value=first;to.value=last;return done();};}
 }});
 const {workSearch:input,worksList:list,groupAuditPanel:panel}=m.nodes,calls=[];
 const open=()=>{panel.open=true;return panel.fire('toggle');};
 const close=()=>{panel.open=false;return panel.fire('toggle');};
 const enter=()=>input.fire('keydown',{key:'Enter'});
 const type=value=>{input.value=value;return input.fire('input');};
 const page=search=>({rows:[{name:search||'все',active:true}],total:51});
 m.api.unifiedGroupAuditPage=async(request,mode,search,offset,limit)=>{
  calls.push({from:request.from,to:request.to,mode,search,offset,limit});
  return page(search);
 };
 const scope=change=>{
  m.UI.scope={...m.UI.scope,...change};for(const callback of m.scopes)callback(m.UI.scope);
 };
 m.snapshot(7);m.views.groups();scope({});
 return {m,open,close,input,list,enter,type,calls,page,scope,apply};
}
test('audit typing coalesces edits and IME, clear and Enter run once without stale selection or stale pagination',async()=>{
 const {m,open,input,list,enter,type,calls}=responsiveAudit();
 await open();await list.scrollWindow.go(1);
 const pager=list.scrollWindow,all=actionByText(list,'Выбрать все найденные (51)');
 await all.fire();
 const assign=actionByText(list,'Назначить группу…');
 for(const char of 'ремонт')await type(input.value+char);
 assert.equal(calls.length,2);assert.equal(pager.go(0),false);await assign.fire();
 assert.equal(m.body.querySelectorAll('dialog').length,0);
 await m.finishSearch();assert.equal(calls.length,3);
 assert.deepEqual(calls.at(-1),{from:'2024-01-01',to:'2024-01-31',mode:'all',search:'ремонт',offset:0,limit:50});
 assert.equal(list.querySelectorAll('input')[0].checked,false);
 await input.fire('compositionstart');await type('з');await enter();await m.finishSearch();assert.equal(calls.length,3);
 input.value='заправка';await input.fire('compositionend');await type('заправка');await m.finishSearch();
 assert.equal(calls.length,4);assert.equal(calls.at(-1).search,'заправка');
 await type('вставка');await enter();assert.equal(calls.at(-1).search,'вставка');
 await enter();await m.finishSearch();assert.equal(calls.length,5);
 await type('');assert.equal(calls.at(-1).search,'');await m.finishSearch();assert.equal(calls.length,6);
});
test('audit retains current page, checked rows and custom dates on reopen, cancels hidden search and refreshes only changed scope',async()=>{
 const {m,open,close,list,type,calls,scope,apply}=responsiveAudit();
 await open();
 await apply('2024-01-04','2024-01-27');
 assert.equal(calls.length,2);assert.equal(calls[1].from,'2024-01-04');assert.equal(calls[1].to,'2024-01-27');
 await list.scrollWindow.go(1);
 const check=list.querySelectorAll('input')[0];check.checked=true;await check.fire('change');
 await close();await open();scope({metric:'amount'});await tick();
 assert.equal(calls.length,3);assert.equal(list.querySelectorAll('input')[0],check);assert.ok(check.checked);
 await type('л');await close();await m.finishSearch();assert.equal(calls.length,3);
 await open();assert.equal(calls.length,4);assert.equal(calls.at(-1).search,'л');assert.equal(calls.at(-1).offset,0);
 m.nodes.groupAuditFrom.value='2024-01-03';await m.nodes.groupAuditFrom.fire('change');
 assert.equal(calls.at(-1).from,'2024-01-03');assert.equal(calls.at(-1).to,'2024-01-27');assert.equal(calls.length,5);
 m.nodes.groupAuditTo.value='';await m.nodes.groupAuditTo.fire('change');
 assert.equal(calls.at(-1).to,'2024-01-31');assert.equal(calls.length,6);
 await type('уход');m.nodes.refNative.dataset.panel='upload';await m.finishSearch();assert.equal(calls.length,6);
 scope({organizations:['Б']});await tick();assert.equal(calls.length,6);
 m.nodes.refNative.dataset.panel='groups';m.views.groups();await tick();assert.equal(calls.length,7);
 scope({data:{source_id:'Б'}});await tick();assert.equal(calls.length,8);
});
test('audit parallel open, late replies, errors, invalid ranges and same-revision workspace changes',async()=>{
 const {m,list,open,close,type,enter,page,apply}=responsiveAudit(),first=deferred();
 let reads=0;
 m.api.unifiedGroupAuditPage=async(_request,_mode,search)=>{
  if(++reads===1)return first.promise;
  if(reads===3)throw Error('повторить');
  return page(search);
 };
 const one=open();await close();const two=open();assert.equal(reads,1);
 await type('новый');await enter();first.resolve(page('старый'));await Promise.all([one,two]);
 assert.equal(reads,2);assert.ok(list.querySelectorAll('span').some(n=>n.textContent==='новый'));
 assert.ok(!list.querySelectorAll('span').some(n=>n.textContent==='старый'));
 m.sharedWorkspace.state.workspace_token='other';await close();await open();
 assert.equal(reads,3);assert.ok(m.messages.some(([msg])=>msg==='повторить'));
 await close();await open();assert.equal(reads,4);
 m.UI.range=()=>null;
 await apply('2024-01-20','2024-01-05');assert.equal(reads,4);
 assert.ok(m.messages.some(([msg])=>msg.includes('корректный диапазон')));
});
test('audit rejects stale row, export and delayed selection actions on a workspace switch',async()=>{
 const {m,list,open}=responsiveAudit(),picker=deferred(),writes=[];
 m.api.chooseCsvPath=()=>picker.promise;m.api.unifiedGroupAuditCsv=(...args)=>writes.push(args);
 await open();
 const move=actionByText(list,'Переместить'),choose=actionByText(list,'Выбрать страницу');
 const exporting=actionByText(m.nodes.groupAuditPanel,'Скачать CSV').fire();
 m.sharedWorkspace.state.workspace_token='other';picker.resolve('stale.csv');await exporting;
 await choose.fire();await move.fire();
 assert.equal(m.body.querySelectorAll('dialog').length,0);
 assert.equal(list.querySelectorAll('input')[0].checked,false);assert.equal(writes.length,0);
});
