'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
const script=name=>fs.readFileSync(path.join(__dirname,'..',name+'.js'),'utf8');
const personal={mode:'personal',personal_database_path:'fixture/private/reports.sqlite3',folder:null,generation:null,available:true,error:null,pending:false,workspace_token:'private'};
const team={...personal,mode:'shared',folder:'fixture/team',generation:0,workspace_token:'team-0',retention_enabled:false,retention_limit:3};

function fixture(initial=personal) {
  const calls=[],refreshes=[],notices=[],nodes=new Map(),handlers=new Map(),timers=new Map(),timerIds={value:0};
  function node(id){
    if(!nodes.has(id))nodes.set(id,{addEventListener:(event,fn)=>handlers.set(id+'-'+event,fn),dataset:{},textContent:'',hidden:false,disabled:false,children:[],
      replaceChildren(...children){this.children=children;},append(...children){this.children.push(...children);}});
    return nodes.get(id);
  }
  const scenario={selected:null,server:initial,accept:false,chooseCalls:[],stops:0,revocations:0,syncError:null,read:null,
    transferPreview:null,transferApplied:null,confirmation:null};
  const window={__TAURI__:{core:{invoke:async(name,args)=>{
    calls.push({name,args});
    if(name==='shared_workspace_status')return scenario.server;
    if(name==='open_database_folder')return scenario.openDatabaseFolder?.();
    if(name==='shared_workspace_choose_folder')return scenario.selected;
    if(name==='shared_workspace_connect'){assert.equal(args.folder,scenario.selected);return scenario.server=scenario.connected||team;}
    if(name==='shared_workspace_disconnect'){assert.equal(args.workspaceToken,scenario.server.workspace_token);return scenario.server=personal;}
    if(name==='shared_workspace_sync'){if(scenario.syncError)throw Error(scenario.syncError);return scenario.syncResult||scenario.server;}
    if(name==='shared_workspace_discard_pending'){
      assert.equal(args.workspaceToken,scenario.server.workspace_token);
      return scenario.server={...team,generation:3,workspace_token:'team-3'};
    }
    if(name==='shared_workspace_reset_preview'){
      assert.equal(args.workspaceToken,scenario.server.workspace_token);
      return {folder:scenario.server.folder,confirmedGeneration:3,foundGeneration:0};
    }
    if(name==='shared_workspace_reset_apply'){
      assert.equal(args.workspaceToken,scenario.server.workspace_token);
      return scenario.server={...team,generation:4,workspace_token:'reset-4'};
    }
    if(name==='shared_workspace_parts_activation_preview'){
      assert.equal(args.workspaceToken,scenario.server.workspace_token);
      return scenario.reviewActivation?.() ?? scenario.activationPreview ??
        {folder:scenario.server.folder,generation:scenario.server.generation,revision:17,digest:'9'.repeat(64)};
    }
    if(name==='shared_workspace_parts_activation_apply'){
      assert.equal(args.workspaceToken,scenario.server.workspace_token);
      if(scenario.activationError)throw Error(scenario.activationError);
      scenario.server={...scenario.server,generation:4,report_parts:true,workspace_token:'parts-4'};
      return {status:scenario.server,backupPath:'C:/fixture/f32-activation-backups/first/legacy.sqlite3'};
    }
    if(name==='shared_workspace_return_to_v4'){
      assert.equal(args.workspaceToken,scenario.server.workspace_token);
      if(scenario.returnFailure)throw Error(scenario.returnFailure);
      return scenario.returnReceipt ?? null;
    }
    if(name==='shared_workspace_set_snapshot_retention'){
      assert.equal(args.workspaceToken,scenario.server.workspace_token);
      return scenario.server={...scenario.server,retention_enabled:args.enabled};
    }
    if(name==='shared_workspace_transfer_preview'){
      assert.equal(args.workspaceToken,scenario.server.workspace_token);
      if(args.selection&&scenario.checkTransfer)scenario.checkTransfer(args.selection);
      if(typeof scenario.transferPreview==='function')return scenario.transferPreview(args.page);
      return scenario.transferPreview||{sourceRevision:7,targetRevision:3,totalReports:2,pageIndex:args.page,pageSize:50,hasNext:false,rows:[
        {id:'local-new',reportType:'day',start:'2024-02-28',end:'2024-02-28',status:'ready',sourceName:'import.xlsx'},
        {id:'local-conflict',reportType:'day',start:'2024-02-29',end:'2024-02-29',status:'conflict',sourceName:'previous.xlsx'}
      ]};
    }
    if(name==='shared_workspace_transfer_apply'){
      assert.equal(args.workspaceToken,scenario.server.workspace_token);
      scenario.transferApplied=args;
      scenario.server={...scenario.server,generation:1};
      return {imported:args.selectedIds.length,revision:args.targetRevision+args.selectedIds.length,backupPath:'C:/local/transfer-backups/snapshot.sqlite3'};
    }
    if(name==='native_parts_import_sources')return scenario.sources;
    if(['shared_workspace_rename_parts_source','smoke_personal_rename_source','native_personal_rename_parts_source'].includes(name))return scenario.rename(args);
    if(name==='updater_configured')return true;
    if(name==='native_read_revision'){if(scenario.readError)throw scenario.readError;return scenario.read||7;}
    throw Error('Unexpected IPC '+name);
  }},dialog:{open:async options=>{scenario.chooseCalls.push(options);return scenario.selected;}}},
    confirm:async message=>{scenario.confirmation=message;return scenario.accept;},unifiedUI:{snapshot:{revision:7},refreshWorkspace:async()=>refreshes.push(window.sharedWorkspace.state),notice:(message,error)=>notices.push({message,error})},
    addEventListener:(name,fn)=>handlers.set(name,fn),
    sqlRowScroll:{attach:(root,options)=>{root.pager=options;},reset:root=>{root.pager=null;}},
    nativeFolderAutoImport:{
      stopForWorkspaceChange:async()=>{scenario.stops++;},
      forgetWorkspaceSession:preserve=>{scenario.revocations++;scenario.preserveLastImport=preserve;},
      setPartsMode:enabled=>{scenario.partsMode=enabled;}
    }};
  const document={getElementById:node,querySelector:()=>node('refRoot'),body:{},createElement:tag=>({
      tagName:tag.toUpperCase(),children:[],listeners:{},dataset:{},
      set id(value){nodes.set(value,this);},
      setAttribute(name,value){this[name]=value;},
      getAttribute(name){return this[name];},
      focus(){document.activeElement=this;},
      getClientRects(){return [{}];},
      isConnected:true,
      addEventListener(name,fn){this.listeners[name]=fn;},
      append(...children){this.children.push(...children);},
      prepend(...children){this.children.unshift(...children);},
      replaceChildren(...children){this.children=children;},
    })};
  const context={window,document,setTimeout:fn=>{const id=++timerIds.value;timers.set(id,fn);return id;},
    clearTimeout:id=>timers.delete(id)};
  vm.runInNewContext(script('shared-workspace'),context);vm.runInNewContext(script('bridge'),context);
  const click=id=>handlers.get(id+'-click')();
  async function tick(){const next=timers.entries().next().value;assert.ok(next,'poll scheduled');timers.delete(next[0]);await next[1]();}
  return {window,context,calls,refreshes,notices,scenario,node,click,tick,timers,handlers};
}

test('startup and normal SQL share one workspace identity; cancelled selection keeps personal data',async()=>{
  const f=fixture();
  await Promise.all([f.window.sharedWorkspace.init(),f.window.desktopAPI.nativeRevision()]);
  assert.equal(f.calls.filter(c=>c.name==='shared_workspace_status').length,1);
  assert.equal(f.calls.at(-1).args.workspaceToken,'private');
  await f.click('sharedWorkspaceConnect');
  assert.equal(f.calls.at(-1).name,'shared_workspace_choose_folder');assert.equal(f.scenario.chooseCalls.length,0);
  assert.equal(f.scenario.stops,0);assert.equal(f.refreshes.length,0);assert.equal(f.timers.size,0);
  f.scenario.selected='fixture/team';await f.click('sharedWorkspaceConnect');
  assert.equal(f.scenario.stops,1);assert.equal(f.refreshes.length,1);
  assert.equal(f.calls.filter(c=>c.name==='shared_workspace_connect').length,1);
  assert.equal(f.node('sharedDatabasePath').textContent,team.folder);
  await f.window.desktopAPI.nativeRevision();assert.equal(f.calls.at(-1).args.workspaceToken,'team-0');
  assert.ok(!f.calls.some(c=>['save_data','load_data','set_folder'].includes(c.name)));
});

test('ordinary shared activation requires the exact native preview and explicit confirmation',async()=>{
  const f=fixture({...team,generation:3,workspace_token:'legacy-3',shared_parts_activation_available:true});
  const button='sharedWorkspaceActivateParts';
  await f.window.sharedWorkspace.init();
  assert.equal(f.node(button).disabled,false);
  await f.click(button);
  assert.match(f.scenario.confirmation,/fixture\/team[\s\S]*Поколение 3, ревизия SQLite 17/);
  assert.ok(f.scenario.confirmation.includes('SHA-256: '+'9'.repeat(64)));
  assert.match(f.scenario.confirmation,/проверили обновление всех компьютеров/);
  assert.match(f.scenario.confirmation,/Перенос составных дней между базами отложен/);
  assert.match(f.scenario.confirmation,/до одной версии.*закрыли старые сеансы/);
  assert.match(f.scenario.confirmation,/Автоимпорт из папки Excel будет недоступен\. Сохранённые правила и данные останутся/);
  assert.ok(!f.calls.some(c=>c.name==='shared_workspace_parts_activation_apply'));
  assert.equal(f.scenario.revocations,0);

  f.scenario.accept=true;
  f.scenario.activationPreview={folder:team.folder,generation:2,revision:17,digest:'9'.repeat(64)};
  await f.click(button);
  assert.ok(!f.calls.some(c=>c.name==='shared_workspace_parts_activation_apply'));
  f.scenario.activationPreview=null;
  f.scenario.activationError='Общая база изменилась. Повторите подтверждение активации F-32.';
  await f.click(button);
  assert.match(f.node('sharedWorkspaceMessage').textContent,/Повторите подтверждение/);
  assert.equal(f.window.sharedWorkspace.state.generation,3);
  assert.equal(f.scenario.revocations,0);

  f.scenario.activationError=null;
  await f.click(button);
  const {args}=f.calls.filter(c=>c.name==='shared_workspace_parts_activation_apply').at(-1);
  assert.equal(args.workspaceToken,'legacy-3');
  assert.equal(args.clientsConfirmed,true);
  assert.deepEqual({...args.preview},{folder:team.folder,generation:3,revision:17,digest:'9'.repeat(64)});
  assert.equal(f.node(button).hidden,true);
  assert.equal(f.scenario.partsMode,true);
  assert.equal(f.scenario.preserveLastImport,true);
  assert.equal(f.refreshes.at(-1).generation,4);
  await f.tick();
  assert.match(f.node('sharedPartsActivationBackup').textContent,/legacy\.sqlite3/);
});

test('activation refuses a new revision or digest observed after operator confirmation',async()=>{
  for(const change of [{revision:18},{digest:'a'.repeat(64)}]){
    const f=fixture({...team,generation:3,workspace_token:'legacy-3',shared_parts_activation_smoke:true});
    let reviews=0;
    f.scenario.accept=true;
    f.scenario.reviewActivation=()=>({
      folder:team.folder,generation:3,revision:17,digest:'9'.repeat(64),...(++reviews===2?change:{})
    });
    await f.window.sharedWorkspace.init();
    await f.click('sharedWorkspaceActivateParts');
    assert.equal(reviews,2);
    assert.equal(f.calls.some(call=>call.name==='shared_workspace_parts_activation_apply'),false);
    assert.match(f.node('sharedWorkspaceMessage').textContent,/Повторите подтверждение для текущей ревизии/);
    assert.equal(f.window.sharedWorkspace.state.generation,3);
  }
});

test('activated shared workspace shows that reset is separate from returning to v4',async()=>{
  const f=fixture({...team,report_parts:true,generation:4,workspace_token:'parts-4'});
  await f.window.sharedWorkspace.init();
  assert.equal(f.node('sharedPartsReturnUnavailable').hidden,false);
  assert.ok(!f.calls.some(call=>call.name.startsWith('shared_workspace_reset_')));
  const local=fixture();
  await local.window.sharedWorkspace.init();
  assert.equal(local.node('sharedPartsReturnUnavailable').hidden,true);
});

test('A/B-only workspaces explain empty folder creation and hide activation and return to v4',async()=>{
  for(const status of [{...personal,personal_excel:true},{...team,report_parts:true,generation:2}]){
    const f=fixture({...status,parts_only:true,auto_import_blocked:true});
    await f.window.sharedWorkspace.init();
    assert.match(f.node('sharedDatabaseHelp').textContent,/A\/B.*пустую папку.*1\.x/);
    assert.match(f.node('databaseImportHelp').textContent,/автоимпорт.*недоступен/);
    for(const id of ['sharedWorkspaceActivateParts','sharedPartsActivationUnavailable',
      'sharedWorkspaceReturnToV4','sharedPartsReturnUnavailable'])assert.equal(f.node(id).hidden,true,id);
    await f.click('sharedWorkspaceActivateParts');
    await f.click('sharedWorkspaceReturnToV4');
    assert.ok(!f.calls.some(c=>c.name.startsWith('shared_workspace_parts_activation_')||c.name==='shared_workspace_return_to_v4'));
    assert.equal(f.scenario.partsMode,true);
  }
});

test('parts activation is unavailable for personal, empty, offline and pending workspaces',async()=>{
  for(const workspace of [personal,
    {...team,shared_parts_activation_smoke:true},
    {...team,generation:2,shared_parts_activation_smoke:true,available:false},
    {...team,generation:2,shared_parts_activation_smoke:true,pending:true}]){
    const f=fixture(workspace);
    await f.window.sharedWorkspace.init();
    assert.equal(f.node('sharedWorkspaceActivateParts').disabled,true);
    await f.click('sharedWorkspaceActivateParts');
    assert.ok(!f.calls.some(c=>c.name.startsWith('shared_workspace_parts_activation_')));
  }
});

test('a build without the native shared capability never calls the activation commands',async()=>{
  const f=fixture({...team,generation:3,workspace_token:'ordinary-shared'});
  await f.window.sharedWorkspace.init();
  assert.equal(f.node('sharedWorkspaceActivateParts').hidden,true);
  assert.equal(f.node('sharedWorkspaceActivateParts').disabled,true);
  assert.equal(f.node('sharedPartsActivationUnavailable').hidden,false);
  await f.click('sharedWorkspaceActivateParts');
  assert.ok(!f.calls.some(c=>c.name.startsWith('shared_workspace_parts_activation_')));
  assert.equal(f.window.sharedWorkspace.state.generation,3);
});
test('ordinary managed shared return stays separate from activation, reset and connection',async()=>{
  const f=fixture({...team,generation:4,workspace_token:'parts-4',report_parts:true,shared_parts_return_available:true});
  f.window.unifiedUI.revision=7;
  await f.window.sharedWorkspace.init();
  assert.equal(f.node('sharedWorkspaceActivateParts').hidden,true);
  assert.equal(f.node('sharedWorkspaceReturnToV4').hidden,false);
  await f.click('sharedWorkspaceReturnToV4');
  assert.equal(f.node('sharedWorkspaceMessage').textContent,'');
  assert.deepEqual({...f.calls.find(call=>call.name==='shared_workspace_return_to_v4').args},
    {workspaceToken:'parts-4',revision:7});
  f.scenario.returnFailure='Выберите новую пустую общую папку.';
  await f.click('sharedWorkspaceReturnToV4');
  assert.match(f.node('sharedWorkspaceMessage').textContent,/пустую общую папку/);
  f.scenario.returnFailure=null;
  f.scenario.returnReceipt={folder:'fixture/returned',v6Backup:'C:/fixture/latest-v6.sqlite3'};
  await f.click('sharedWorkspaceReturnToV4');
  assert.ok(f.node('sharedWorkspaceMessage').textContent.includes('fixture/returned'));
  assert.ok(f.node('sharedWorkspaceMessage').textContent.includes('latest-v6.sqlite3'));
  assert.equal(f.window.sharedWorkspace.state.folder,team.folder);
  assert.ok(!f.calls.some(call=>call.name.startsWith('shared_workspace_reset_')||call.name==='shared_workspace_connect'));
});

test('database paths open the indicated native folder and an unavailable folder can be retried',async()=>{
  const f=fixture();
  await f.window.sharedWorkspace.init();
  assert.equal(f.node('sharedDatabasePath').hidden,true);
  await f.click('sharedDatabasePath');
  assert.ok(!f.calls.some(call=>call.name==='open_database_folder'));
  await f.click('personalDatabasePath');
  assert.equal(f.calls.at(-1).name,'open_database_folder');
  assert.deepEqual({...f.calls.at(-1).args},{shared:false,workspaceToken:'private'});

  const connected=fixture(team);
  await connected.window.sharedWorkspace.init();
  assert.equal(connected.node('sharedDatabasePath').hidden,false);
  connected.scenario.openDatabaseFolder=()=>{throw Error('Папка базы недоступна.');};
  await connected.click('sharedDatabasePath');
  assert.deepEqual({...connected.calls.at(-1).args},{shared:true,workspaceToken:'team-0'});
  assert.deepEqual(connected.notices,[{message:'Не удалось открыть папку базы. Папка базы недоступна.',error:true}]);
  assert.equal(connected.node('sharedDatabasePath').disabled,false);
  connected.scenario.openDatabaseFolder=null;
  await connected.click('sharedDatabasePath');
  assert.equal(connected.calls.filter(call=>call.name==='open_database_folder').length,2);
});

test('peer changes refresh equal SQL revisions, discard late reads and block offline use until reconnect',async()=>{
  const f=fixture(team);await f.window.sharedWorkspace.init();
  let resolve;f.scenario.read=new Promise(r=>{resolve=r;});
  const previous=f.window.desktopAPI.nativeRevision();
  f.scenario.server={...team,generation:1,workspace_token:'team-1'};
  await f.tick();assert.equal(f.refreshes.length,1);
  resolve(7);await assert.rejects(previous,/Активная база изменилась/);
  await f.tick();assert.equal(f.refreshes.length,1,'unchanged polls preserve open forms');
  assert.equal(f.scenario.revocations,1,'the old native folder lease does not survive a peer pull');
  f.scenario.syncError='Связь прервана';await f.tick();
  assert.match(f.node('sharedWorkspaceStatus').textContent,/Связь.*отсутствует/);
  assert.equal(f.node('sharedWorkspaceMode').textContent,'Общая база недоступна');
  assert.equal(f.node('sharedWorkspaceDisconnect').hidden,false);
  assert.equal(f.node('sharedWorkspaceRetry').hidden,false);
  const before=f.calls.length;await assert.rejects(f.window.desktopAPI.nativeRevision(),/Связь прервана/);
  assert.equal(f.calls.length,before,'offline reads never go to another database');
  f.scenario.syncError=null;f.scenario.server={...team,generation:1,workspace_token:'reconnected'};
  await f.tick();assert.equal(f.refreshes.at(-1).workspace_token,'reconnected');
  assert.equal(await f.window.desktopAPI.nativeRevision(),7);
  f.handlers.get('pagehide')();assert.equal(f.timers.size,0);
});

test('pending publication blocks edits and requires positive confirmation to discard it',async()=>{
  const pending={...team,available:false,pending:true,error:'Публикация не подтверждена',workspace_token:'pending'};
  const f=fixture(pending);await f.window.sharedWorkspace.init();
  assert.equal(f.node('sharedWorkspaceDiscard').hidden,false);
  await assert.rejects(f.window.desktopAPI.unifiedClearReports(7),/Публикация/);
  await f.click('sharedWorkspaceDiscard');assert.equal(f.calls.length,1);
  f.scenario.accept=true;await f.click('sharedWorkspaceDiscard');
  assert.equal(f.calls.at(-1).name,'shared_workspace_discard_pending');assert.equal(f.node('sharedWorkspaceDiscard').hidden,true);
  assert.equal(f.refreshes.length,1);assert.equal(f.window.sharedWorkspace.state.workspace_token,'team-3');
});

test('reset confirms the exact share and missing generation without touching personal mode or pending writes',async()=>{
  const f=fixture({...team,generation:3,available:false});await f.window.sharedWorkspace.init();
  assert.equal(f.node('sharedWorkspaceReset').hidden,false);
  await f.click('sharedWorkspaceReset');
  assert.match(f.scenario.confirmation,/fixture\/team/);
  assert.match(f.scenario.confirmation,/поколение 3/);
  assert.equal(f.calls.filter(c=>c.name==='shared_workspace_reset_apply').length,0);
  assert.equal(f.scenario.revocations,0);
  f.scenario.accept=true;await f.click('sharedWorkspaceReset');
  assert.equal(f.calls.filter(c=>c.name==='shared_workspace_reset_apply').length,1);
  assert.equal(f.refreshes[0].generation,4);
  for(const mode of [personal,{...team,available:false,pending:true}]){
    const blocked=fixture(mode);await blocked.window.sharedWorkspace.init();
    assert.equal(blocked.node('sharedWorkspaceReset').hidden,true);
    await blocked.click('sharedWorkspaceReset');
    assert.equal(blocked.calls.length,1);
  }
});

test('a cleared A/B folder requires a new picker choice and refreshes even at the same path',async()=>{
  const error='Общая папка пуста. Выберите эту же папку и подтвердите сброс привязки.';
  const missing={...team,parts_only:true,report_parts:true,generation:4,available:false,error};
  const f=fixture(missing);
  await f.window.sharedWorkspace.init();
  assert.equal(f.node('sharedWorkspaceMessage').textContent,error);
  assert.equal(f.node('sharedWorkspaceConnect').textContent,'Выбрать другую общую папку');
  assert.equal(f.node('sharedWorkspaceConnect').disabled,false);
  await f.tick();
  await f.click('sharedWorkspaceRetry');
  assert.ok(!f.calls.some(c=>c.name==='shared_workspace_choose_folder'));
  const revocations=f.scenario.revocations;
  await f.click('sharedWorkspaceConnect'); // The native dialog was cancelled.
  assert.equal(f.scenario.revocations,revocations);
  assert.equal(f.window.sharedWorkspace.state.workspace_token,missing.workspace_token);
  assert.ok(!f.calls.some(c=>c.name==='shared_workspace_connect'));
  f.scenario.selected=missing.folder;
  f.scenario.connected={...missing,generation:1,available:true,error:null,workspace_token:'new-share'};
  await f.click('sharedWorkspaceConnect');
  const connects=f.calls.filter(c=>c.name==='shared_workspace_connect');
  assert.equal(connects.length,1);
  assert.deepEqual(Object.keys(connects[0].args),['folder']);
  assert.equal(f.refreshes.at(-1).workspace_token,'new-share');
  assert.equal(f.node('sharedDatabasePath').textContent,missing.folder);
  assert.equal(f.node('sharedWorkspaceMessage').hidden,true);
  assert.ok(!f.calls.some(c=>/reset_apply|discard_pending|disconnect/.test(c.name)));
});

test('snapshot retention confirms the shared folder and limit before enabling automatic deletion',async()=>{
  const f=fixture(team);await f.window.sharedWorkspace.init();
  const button=f.node('sharedSnapshotRetention');
  assert.equal(button.hidden,false);
  await f.click('sharedSnapshotRetention');
  assert.match(f.scenario.confirmation,/fixture\/team/);
  assert.match(f.scenario.confirmation,/до 3 последних снимков/);
  assert.match(f.scenario.confirmation,/обновите приложение на всех компьютерах/i);
  assert.equal(f.calls.filter(call=>call.name==='shared_workspace_set_snapshot_retention').length,0);
  f.scenario.accept=true;await f.click('sharedSnapshotRetention');
  assert.equal(f.window.sharedWorkspace.state.retention_enabled,true);
  assert.match(button.textContent,/Выключить/);
  assert.match(f.node('sharedSnapshotRetentionStatus').textContent,/до 3 снимков/);
  await f.click('sharedSnapshotRetention');
  assert.equal(f.window.sharedWorkspace.state.retention_enabled,false);
});

test('snapshot cleanup waits for an unchanged background sync and confirms just once',async()=>{
  const f=fixture({...team,report_parts:true});
  await f.window.sharedWorkspace.init();
  const button='sharedSnapshotRetention';
  let finish, confirmations=0;
  f.scenario.syncResult=new Promise(resolve=>{finish=resolve;});
  f.window.confirm=async message=>{
    confirmations++;
    assert.match(message,/Включить автоочистку снимков в папке fixture\/team/);
    assert.match(message,/снимок активации A\/B/);
    return true;
  };
  const poll=f.tick();
  assert.equal(f.node(button).disabled,false);
  const first=f.click(button),second=f.click(button);
  assert.equal(confirmations,0);
  finish({...f.scenario.server});
  await Promise.all([poll,first,second]);
  assert.equal(confirmations,1);
  const writes=f.calls.filter(c=>c.name==='shared_workspace_set_snapshot_retention');
  assert.equal(writes.length,1);
  assert.equal(writes[0].args.enabled,true);
  assert.equal(f.window.sharedWorkspace.state.retention_enabled,true);
});

test('a stale snapshot cleanup click never toggles new settings or another workspace',async()=>{
  for(const change of [{workspace_token:'new'},{folder:'other'},{retention_enabled:true},
      {retention_limit:4},{report_parts:true},{available:false},{pending:true}]){
    const f=fixture(team);await f.window.sharedWorkspace.init();
    f.scenario.accept=true;
    let finish;
    f.scenario.syncResult=new Promise(resolve=>{finish=resolve;});
    const poll=f.tick(),clicked=f.click('sharedSnapshotRetention');
    finish({...team,...change});
    await Promise.all([poll,clicked]);
    assert.equal(f.scenario.confirmation,null);
    assert.ok(!f.calls.some(c=>c.name==='shared_workspace_set_snapshot_retention'));
  }
});

test('a registered offline share can be replaced on the first selection without invoking its old lease',async()=>{
  const f=fixture({...team,available:false,error:'Нет доступа'});
  await f.window.sharedWorkspace.init();f.scenario.selected='fixture/team';
  await f.click('sharedWorkspaceConnect');
  assert.equal(f.scenario.stops,0);assert.ok(f.scenario.revocations>0);
  assert.equal(f.calls.filter(c=>c.name==='shared_workspace_connect').length,1);
});

test('switching back confirms, never moves reports and never crosses pending publication',async()=>{
  const f=fixture(team);await f.window.sharedWorkspace.init();
  assert.equal(f.node('sharedDatabaseCard').dataset.selected,'true');
  assert.equal(f.node('personalDatabasePath').textContent,personal.personal_database_path);
  await f.click('sharedWorkspaceDisconnect');assert.equal(f.scenario.stops,0);
  f.scenario.accept=true;await f.click('sharedWorkspaceDisconnect');
  assert.equal(f.scenario.stops,1);assert.equal(f.refreshes.at(-1).mode,'personal');
  assert.equal(f.node('personalDatabaseCard').dataset.selected,'true');
  assert.equal(f.node('personalDatabasePath').textContent,personal.personal_database_path);
  assert.equal(f.node('sharedWorkspaceDisconnect').hidden,true);
  const pending=fixture({...team,pending:true});await pending.window.sharedWorkspace.init();
  pending.scenario.accept=true;
  await pending.click('sharedWorkspaceDisconnect');await pending.click('sharedWorkspaceConnect');
  assert.equal(pending.calls.length,1);assert.equal(pending.scenario.stops,0);
  const offline=fixture({...team,available:false});await offline.window.sharedWorkspace.init();
  offline.scenario.accept=true;await offline.click('sharedWorkspaceDisconnect');
  assert.equal(offline.scenario.stops,0);assert.equal(offline.refreshes.at(-1).mode,'personal');
});

async function ordinaryTransfer(direction='toShared'){
 const f=fixture({...team,parts_only:true,report_parts:true});
 vm.runInNewContext(script('native-errors'),f.context);
 await f.window.sharedWorkspace.init();
 f.node('reportTransferDirection').value=direction;
 f.handlers.get('reportTransferDirection-change')();
 await f.click('personalTransferPreview');
 await f.click('personalTransferSelectAll');
 f.scenario.accept=true;
 const api=f.window.__TAURI__.core,invoke=api.invoke;
 f.writes=0;f.reads=0;
 api.invoke=async(name,args)=>{
  if(name==='shared_workspace_status'){
   f.reads++;
   if(f.readFailure)throw Error('status unavailable');
  }
  if(name!=='shared_workspace_transfer_apply')return invoke(name,args);
  f.writes++;
  if(f.refusal)throw f.refusal;
  const receipt=await invoke(name,args);
  return f.reply?f.reply(receipt):receipt;
 };
 f.message=()=>f.node('personalTransferResult').textContent;
 f.mark=()=>f.node('personalTransferChecked').listeners.click();
 f.apply=()=>f.click('personalTransferApply');
 return f;
}

function assertUnresolved(f){
 assert.equal(f.writes,1);
 assert.match(f.message(),/результат переноса неизвестен/i);
 assert.match(f.message(),/не повторяйте перенос/i);
 assert.match(f.message(),/сверьте/i);
 assert.doesNotMatch(f.message(),/не выполнен|не сохранено|повторите действие|перенесено отчётов|резервная копия/i);
 assert.equal(f.node('personalTransferApply').disabled,true);
 assert.equal(f.node('personalTransferChecked').hidden,false);
}

for(const direction of ['toShared','toPersonal']){
 for(const [label,reply] of [
  ['lost',()=>{throw Error('response channel closed');}],
  ['retry advice',()=>{throw Error('Операция не выполнена. Повторите действие.');}],
  ['null',()=>null],['missing',()=>undefined],['empty',()=>({})],
  ['wrong count',r=>({...r,imported:2})],['zero',r=>({...r,imported:0})],
  ['no revision',r=>({...r,revision:undefined})],['stale revision',r=>({...r,revision:3})],
  ['unsafe revision',r=>({...r,revision:2**53})],['no backup',r=>({...r,backupPath:'   '})],
  ['unconfirmed',r=>({...r,confirmed:false})],['pending receipt',r=>({...r,pending:true})]
 ])test('K-040 '+direction+' '+label+' cannot be counted as a receipt',async()=>{
  const f=await ordinaryTransfer(direction);f.reply=reply;await f.apply();
  assert.equal(f.scenario.transferApplied.direction,direction);
  assertUnresolved(f);assert.equal(f.reads,1);
  assert.match(f.message(),direction==='toShared'?/из личной в общую/i:/из общей в личную/i);
  await f.apply();assert.equal(f.writes,1);
  assert.equal(f.calls.some(c=>c.name==='shared_workspace_sync'),false);
 });
 test('K-040 '+direction+' complete receipt with one accepted command',async()=>{
  const f=await ordinaryTransfer(direction);await f.apply();await f.apply();
  assert.equal(f.writes,1);assert.equal(f.reads,Number(direction==='toShared'));
  assert.match(f.message(),/Перенесено отчётов: 1/);assert.match(f.message(),/snapshot.sqlite3/);
  assert.equal(f.node('personalTransferApply').disabled,true);
 });
 test('K-040 '+direction+' selects ordinary rows only, not A, A+B or their links',async()=>{
  const f=await ordinaryTransfer(direction);
  const statuses=['composed_source','composed_source','composed_dependency','composed_target','conflict','duplicate','ready'];
  f.scenario.transferPreview={sourceRevision:7,targetRevision:3,pageSize:50,pageIndex:0,totalReports:7,
    rows:statuses.map((status,i)=>({status,id:['A','A+B','week','overlap','collision','copy','ordinary'][i],
      reportType:i===2?'week':'day',start:'2024-01-01',end:'2024-01-01'}))};
  await f.click('personalTransferPreview');await f.click('personalTransferSelectAll');
  for(const [i,label] of f.node('personalTransferList').children.entries()){
   assert.equal(label.children[0].disabled,i!==6);assert.equal(label.children[0].checked,i===6);
  }
  await f.apply();assert.equal(f.writes,1);
  assert.deepEqual(Array.from(f.scenario.transferApplied.selectedIds),['ordinary']);
 });
}

test('K-040 status, redraws and filter changes cannot clear an unresolved transfer',async()=>{
 const f=await ordinaryTransfer();f.reply=()=>{throw Error('Ответ потерян');};await f.apply();
 assertUnresolved(f);
 for(const id of ['reportTransferDirection','reportTransferFrom','reportTransferTo']){
  if(id==='reportTransferDirection')f.node(id).value='toPersonal';
  f.handlers.get(id+'-change')();assertUnresolved(f);
 }
 await f.click('personalTransferPreview');await f.click('personalTransferSelectAll');await f.apply();
 assertUnresolved(f);assert.equal(f.calls.some(c=>c.name==='shared_workspace_sync'),false);
 f.scenario.server={...team,workspace_token:'team-reloaded',generation:4};
 await f.tick();assertUnresolved(f);assert.match(f.message(),/из личной в общую/i);
 const n=f.calls.length;
 await f.mark();assert.equal(f.calls.length,n,'manual acknowledgement does not issue IPC');
 await f.apply();assert.equal(f.writes,1);assert.equal(f.node('personalTransferApply').disabled,true);
 assert.match(f.message(),/заново|новый просмотр/i);
 f.reply=null;await f.click('personalTransferPreview');await f.apply();assert.equal(f.writes,1);
 await f.click('personalTransferSelectAll');await f.apply();
 assert.equal(f.writes,2);assert.equal(f.scenario.transferApplied.direction,'toPersonal');
 assert.match(f.message(),/Перенесено отчётов: 1/);
});

test('K-040 pending and disconnection forbid manual acknowledgement, return to same folder keeps warning',async()=>{
 const f=await ordinaryTransfer();
 f.reply=()=>{f.scenario.server={...team,pending:true,available:false};throw Error('Публикация не подтверждена.');};
 await f.apply();assertUnresolved(f);
 assert.equal(f.window.sharedWorkspace.state.pending,true);
 assert.equal(f.node('personalTransferChecked').disabled,true);
 await f.mark();assertUnresolved(f);
 assert.equal(f.calls.some(c=>/sync|discard/.test(c.name)),false);
 f.scenario.server={...team,available:false};await f.tick();await f.mark();assertUnresolved(f);
 f.scenario.server=personal;await f.tick();assert.equal(f.node('personalTransferPanel').hidden,true);
 f.scenario.selected=team.folder;await f.click('sharedWorkspaceConnect');
 assertUnresolved(f);assert.equal(f.node('personalTransferChecked').disabled,false);
});

test('K-040 failed status read has a read-only action separate from manual reconciliation',async()=>{
 const f=await ordinaryTransfer();f.readFailure=true;f.reply=()=>null;
 await f.apply();assertUnresolved(f);assert.match(f.message(),/не удалось.*состояние/i);
 await f.mark();assertUnresolved(f);assert.equal(f.reads,2);
 f.readFailure=false;await f.mark();assertUnresolved(f);
 assert.equal(f.reads,3);assert.equal(f.calls.some(c=>/sync|discard/.test(c.name)),false);
 await f.mark();assert.equal(f.reads,3);assert.equal(f.writes,1);
 assert.equal(f.node('personalTransferChecked').hidden,true);
});

test('K-040 interrupted display after dispatch cannot silently restore the plan',async()=>{
 const f=await ordinaryTransfer();
 let finish;f.reply=()=>new Promise(resolve=>{finish=resolve;});
 const pending=f.apply();await new Promise(resolve=>setImmediate(resolve));assert.equal(f.writes,1);
 f.handlers.get('reportTransferFrom-change')();await f.apply();
 f.window.unifiedUI.refreshWorkspace=async()=>{throw Error('view closed');};
 finish(null);await pending;assertUnresolved(f);
 assert.equal(f.calls.some(c=>/sync|discard/.test(c.name)),false);
});

test('K-040 cancel, denied preview and changed revision do not dispatch',async()=>{
 const f=await ordinaryTransfer();f.scenario.accept=false;await f.apply();assert.equal(f.writes,0);
 f.scenario.accept=true;f.scenario.checkTransfer=()=>{throw Error('Отчёт отсутствует в исходной базе.');};
 await f.apply();assert.match(f.message(),/отсутствует/);assert.equal(f.writes,0);
 f.scenario.checkTransfer=null;f.scenario.transferPreview={sourceRevision:7,targetRevision:5};
 await f.apply();assert.match(f.message(),/изменилась/);assert.equal(f.writes,0);
 assert.doesNotMatch(f.message(),/результат переноса неизвестен/i);
});

test('K-040 known pre-write conflict remains specific even when apply refused it',async()=>{
 const f=await ordinaryTransfer();f.refusal='Ничего не изменено. Отчёты для проверки:\nID: пересекается с составным днём';
 await f.apply();assert.equal(f.scenario.transferApplied,null);
 assert.match(f.message(),/пересекается с составным/);assert.doesNotMatch(f.message(),/неизвестен/);
 assert.equal(f.node('personalTransferPreview').disabled,false);
});

test('K-040 post-receipt status failure cannot reverse success or invite a retry',async()=>{
 const f=await ordinaryTransfer();f.readFailure=true;await f.apply();
 assert.equal(f.writes,1);assert.match(f.message(),/Перенесено отчётов: 1/);
 assert.match(f.message(),/Не удалось обновить экран/);
 assert.doesNotMatch(f.message(),/повторите действие|не выполнен|неизвестен/i);
});

test('reviewed personal reports migrate only selected new rows and preserve conflict entries',async()=>{
 const f=fixture(team);
 await f.window.sharedWorkspace.init();
 assert.equal(f.node('personalTransferPanel').hidden,false);
 await f.click('personalTransferPreview');
 assert.equal(f.node('personalTransferList').children.length,2);
 assert.match(f.node('personalTransferSummary').textContent,/новых на этой странице: 1/);
 assert.equal(f.node('personalTransferApply').disabled,true);
 await f.click('personalTransferSelectAll');
 assert.equal(f.node('personalTransferApply').disabled,false);
 await f.click('personalTransferApply');
 assert.equal(f.scenario.transferApplied,null,'confirmation is necessary');
 f.scenario.accept=true;
 await f.click('personalTransferApply');
 assert.deepEqual(Array.from(f.scenario.transferApplied.selectedIds),['local-new']);
 assert.equal(f.scenario.transferApplied.sourceRevision,7);
 assert.equal(f.scenario.transferApplied.targetRevision,3);
 assert.match(f.node('personalTransferResult').textContent,/Перенесено отчётов: 1/);
 assert.match(f.node('personalTransferResult').textContent,/резервная копия/i);
 assert.equal(f.refreshes.length,1,'shared SQL views refreshed after confirmed publication');
});
test('transfer selection and unchanged sync preserve focusable report checkboxes',async()=>{
 const f=fixture(team);await f.window.sharedWorkspace.init();
 await f.click('personalTransferPreview');
 const list=f.node('personalTransferList');
 const checkbox=list.children[0].children[0];
 checkbox.checked=true;checkbox.listeners.change();
 assert.equal(list.children[0].children[0],checkbox,'selection must keep the focused checkbox');
 assert.match(f.node('personalTransferSummary').textContent,/выбрано: 1/);
 assert.equal(f.node('personalTransferApply').disabled,false);
 await f.tick();
 assert.equal(list.children[0].children[0],checkbox,'unchanged sync must keep the focused checkbox');
 assert.equal(checkbox.checked,true);
 assert.equal(list.children[1].children[0].disabled,true);
});
test('an A/B conflict or missing diagnostic anchor is shown before transfer confirmation',async()=>{
 const f=fixture({...team,report_parts:true});await f.window.sharedWorkspace.init();
 f.scenario.transferPreview={sourceRevision:7,targetRevision:3,totalReports:3,pageIndex:0,pageSize:50,hasNext:false,rows:[
   {id:'normal',reportType:'day',start:'2024-02-28',end:'2024-02-28',status:'ready'},
   {id:'dependent',reportType:'day',start:'2024-02-29',end:'2024-02-29',status:'ready'},
   {id:'composed',reportType:'day',start:'2024-03-01',end:'2024-03-01',status:'composed_target'}
 ]};
 f.scenario.checkTransfer=selection=>{
   assert.equal(selection.sourceRevision,7);
   assert.equal(selection.targetRevision,3);
   if(selection.selectedIds.includes('dependent'))throw Error('dependent (2024-02-29): требуется исходный диагностический отчёт');
 };
 await f.click('personalTransferPreview');
 const list=f.node('personalTransferList');
 assert.equal(list.children[2].children[0].disabled,true);
 assert.match(list.children[2].children[1].textContent,/2024-03-01.*составным днём A\/B/);
 await f.click('personalTransferSelectAll');
 f.scenario.accept=true;
 await f.click('personalTransferApply');
 assert.equal(f.scenario.confirmation,null);
 assert.equal(f.scenario.transferApplied,null);
 assert.match(f.node('personalTransferResult').textContent,/dependent \(2024-02-29\).*Измените выбор/);
 const dependent=list.children[1].children[0];
 assert.equal(dependent.checked,true);
 dependent.checked=false;dependent.listeners.change();
 await f.click('personalTransferApply');
 assert.deepEqual(Array.from(f.scenario.transferApplied.selectedIds),['normal']);
});

test('confirmed personal v6 keeps folder autoimport unavailable when visiting the personal base',async()=>{
 const f=fixture({...personal,auto_import_blocked:true});
 await f.window.sharedWorkspace.init();
 assert.equal(f.scenario.partsMode,true);
});
test('confirmed transfer stays successful if refreshing the shared dashboard fails',async()=>{
 const f=fixture(team);
 await f.window.sharedWorkspace.init();
 await f.click('personalTransferPreview');
 await f.click('personalTransferSelectAll');
 f.scenario.accept=true;
 f.window.unifiedUI.refreshWorkspace=async()=>{throw Error('Сбой обновления интерфейса');};
 await f.click('personalTransferApply');
 assert.deepEqual(Array.from(f.scenario.transferApplied.selectedIds),['local-new']);
 assert.match(f.node('personalTransferResult').textContent,/Перенесено отчётов: 1/);
 assert.match(f.node('personalTransferResult').textContent,/Не удалось обновить экран/);
 assert.doesNotMatch(f.node('personalTransferResult').textContent,/Не повторяйте перенос/);
 assert.equal(f.calls.filter(c=>c.name==='shared_workspace_transfer_apply').length,1);
});
test('transfer is unavailable in personal mode or while network publication is pending',async()=>{
 for(const mode of [personal,{...team,pending:true,available:false}]){
  const f=fixture(mode);
  await f.window.sharedWorkspace.init();
  assert.equal(f.node('personalTransferPreview').disabled,true);
  await f.click('personalTransferPreview');
  assert.equal(f.calls.filter(x=>x.name==='shared_workspace_transfer_preview').length,0);
  assert.equal(f.node('personalTransferPanel').hidden,mode.mode==='personal');
 }
});

test('personal transfer shows 50 rows with direct navigation and keeps the 25-record batch limit',async()=>{
 const f=fixture(team);await f.window.sharedWorkspace.init();
 const report=(i,status='ready')=>({id:'work-'+i,reportType:'day',start:'2024-01-01',end:'2024-01-01',status});
 f.scenario.transferPreview=page=>({
  sourceRevision:7,targetRevision:3,totalReports:103,pageIndex:page,pageSize:50,
  hasNext:page<2,initializesOrganizations:false,
  rows:page===0?Array.from({length:50},(_,i)=>report(i,i<24?'ready':'conflict')):[report(100),report(101),report(102)]
 });
 await f.click('personalTransferPreview');
 const list=f.node('personalTransferList');
 assert.equal(list.children.length,50);
 assert.equal(list.pager.size,50);
 assert.equal(list.pager.total,103);
 await f.click('personalTransferSelectAll');
 assert.match(f.node('personalTransferSummary').textContent,/выбрано: 24/);
 await list.pager.go(2);
 assert.equal(list.children.length,3);
 assert.equal(list.pager.index,2);
 assert.match(f.node('personalTransferSummary').textContent,/выбрано: 24/);
 await f.click('personalTransferSelectAll');
 assert.match(f.node('personalTransferSummary').textContent,/выбрано: 25/);
 assert.equal(list.children[1].children[0].disabled,true);
 f.scenario.accept=true;
 await f.click('personalTransferApply');
 assert.deepEqual(Array.from(f.scenario.transferApplied.selectedIds),[...Array.from({length:24},(_,i)=>'work-'+i),'work-100']);
});
test('a transfer preview returns to page one if the selected page disappears',async()=>{
 const f=fixture(team);await f.window.sharedWorkspace.init();
 const row={id:'work-1',reportType:'day',start:'2024-01-01',end:'2024-01-01',status:'ready'};
 f.scenario.transferPreview={sourceRevision:7,targetRevision:3,totalReports:101,pageIndex:0,pageSize:50,hasNext:true,rows:[row]};
 await f.click('personalTransferPreview');
 await f.click('personalTransferSelectAll');
 f.scenario.transferPreview=page=>({sourceRevision:8,targetRevision:3,totalReports:1,pageIndex:page,pageSize:50,hasNext:false,rows:page===0?[row]:[]});
 await f.node('personalTransferList').pager.go(2);
 assert.deepEqual(f.calls.filter(call=>call.name==='shared_workspace_transfer_preview').map(call=>call.args.page),[0,2,0]);
 assert.equal(f.node('personalTransferList').children.length,1);
 assert.equal(f.node('personalTransferPager').hidden,true);
 assert.equal(f.node('personalTransferApply').disabled,true);
});
test('server-side organization incompatibility disables the affected report',async()=>{
 const f=fixture(team);await f.window.sharedWorkspace.init();
 f.scenario.transferPreview={sourceRevision:7,targetRevision:3,totalReports:1,pageIndex:0,pageSize:50,
  hasNext:false,organizationWarning:'Названия подразделений различаются.',
  rows:[{id:'private-a',reportType:'day',start:'2024-02-28',end:'2024-02-28',status:'organization_conflict'}]
 };
 await f.click('personalTransferPreview');
 assert.match(f.node('personalTransferSummary').textContent,/подразделений различаются/);
 assert.match(f.node('personalTransferList').children[0].children[1].textContent,/Подразделение отсутствует/);
 assert.equal(f.node('personalTransferApply').disabled,true);
 await f.click('personalTransferSelectAll');
 assert.equal(f.node('personalTransferApply').disabled,true);
});

test('reviewing a date range from the team applies only reviewed IDs to personal SQLite',async()=>{
 const f=fixture(team);await f.window.sharedWorkspace.init();
 f.scenario.transferPreview={sourceRevision:9,targetRevision:6,totalReports:3,pageIndex:0,pageSize:50,
  hasNext:false,rows:[
   {id:'ready',reportType:'day',start:'2024-02-28',end:'2024-02-28',status:'ready'},
   {id:'duplicate',reportType:'day',start:'2024-02-29',end:'2024-02-29',status:'duplicate'},
   {id:'conflict',reportType:'day',start:'2024-02-29',end:'2024-02-29',status:'conflict'}
  ]};
 const prompts=[];f.window.confirm=async prompt=>{prompts.push(prompt);return f.scenario.accept;};
 f.node('reportTransferDirection').value='toPersonal';
 f.handlers.get('reportTransferDirection-change')();
 f.node('reportTransferFrom').value='2024-02-01';f.node('reportTransferTo').value='2024-02-29';
 await f.click('personalTransferPreview');
 const args=f.calls.find(call=>call.name==='shared_workspace_transfer_preview').args;
 assert.equal(args.direction,'toPersonal');
 assert.deepEqual({...args.period},{from:'2024-02-01',to:'2024-02-29'});
 assert.match(f.node('personalTransferSummary').textContent,/Общая база: 3 отчётов/);
 assert.match(f.node('personalTransferList').children[1].children[1].textContent,/Уже есть в личной базе/);
 await f.click('personalTransferSelectAll');
 await f.click('personalTransferApply');
 assert.match(prompts[0],/в личную базу/);
 assert.equal(f.scenario.transferApplied,null);
 f.scenario.accept=true;
 await f.click('personalTransferApply');
 assert.equal(f.scenario.transferApplied.direction,'toPersonal');
 assert.deepEqual(Array.from(f.scenario.transferApplied.selectedIds),['ready']);
 assert.equal(f.scenario.transferApplied.sourceRevision,9);
 assert.equal(f.scenario.transferApplied.targetRevision,6);
 assert.match(f.node('personalTransferResult').textContent,/Резервная копия личной базы/);
 assert.equal(f.refreshes.length,0,'shared workspace should not refresh after a personal-only write');
});

test('changing a transfer filter discards a previous selection',async()=>{
 const f=fixture(team);await f.window.sharedWorkspace.init();
 await f.click('personalTransferPreview');await f.click('personalTransferSelectAll');
 f.node('reportTransferFrom').value='2024-03-01';
 f.handlers.get('reportTransferFrom-change')();
 assert.equal(f.node('personalTransferApply').disabled,true);
 await f.click('personalTransferPreview');
 assert.equal(f.calls.filter(call=>call.name==='shared_workspace_transfer_preview').length,1);
 assert.match(f.node('personalTransferResult').textContent,/обе даты/i);
});

test('a personal-base switch clicked during automatic sync survives an unchanged poll',async()=>{
 const f=fixture(team);await f.window.sharedWorkspace.init();
 const button=f.node('sharedWorkspaceDisconnect'),states=[];
 Object.defineProperty(button,'disabled',{get(){return states.at(-1)??false;},set(value){states.push(value);}});
 let finish;f.scenario.syncResult=new Promise(done=>{finish=done;});
 const poll=f.tick();
 assert.equal(button.disabled,false);
 const switching=f.click('sharedWorkspaceDisconnect');
 assert.equal(f.scenario.confirmation,null);
 finish(team);await poll;await switching;
 assert.match(f.scenario.confirmation,/Перейти в личную базу/);
 assert.equal(f.window.sharedWorkspace.state.mode,'shared','cancel preserves the mode');
 assert.equal(f.calls.filter(c=>c.name==='shared_workspace_disconnect').length,0);
 states.length=0;await f.tick();
 assert.ok(!states.includes(true),'an unchanged background read must preserve control focus');
});

test('a folder selection clicked during automatic sync opens once after the same share updates',async()=>{
 const f=fixture(team);await f.window.sharedWorkspace.init();
 f.scenario.selected='fixture/returned-v4';
 let finish;f.scenario.syncResult=new Promise(resolve=>{finish=resolve;});
 const poll=f.tick(),button='sharedWorkspaceConnect';
 assert.equal(f.node(button).disabled,false);
 const first=f.click(button),second=f.click(button);
 assert.ok(!f.calls.some(c=>c.name==='shared_workspace_choose_folder'));
 finish({...team,generation:1,workspace_token:'team-1'});
 await Promise.all([poll,first,second]);
 assert.equal(f.calls.filter(c=>c.name==='shared_workspace_choose_folder').length,1);
 assert.deepEqual(f.calls.filter(c=>c.name==='shared_workspace_connect').map(c=>c.args.folder),['fixture/returned-v4']);
});

test('an automatic sync that changes the selected folder cancels a waiting folder selection',async()=>{
 const f=fixture(team);await f.window.sharedWorkspace.init();
 f.scenario.selected='fixture/returned-v4';
 let finish;f.scenario.syncResult=new Promise(resolve=>{finish=resolve;});
 const poll=f.tick(),selection=f.click('sharedWorkspaceConnect');
 finish({...team,folder:'fixture/another-team',workspace_token:'another-team'});
 await Promise.all([poll,selection]);
 assert.ok(!f.calls.some(c=>c.name==='shared_workspace_choose_folder'));
});

test('an automatic sync that changes the workspace invalidates a waiting disconnect',async()=>{
 const f=fixture(team);await f.window.sharedWorkspace.init();f.scenario.accept=true;
 let finish;f.scenario.syncResult=new Promise(done=>{finish=done;});
 const poll=f.tick(),switching=f.click('sharedWorkspaceDisconnect');
 finish({...team,workspace_token:'team-next'});await poll;await switching;
 assert.equal(f.scenario.confirmation,null);
 assert.equal(f.calls.filter(c=>c.name==='shared_workspace_disconnect').length,0);
});

test('repeated activation during one automatic poll switches once after positive confirmation',async()=>{
 const f=fixture(team);await f.window.sharedWorkspace.init();f.scenario.accept=true;
 let finish;f.scenario.syncResult=new Promise(done=>{finish=done;});
 const poll=f.tick(),first=f.click('sharedWorkspaceDisconnect'),second=f.click('sharedWorkspaceDisconnect');
 finish(team);await Promise.all([poll,first,second]);
 assert.equal(f.calls.filter(c=>c.name==='shared_workspace_disconnect').length,1);
 assert.equal(f.window.sharedWorkspace.state.mode,'personal');
});

test('a typed workspace change refreshes status immediately and coalesces failed reads',async()=>{
 const f=fixture(team);
 await f.window.sharedWorkspace.init();
 f.scenario.server={...team,generation:1,workspace_token:'team-1'};
 f.scenario.readError={code:'workspace_changed',message:'Сменилась база'};
 const reads=[f.window.desktopAPI.nativeRevision(),f.window.desktopAPI.nativeRevision()];
 const results=await Promise.allSettled(reads);
 assert.ok(results.every(result=>result.status==='rejected'&&result.reason.code==='workspace_changed'));
 await new Promise(resolve=>setImmediate(resolve));
 assert.equal(f.window.sharedWorkspace.state.workspace_token,'team-1');
 assert.equal(f.refreshes.length,1);
 assert.equal(f.calls.filter(call=>call.name==='shared_workspace_status').length,2);
 assert.equal(f.calls.filter(call=>call.name==='native_read_revision').length,2);
});

for(const syncFails of [false,true]){
 const outcome=syncFails?'failed':'successful';
 test('a late '+outcome+' sync cannot overwrite a refreshed workspace',async()=>{
  const f=fixture(team);await f.window.sharedWorkspace.init();
  let finishSync;
  f.scenario.syncResult=new Promise((resolve,reject)=>{
   finishSync=()=>syncFails?reject(Error('Сбой синхронизации')):resolve(team);
  });
  const poll=f.tick();
  f.scenario.server={...team,generation:1,workspace_token:'team-1'};
  f.scenario.readError={code:'workspace_changed',message:'Сменилась база'};
  await assert.rejects(f.window.desktopAPI.nativeRevision(),{code:'workspace_changed'});
  await new Promise(resolve=>setImmediate(resolve));
  assert.equal(f.window.sharedWorkspace.state.workspace_token,'team-1');

  finishSync();await poll;
  assert.equal(f.window.sharedWorkspace.state.workspace_token,'team-1');
  assert.equal(f.window.sharedWorkspace.state.available,true);
  assert.deepEqual(f.refreshes.map(state=>state.workspace_token),['team-1']);
  assert.equal(f.node('sharedWorkspaceMessage').hidden,true);

  f.scenario.syncResult=null;
  f.scenario.readError=null;
  f.scenario.server={...team,generation:2,workspace_token:'team-2'};
  await f.tick();
  assert.equal(f.window.sharedWorkspace.state.workspace_token,'team-2');
  assert.equal(await f.window.desktopAPI.nativeRevision(),7);
  assert.equal(f.calls.at(-1).args.workspaceToken,'team-2');
 });
}


function deferred(){
  let resolve,reject;
  const promise=new Promise((yes,no)=>{resolve=yes;reject=no;});
  return {promise,resolve,reject};
}

async function renameAndUpdater(){
  const f=fixture({...team,generation:2,workspace_token:'parts-2',report_parts:true});
  f.scenario.sources=[{id:'source-a',name:'База A'},{id:'source-b',name:'База B'}];
  const pendingInstall=deferred();
  let installs=0;
  Object.assign(f.context,{
    state:{},confirm:async()=>true,localStorage:{getItem:()=>null},
    elem:(tag,text)=>Object.assign(f.context.document.createElement(tag),{textContent:text})
  });
  f.context.elem('main').id='refRoot';
  f.context.elem('button').id='refSettings';
  f.window.appReady=Promise.resolve();
  f.window.__TAURI__.updater={check:async()=>({
    version:'0.2.0',downloadAndInstall:async()=>{installs++;await pendingInstall.promise;}
  })};
  await f.window.sharedWorkspace.init();
  await vm.runInNewContext(script('updates'),f.context);
  const form=()=>f.node('reportPartsNames').children.map(row=>({
    input:row.children[0].children[0],save:row.children[1]
  }));
  const edit=(index,name)=>{
    const {input,save}=form()[index];
    input.value=name;input.listeners.input();save.focus();
    return {input,save};
  };
  return {...f,form,edit,pendingInstall,installs:()=>installs,
    install:()=>f.node('installAppUpdate').listeners.click()};
}

test('an in-flight source rename blocks installation through publication and refresh',async()=>{
  const f=await renameAndUpdater(),write=deferred(),refresh=deferred();
  f.scenario.rename=args=>{
    assert.deepEqual(JSON.parse(JSON.stringify(args)),{
      workspaceToken:'parts-2',generation:2,sourceId:'source-a',name:'Новое название'
    });
    return write.promise;
  };
  f.window.unifiedUI.refreshWorkspace=()=>refresh.promise;
  const rename=f.edit(0,'Новое название').save.listeners.click();
  // The fake installer can finish immediately if the guard is missing.
  f.pendingInstall.resolve();
  await f.install();
  assert.equal(f.installs(),0,'updater entered during source publication');
  assert.equal(f.window.tauriOperations.saves,1);
  f.scenario.sources[0].name='Новое название';
  write.resolve({...f.scenario.server,generation:3,workspace_token:'parts-3'});
  await new Promise(resolve=>setImmediate(resolve));
  await f.install();
  assert.equal(f.installs(),0,'updater entered while the new workspace was being applied');
  refresh.resolve();await rename;
  assert.equal(f.window.tauriOperations.saves,0);
  assert.equal(f.window.sharedWorkspace.busy,false);
  assert.equal(f.window.sharedWorkspace.state.workspace_token,'parts-3');
  assert.deepEqual(f.form().map(row=>row.input.value),['Новое название','База B']);
  assert.equal(f.calls.filter(c=>c.name==='shared_workspace_rename_parts_source').length,1);
  await f.install();
  assert.equal(f.installs(),1);
});

test('installation blocks a new rename and a rejected rename keeps the old workspace usable',async()=>{
  const f=await renameAndUpdater(),write=deferred();
  f.context.confirm=async()=>false;
  await f.install();
  assert.equal(f.installs(),0);
  assert.equal(f.window.tauriOperations.updating,false);
  f.context.confirm=async()=>true;
  const install=f.install();
  await new Promise(resolve=>setImmediate(resolve));
  assert.equal(f.window.tauriOperations.updating,true);
  const {input,save}=f.edit(1,'Переименование B');
  await save.listeners.click();
  assert.equal(f.calls.filter(c=>c.name==='shared_workspace_rename_parts_source').length,0);
  f.pendingInstall.resolve();await install;
  f.scenario.rename=()=>write.promise;
  const rename=save.listeners.click();
  assert.equal(f.window.tauriOperations.saves,1);
  f.context.document.activeElement=f.context.document.body;
  write.reject(Error('Запись отклонена'));await rename;
  assert.equal(f.window.tauriOperations.saves,0);
  assert.equal(f.window.sharedWorkspace.busy,false);
  assert.equal(f.window.sharedWorkspace.state.workspace_token,'parts-2');
  assert.equal(f.refreshes.length,0);
  assert.deepEqual(f.scenario.sources,[{id:'source-a',name:'База A'},{id:'source-b',name:'База B'}]);
  assert.match(f.node('reportPartsSettingsStatus').textContent,/Запись отклонена/);
  assert.equal(f.context.document.activeElement,input);
  assert.equal(save.disabled,false);
  assert.equal(f.timers.size,1);
  assert.equal(f.installs(),1,'failure did not trigger another installation');
});

for(const capability of ['personal_excel','diagnostic_personal_excel']){
 test(capability+' source settings use a local revision and hide on database switch',async()=>{
  const f=fixture({...personal,[capability]:true,daily_source_filters:true});
  f.window.unifiedUI.revision=7;
  f.scenario.sources=[{id:'a',name:'Первый'},{id:'b',name:'Второй'}];
  f.window.unifiedUI.refreshWorkspace=async()=>{
    f.refreshes.push(f.window.sharedWorkspace.state);
    f.window.unifiedUI.revision=8;
    return {revision:8};
  };
  f.scenario.rename=async args=>{
    assert.deepEqual({...args},{workspaceToken:'private',revision:7,sourceId:'a',name:'Новый'});
    f.scenario.sources=[{id:'a',name:'Новый'},{id:'b',name:'Второй'}];
    return {revision:8,sources:f.scenario.sources};
  };
  await f.window.sharedWorkspace.init();
  await new Promise(resolve=>setImmediate(resolve));
  const fields=f.node('reportPartsNames');
  let [label,save]=fields.children[0].children;
  const input=label.children[0];
  assert.equal(input.value,'Первый');
  input.value='Новый';
  input.listeners.input();
  await save.listeners.click();
  assert.deepEqual(fields.children.map(row=>row.children[0].children[0].value),['Новый','Второй']);
  assert.equal(f.node('reportPartsSettingsStatus').textContent,'Название источника сохранено.');
  assert.equal(f.calls.filter(c=>c.name==='native_personal_rename_parts_source').length,Number(capability==='personal_excel'));
  assert.equal(f.calls.filter(c=>c.name==='smoke_personal_rename_source').length,Number(capability==='diagnostic_personal_excel'));
  assert.equal(f.calls.filter(c=>c.name==='shared_workspace_rename_parts_source').length,0);
  f.scenario.selected=team.folder;
  await f.click('sharedWorkspaceConnect');
  assert.equal(f.node('reportPartsSettings').hidden,true);
  assert.equal(fields.children.length,0);
});
}

test('label rejection pauses automatic migration until explicit retry and network polling resumes after success', async()=>{
  const blocked={...team,available:false,manual_retry_only:true,error:'Не удалось проверить название.'};
  const f=fixture(blocked);
  await f.window.sharedWorkspace.init();
  assert.equal(f.timers.size,0);
  assert.equal(f.node('sharedWorkspaceRetry').hidden,false);
  await f.click('sharedWorkspaceRetry');
  assert.equal(f.calls.filter(c=>c.name==='shared_workspace_sync').length,1);
  assert.equal(f.timers.size,0);
  f.scenario.syncResult={...team,workspace_token:'fresh'};
  await f.click('sharedWorkspaceRetry');
  assert.equal(f.window.sharedWorkspace.state.available,true);
  assert.equal(f.timers.size,1);
  f.scenario.syncResult={...team,available:false,error:'Сеть недоступна.'};
  await f.tick();
  assert.equal(f.timers.size,1);
  f.scenario.syncResult=blocked;
  await f.tick();
  assert.equal(f.timers.size,0);
  assert.equal(f.window.sharedWorkspace.busy,false);
});

test('K-039 local import head advances only for the active available workspace',async()=>{
  const f=fixture(team);
  const ws=f.window.sharedWorkspace;
  await ws.init();
  const before=f.refreshes.length;
  f.scenario.server={...team,generation:1};
  await ws.afterManualImport('foreign');
  assert.equal(ws.state.generation,0);
  await ws.afterManualImport(team.workspace_token);
  assert.equal(ws.state.generation,1);
  for(const change of [{generation:0},{pending:true},{available:false},{folder:'other'},{workspace_token:'other'}]){
    f.scenario.server={...team,generation:2,...change};
    await ws.afterManualImport(team.workspace_token);
    assert.equal(ws.state.generation,1);
  }
  assert.equal(f.refreshes.length,before);
  assert.ok(!f.calls.some(c=>c.name==='shared_workspace_sync'));
});
