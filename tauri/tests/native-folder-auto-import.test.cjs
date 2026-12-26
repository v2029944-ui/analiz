'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),vm=require('node:vm'),fs=require('node:fs'),path=require('node:path');
const deferred=()=>{
 const promise={};
 promise.result=new Promise(resolve=>{promise.resolve=resolve;});
 return promise;
};
function mount(options={}){
 const element=()=>({children:[],events:{},append(...children){this.children.push(...children);},addEventListener(k,v){this.events[k]=v;},setAttribute(k,v){this[k]=v;},
   set textContent(value){this.children=[];this.value=value;},get textContent(){return (this.value||'')+this.children.map(c=>c.textContent).join('');}});
 const e={sourceAutoImport:{checked:false,events:{},addEventListener(k,v){this.events[k]=v;}},sourceAutoStatus:element()};
 const calls=[],events={},warnings=[];
 const preview={reviewToken:'a'.repeat(64),reportCount:1,conflicts:{new_reports:1,replacements:0,cross_type_overlaps:0},quality:{issues:0,invalid:0,skipped:0,mismatches:0,other_notices:0,mismatch_reports:0,source_issues:0,relevant_source_issues:0,deferred_source_issues:0}};
 const snapshot={folder:'\\\\?\\C:\\Excel',revision:1,files:[],rules:{}};
 const add=(name,target=snapshot)=>{
  target.files.push({name,nativeSignature:'sig-'+name,tooLarge:false,nativeTooLarge:false});
  target.rules[name]={format:'legacy',type:'day',start:'2024-01-01',sheet:''};
 };
 add('one.xlsx');
 const window={addEventListener:(name,fn)=>{events[name]=fn;},confirm:options.confirm||(()=>true),nativeWorkspaceRefresh:async()=>{calls.push('refresh');return true;},desktopAPI:{
  nativeFolderImportSession:async enabled=>{calls.push(['session',enabled]);return options.session?options.session(enabled):enabled?'session-1':null;},
  nativeFolderImportPreview:async request=>{calls.push(['preview',request]);return options.preview?options.preview(request,preview):preview;},
  nativeFolderImportApply:async(request,token)=>{calls.push(['apply',request,token]);return options.apply?options.apply(request):{reports:1,revision:request.revision+1};},
  list:async()=>options.list?options.list():snapshot
 }};
 if(options.workspace)window.sharedWorkspace={state:options.workspace};
 if(options.storage){
  window.localStorage=options.storage;
  for(const id of ['folderHint','folderHintText','forgetFolderHint','sourceFolderStatus'])e[id]=element();
 }
 vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../native-folder-auto-import.js'),'utf8'),{
  window,document:{getElementById:k=>e[k],createElement:element},console:{warn:(...args)=>warnings.push(args)},
  setTimeout:options.setTimeout??setTimeout,clearTimeout:options.clearTimeout??clearTimeout,Date:options.Date??Date
 });
 const auto=window.nativeFolderAutoImport;
 return {e,auto,calls,snapshot,preview,add,events,warnings,api:window.desktopAPI,
  requests:kind=>calls.filter(c=>c[0]===kind).map(c=>c[1]),
  toggle:enabled=>{e.sourceAutoImport.checked=enabled;return e.sourceAutoImport.events.change();}
 };
}
async function watched(confirm,storage,rememberHint=false){
 const workspace={parts_only:true,parts_folder_available:true,available:true,pending:false,workspace_token:'first',auto_import_blocked:true};
 const x=mount({workspace,confirm,storage});
 const item=x.snapshot.files[0];
 const review={source:{id:'b',name:'Источник Б'},revision:1,reviewToken:'a'.repeat(128)};
 const input={token:'first',source:x.snapshot.folder+'\\'+item.name,options:{kind:'day',start:null},review,context:{...item,folder:x.snapshot.folder,revision:1}};
 const result={folder:x.snapshot.folder,enabled:false,files:[{name:item.name,label:review.source.name,state:null}],imported:0,error:null};
 x.api.nativePartsWatch=async({workspaceToken,action})=>{
  x.calls.push([action.kind,{workspaceToken,action}]);
  if(action.kind==='reset')return {folder:null,enabled:false,files:[],imported:0,error:null};
  if(action.kind==='enable')result.enabled=true;
  if(action.kind==='pause')result.enabled=false;
  return result;
 };
 assert.equal(x.e.sourceAutoImport.disabled,true);
 x.saved=await x.auto.rememberPartsFile({...input,rememberHint});
 return {...x,item,workspace,input,review,result};
}
test('A/B sends the confirmed review once and forwards scan hints without parsing or applying files in JS',async()=>{
 const x=await watched();
 assert.equal(x.e.sourceAutoImport.disabled,false);
 const [register]=x.requests('register');
 assert.equal(register.workspaceToken,x.input.token);
 assert.deepEqual({...register.action.rule},{source:x.input.source,options:x.input.options,folder:x.snapshot.folder,
  name:x.item.name,signature:x.item.nativeSignature,revision:1,sourceId:'b',reviewToken:x.review.reviewToken});
 await x.toggle(true);
 assert.equal(x.requests('enable')[0].action.folder,x.snapshot.folder);
 x.result.files[0].state='imported';x.result.imported=1;
 await x.auto.updateSnapshot(x.snapshot);
 assert.deepEqual({...x.requests('scan')[0].action},{kind:'scan'});
 assert.equal(x.requests('session').length,0);
 assert.ok(x.calls.includes('refresh'));
 assert.ok(x.auto.lastSuccessfulImport(x.snapshot.folder));
 assert.equal(x.auto.fileStatus(x.snapshot.folder,x.item),'imported');
 await x.toggle(false);
 await x.auto.updateSnapshot(x.snapshot);
 assert.equal(x.requests('scan').length,1);
});
test('A/B never starts without both consents and leaves flagged files for manual review',async()=>{
 const cancelled=await watched(()=>false);
 assert.equal(cancelled.requests('register').length,0);
 assert.equal(cancelled.e.sourceAutoImport.disabled,true);
 let confirmations=0;
 const x=await watched(()=>++confirmations!==2);
 await x.toggle(true);assert.equal(x.requests('enable').length,0);
 await x.toggle(true);
 x.result.files[0].state='manual';
 await x.auto.updateSnapshot(x.snapshot);
 assert.equal(x.auto.fileStatus(x.snapshot.folder,x.item),'manual');
 assert.match(x.e.sourceAutoStatus.textContent,/вручную.*one.xlsx/);
 assert.ok(!x.calls.includes('refresh'));
});
test('A/B discards a delayed native status after pause, profile change or session reset',async()=>{
 for(const action of ['stop','workspace','switch']){
  const y=await watched();await y.toggle(true);
  const next=deferred(),original=y.api.nativePartsWatch;
  y.api.nativePartsWatch=args=>args.action.kind==='scan'?next.result:original(args);
  const pending=y.auto.updateSnapshot(y.snapshot);
  if(action==='stop')await y.toggle(false);
  if(action==='workspace')y.workspace.workspace_token='other';
  if(action==='switch')await y.auto.stopForWorkspaceChange();
  next.resolve({...y.result,enabled:true,files:[{name:y.item.name,label:'late',state:'manual'}]});
  await pending;
  assert.notEqual(y.auto.partsFileName(y.snapshot.folder,y.item.name),'late',action);
  assert.ok(!y.calls.includes('refresh'));
  if(action!=='workspace')assert.equal(y.auto.isEnabled(),false);
 }
});
test('A/B keeps reviewed bindings when the folder picker is cancelled but remains paused',async()=>{
 const x=await watched();await x.toggle(true);
 await x.auto.pauseParts();
 await x.auto.updateSnapshot(x.snapshot);
 assert.equal(x.requests('pause').length,1);
 assert.equal(x.auto.partsFileName(x.snapshot.folder,x.item.name),'Источник Б');
 assert.equal(x.auto.isEnabled(),false);
 assert.equal(x.e.sourceAutoImport.checked,false);
});
test('A/B stops on an uncertain commit and clears bindings on folder change',async()=>{
 const x=await watched();await x.toggle(true);
 x.result.error='Проверьте результат записи «one.xlsx»';x.result.enabled=false;
 await x.auto.updateSnapshot(x.snapshot);
 assert.equal(x.auto.isEnabled(),false);
 assert.match(x.e.sourceAutoStatus.textContent,/Проверьте результат записи/);
 await x.auto.updateSnapshot({...x.snapshot,folder:'D:/another'});
 assert.equal(x.requests('reset').length,1);
 assert.equal(x.e.sourceAutoImport.disabled,true);
 assert.ok(!x.auto.partsFileName(x.snapshot.folder,x.item.name));
});
test('A/B counts every manual file and exposes every reason and action after a rescan',async()=>{
 const x=await watched();await x.toggle(true);
 const status=x.e.sourceAutoStatus;
 for(const n of [0,5,6,7,6,5,0]){
  x.result.files=Array.from({length:n},(_,i)=>({name:'<file'+i+'>.xlsx',label:'Б',state:'manual',reason:'Причина '+i,action:'Действие '+i}));
  x.result.files.push({name:'ok.xlsx',label:'Б',state:'imported'});
  await x.auto.updateSnapshot(x.snapshot);
  assert.ok(status.textContent.includes('Требуют проверки '+n+' файлов'),status.textContent);
  const button=status.children.find(c=>c.textContent==='Показать все');
  assert.equal(!!button,n>5);
  for(let i=0;i<7;i++)assert.equal(status.textContent.includes('<file'+i+'>.xlsx'),i<Math.min(n,5));
  if(button)button.events.click();
  for(let i=0;i<n;i++)assert.ok(status.textContent.includes('<file'+i+'>.xlsx — Причина '+i+'. Действие '+i));
  if(button)status.children.find(c=>c.textContent==='Свернуть').events.click();
 }
});
test('A/B lost IPC reply blocks re-enable until fresh manual review',async()=>{
 const x=await watched();await x.toggle(true);
 const send=x.api.nativePartsWatch;
 x.api.nativePartsWatch=args=>args.action.kind==='scan'?Promise.reject(Error('lost')):send(args);
 await x.auto.updateSnapshot(x.snapshot);
 assert.match(x.e.sourceAutoStatus.textContent,/день.*источник.*ревизию/);
 await x.toggle(true);
 assert.equal(x.requests('enable').length,1);
});
test('A/B a folder timer cannot queue a second command behind a missing receipt',async()=>{
 const x=await watched();await x.toggle(true);
 const pending=deferred(),send=x.api.nativePartsWatch;
 let scans=0;
 x.api.nativePartsWatch=args=>{
  if(args.action.kind!=='scan')return send(args);
  scans++;return pending.result;
 };
 const first=x.auto.updateSnapshot(x.snapshot);
 const second=x.auto.updateSnapshot(x.snapshot);
 pending.resolve({...x.result,enabled:false,error:'Сверьте день, источник и ревизию'});
 await Promise.all([first,second]);
 assert.equal(scans,1);
 assert.equal(x.auto.isEnabled(),false);
});
test('A/B expanding an old notice cannot reactivate a paused session',async()=>{
 const x=await watched();await x.toggle(true);
 x.result.files=Array.from({length:6},(_,i)=>({name:i+'.xlsx',state:'manual'}));
 await x.auto.updateSnapshot(x.snapshot);
 const pending=deferred(),send=x.api.nativePartsWatch;
 x.api.nativePartsWatch=args=>args.action.kind==='pause'?pending.result:send(args);
 const pause=x.toggle(false);
 x.e.sourceAutoStatus.children.find(c=>c.textContent==='Показать все').events.click();
 const enabled=x.auto.isEnabled();
 pending.resolve({...x.result,enabled:false});
 await pause;
 assert.equal(enabled,false);
});
test('A/B a corrected file signalled during a successful read gets one fresh scan',async()=>{
 const x=await watched();await x.toggle(true);
 const pending=deferred(),send=x.api.nativePartsWatch;
 let scans=0;
 x.api.nativePartsWatch=args=>args.action.kind==='scan'&&++scans===1?pending.result:send(args);
 const first=x.auto.updateSnapshot(x.snapshot);
 x.auto.updateSnapshot(x.snapshot);x.auto.updateSnapshot(x.snapshot);
 assert.equal(scans,1);
 pending.resolve(x.result);await first;
 assert.equal(scans,2);
});
test('background import defaults off and passes only selected-folder metadata to native IPC',async()=>{
 const x=mount();
 await x.auto.updateSnapshot(x.snapshot);assert.equal(x.calls.length,0);
 await x.toggle(true);
 const [request]=x.requests('apply');
 assert.equal(request.name,'one.xlsx');
 assert.equal(request.folder,x.snapshot.folder);
 assert.equal(request.revision,1);
 assert.equal(request.signature,'sig-one.xlsx');
 assert.equal(request.session,'session-1');
 assert.equal(x.calls.find(c=>c[0]==='apply')[2],x.preview.reviewToken);
 await x.auto.updateSnapshot(x.snapshot);assert.equal(x.requests('apply').length,1);
});
test('duplicates, replacements, overlaps and warnings require manual review without writes',async()=>{
 for(const field of ['new_reports','replacements','cross_type_overlaps','issues']){
  const x=mount();if(field==='issues')x.preview.quality.issues=1;else x.preview.conflicts[field]=field==='new_reports'?0:1;
  await x.toggle(true);assert.equal(x.requests('apply').length,0,field);
 }
});
test('file status and last successful sync follow committed reports and the selected workspace',async()=>{
 const x=mount({apply:request=>{
  if(request.name==='failed.xlsx')throw Error('write failed');
  return {reports:1,revision:request.revision+1};
 },preview:(request,review)=>request.name==='overlap.xlsx'?{...review,conflicts:{...review.conflicts,cross_type_overlaps:1}}:review});
 x.add('failed.xlsx');x.add('overlap.xlsx');
 const result=(name,snapshot=x.snapshot)=>x.auto.fileStatus(snapshot.folder,snapshot.files.find(file=>file.name===name),snapshot.rules[name]);
 await x.toggle(true);
 assert.equal(result('one.xlsx'),'imported');
 assert.equal(result('failed.xlsx'),'manual');
 assert.equal(result('overlap.xlsx'),'manual');
 assert.deepEqual(x.requests('apply').map(request=>request.name),['one.xlsx','failed.xlsx']);
 const stamp=x.auto.lastSuccessfulImport(x.snapshot.folder);
 assert.ok(Number.isFinite(stamp)&&stamp>0);
 const changed=structuredClone(x.snapshot);
 changed.files[0].nativeSignature='different';
 assert.equal(result('one.xlsx',changed),null);
 await x.auto.updateSnapshot(null);
 assert.equal(x.auto.lastSuccessfulImport(x.snapshot.folder),stamp);
 await x.toggle(false);
 await x.auto.stopForWorkspaceChange();
 assert.equal(x.auto.lastSuccessfulImport(x.snapshot.folder),null);
 assert.equal(result('one.xlsx'),null);
});
test('a listing that sees the first commit cannot retry a pending second write after refusal',async()=>{
 const pending=deferred(),started=deferred();
 const x=mount({apply:async request=>{
  if(request.name==='one.xlsx')return {reports:1,revision:request.revision+1};
  started.resolve();
  await pending.result;
  throw Error('write refused');
 }});
 x.add('two.xlsx');
 x.snapshot.rules['two.xlsx'].start='2024-02-01';
 const enabling=x.toggle(true);
 await started.result;
 const listing=structuredClone(x.snapshot);
 listing.revision++;
 const queued=x.auto.updateSnapshot(listing);
 pending.resolve();
 await Promise.all([enabling,queued]);
 assert.deepEqual(x.requests('apply').map(r=>[r.name,r.revision]),[['one.xlsx',1],['two.xlsx',2]]);
 assert.equal(x.auto.fileStatus(listing.folder,listing.files[0],listing.rules['one.xlsx']),'imported');
 assert.equal(x.auto.fileStatus(listing.folder,listing.files[1],listing.rules['two.xlsx']),'manual');
 assert.ok(x.auto.lastSuccessfulImport(listing.folder));
});

test('a late write refusal cannot quarantine a new workbook or another workspace',async()=>{
 for(const change of ['signature','rule','folder','workspace']){
  const pending=deferred(),started=deferred();
  let first=true;
  const x=mount({apply:async request=>{
   if(first){first=false;started.resolve();await pending.result;throw Error('write refused');}
   return {reports:1,revision:request.revision+1};
  }});
  const enabling=x.toggle(true);
  await started.result;
  const listing=structuredClone(x.snapshot);
  if(change==='signature')listing.files[0].nativeSignature='new';
  if(change==='rule')listing.rules['one.xlsx'].start='2024-02-01';
  if(change==='folder')listing.folder+='-other';
  if(change==='workspace')x.auto.forgetWorkspaceSession();
  listing.revision++;
  const queued=x.auto.updateSnapshot(listing);
  pending.resolve();
  await Promise.all([enabling,queued]);
  const status=x.auto.fileStatus(listing.folder,listing.files[0],listing.rules['one.xlsx']);
  assert.equal(status,change==='workspace'?null:'imported',change);
  assert.equal(x.requests('apply').length,change==='workspace'?1:2,change);
 }
});

test('a repeated listing after a failed or unacknowledged write cannot apply the same rule twice',async()=>{
 const x=mount({apply:()=>{throw Error('no receipt');}});
 const before=structuredClone(x.snapshot);
 delete before.rules['one.xlsx'];
 await x.auto.updateSnapshot(before);
 x.snapshot.revision++;
 await x.toggle(true);
 const unchanged=structuredClone(x.snapshot);
 const file=unchanged.files[0],rule=unchanged.rules[file.name];
 assert.equal(x.auto.fileStatus(unchanged.folder,file,rule),'manual');
 assert.equal(x.auto.fileStatus(unchanged.folder,file,undefined),null);
 await x.auto.updateSnapshot(unchanged);
 await x.auto.updateSnapshot({...unchanged,revision:unchanged.revision+1});
 assert.equal(x.requests('apply').length,1);
 assert.equal(x.auto.lastSuccessfulImport(unchanged.folder),null);
 assert.equal(x.auto.fileStatus(unchanged.folder,file,rule),'manual');
});

test('a rejected import never sets a successful sync time',async()=>{
 const x=mount({apply:()=>{throw Error('write failed');}});
 await x.toggle(true);
 assert.equal(x.auto.lastSuccessfulImport(x.snapshot.folder),null);
});

test('switching the same workspace to parts discards queued imports and keeps the last success',async()=>{
 const nextPreview=deferred(), previewStarted=deferred();
 const x=mount({preview:(request,review)=>{
  if(request.name==='next.xlsx'){previewStarted.resolve();return nextPreview.result;}
  return review;
 }});
 await x.toggle(true);
 const stamp=x.auto.lastSuccessfulImport(x.snapshot.folder);
 assert.ok(Number.isFinite(stamp));
 const next=structuredClone(x.snapshot);
 next.revision=2;x.add('next.xlsx',next);
 const refresh=x.auto.updateSnapshot(next);
 await previewStarted.result;
 x.auto.setPartsMode(true);
 nextPreview.resolve(x.preview);
 await refresh;
 assert.deepEqual(x.requests('apply').map(request=>request.name),['one.xlsx']);
 assert.equal(x.e.sourceAutoImport.checked,false);
 assert.equal(x.e.sourceAutoImport.disabled,true);
 assert.equal(x.auto.isEnabled(),false);
 assert.equal(x.auto.lastSuccessfulImport(next.folder),stamp);
 assert.match(x.e.sourceAutoStatus.textContent,/недоступен.*вручную/);
 await x.toggle(true);
 assert.deepEqual(x.requests('session'),[true]);
 x.auto.setPartsMode(false);
 assert.equal(x.e.sourceAutoImport.disabled,false);
 assert.equal(x.auto.isEnabled(),false);
});

test('a failed start reports when revoking the native session also fails',async()=>{
 const x=mount({
  list:()=>{throw Error('listing failed');},
  session:enabled=>{if(enabled)return 'session-1';throw Error('revoke failed');}
 });
 await x.toggle(true);
 assert.equal(x.e.sourceAutoImport.checked,false);
 assert.equal(x.auto.isEnabled(),false);
 assert.match(x.e.sourceAutoStatus.textContent,/Не удалось подтвердить остановку автоимпорта/);
});
test('closing the page diagnoses a failed revocation without logging the native error',async()=>{
 const x=mount({session:enabled=>{if(enabled)return 'session-1';throw Error('private revoke details');}});
 await x.toggle(true);
 x.events.pagehide();
 await new Promise(resolve=>setImmediate(resolve));
 assert.deepEqual(x.requests('session'),[true,false]);
 assert.equal(x.auto.isEnabled(),false);
 assert.equal(x.warnings.length,1);
 assert.match(x.warnings[0][0],/Не удалось подтвердить остановку автоимпорта/);
 assert.doesNotMatch(JSON.stringify(x.warnings),/session-1|private revoke details/);
});
test('a failed scan invalidates in-flight review without applying it',async()=>{
 const review=deferred(),started=deferred();
 const x=mount({preview:()=>{started.resolve();return review.result;}});
 const enabling=x.toggle(true);
 await started.result;
 const failedScan=x.auto.updateSnapshot(null);
 review.resolve(x.preview);
 await Promise.all([enabling,failedScan]);
 assert.deepEqual(x.requests('apply'),[]);
 assert.equal(x.auto.lastSuccessfulImport(x.snapshot.folder),null);
});
test('a late receipt from the previous workspace cannot mark the same folder as synced',async()=>{
 const apply=deferred(),started=deferred();
 const x=mount({apply:()=>{started.resolve();return apply.result;}});
 const enabling=x.toggle(true);
 await started.result;
 x.auto.forgetWorkspaceSession();
 const reloaded=x.auto.updateSnapshot(x.snapshot);
 apply.resolve({reports:1,revision:2});
 await Promise.all([enabling,reloaded]);
 assert.equal(x.auto.lastSuccessfulImport(x.snapshot.folder),null);
 assert.equal(x.auto.fileStatus(x.snapshot.folder,x.snapshot.files[0],x.snapshot.rules['one.xlsx']),null);
 await x.toggle(true);
 assert.deepEqual(x.requests('preview').map(request=>request.revision),[1,1]);
});
test('disabling during preview revokes the native lease and prevents a new apply',async()=>{
 const pending=deferred(), started=deferred();
 const x=mount({preview:()=>{started.resolve();return pending.result;}});
 const running=x.toggle(true);
 await started.result;
 await x.toggle(false);pending.resolve(x.preview);await running;
 assert.deepEqual(x.requests('session'),[true,false]);
 assert.equal(x.requests('apply').length,0);
});
test('a changed snapshot arriving during preview is drained without a second notification',async()=>{
 const pending=deferred(), started=deferred();
 let previews=0;
 const x=mount({preview:(_,review)=>{
  if(++previews!==1)return review;
  started.resolve();return pending.result;
 }});
 const running=x.toggle(true);
 await started.result;
 const changed=structuredClone(x.snapshot);x.add('two.xlsx',changed);
 const queued=x.auto.updateSnapshot(changed);
 pending.resolve(x.preview);
 await Promise.all([running,queued]);
 assert.deepEqual(x.requests('apply').map(r=>[r.name,r.revision]),[['one.xlsx',1],['two.xlsx',2]]);
});
test('bounded passes drain more than 100 files and quarantine a corrupt file without losing committed refresh',async()=>{
 const x=mount({preview:(request,review)=>{
  if(request.name==='bad.xlsx')throw Error('corrupt zip');
  return review;
 }});
 x.add('bad.xlsx');
 for(let i=0;i<105;i++)x.add('report-'+i+'.xlsx');
 await x.toggle(true);
 assert.equal(x.requests('apply').length,106);
 assert.match(x.e.sourceAutoStatus.textContent,/проверки файлов: 1/);
 assert.ok(x.calls.includes('refresh'));
 await x.auto.updateSnapshot(x.snapshot);
 assert.equal(x.requests('preview').filter(r=>r.name==='bad.xlsx').length,1);
});

test('asynchronous consent keeps autoimport off until accepted, and cancellation cannot enable a stale lease',async()=>{
 const consent=deferred(),x=mount({confirm:()=>consent.result});const opening=x.toggle(true);
 assert.equal(x.calls.length,0);assert.equal(x.auto.isEnabled(),false);
 await x.toggle(false);consent.resolve(true);await opening;
 assert.deepEqual(x.requests('session'),[false]);assert.equal(x.requests('apply').length,0);assert.equal(x.auto.isEnabled(),false);
 const denied=deferred(),y=mount({confirm:()=>denied.result});const pending=y.toggle(true);denied.resolve(false);await pending;
 assert.equal(y.calls.length,0);assert.equal(y.e.sourceAutoImport.checked,false);
 const accepted=deferred(),z=mount({confirm:()=>accepted.result});const start=z.toggle(true);accepted.resolve(true);await start;
 assert.deepEqual(z.requests('session'),[true]);assert.equal(z.requests('apply').length,1);
});
test('rejected asynchronous consent leaves no enabled autoimport session',async()=>{
 const x=mount({confirm:async()=>{throw Error('dialog failed');}});await x.toggle(true);
 assert.equal(x.auto.isEnabled(),false);assert.equal(x.e.sourceAutoImport.checked,false);assert.ok(!x.requests('session').includes(true));assert.match(x.e.sourceAutoStatus.textContent,/Не удалось/);
});
test('connecting a workspace revokes an active local import and waits for its unfinished preview',async()=>{
 const preview=deferred(),started=deferred();
 const x=mount({preview:()=>{started.resolve();return preview.result;}});
 const enabling=x.toggle(true);await started.result;
 let stopped=false;const stopping=x.auto.stopForWorkspaceChange().then(()=>{stopped=true;});
 assert.equal(x.e.sourceAutoImport.checked,false);assert.equal(x.auto.isEnabled(),false);
 await Promise.resolve();assert.equal(stopped,false);
 preview.resolve(x.preview);await Promise.all([enabling,stopping]);
 assert.deepEqual(x.requests('session'),[true,false]);assert.deepEqual(x.requests('apply'),[]);
 await x.auto.updateSnapshot(x.snapshot);assert.deepEqual(x.requests('apply'),[]);
});
test('peer checkout invalidates pending consent without requesting a lease on the new database',async()=>{
 const consent=deferred(),x=mount({confirm:()=>consent.result});
 const enabling=x.toggle(true);x.auto.forgetWorkspaceSession();consent.resolve(true);await enabling;
 assert.equal(x.e.sourceAutoImport.checked,false);assert.equal(x.auto.isEnabled(),false);
 assert.deepEqual(x.requests('session'),[]);assert.deepEqual(x.requests('apply'),[]);
});

test('sharing violations retry twice without blocking the other files, then require review',async()=>{
 const message='Файл Excel занят другой программой.';
 const timers=new Map();
 let now=1000,timer=0;
 const x=mount({
  Date:{now:()=>now},
  setTimeout:(run,delay)=>{assert.equal(delay,3000);timers.set(++timer,run);return timer;},
  clearTimeout:id=>timers.delete(id),
  preview:(request,review)=>{if(request.name==='one.xlsx')throw Error(message);return review;}
 });
 x.add('next.xlsx');
 await x.toggle(true);
 const file=x.snapshot.files[0],rule=x.snapshot.rules[file.name];
 const result=()=>x.auto.fileStatus(x.snapshot.folder,file,rule);
 assert.equal(result(),'busy');
 assert.deepEqual(x.requests('apply').map(request=>request.name),['next.xlsx']);
 for(let i=0;i<2;i++){
  assert.equal(timers.size,1);
  const [id,run]=timers.entries().next().value;
  timers.delete(id);now+=3000;
  await run();
 }
 assert.deepEqual(x.requests('preview').map(request=>[request.name,request.revision]),
  [['one.xlsx',1],['next.xlsx',1],['one.xlsx',2],['one.xlsx',2]]);
 assert.equal(result(),'manual');
 assert.equal(timers.size,0);
});

test('workspace change clears a scheduled file retry',async()=>{
 const timers=new Map();
 const x=mount({
  setTimeout:run=>{timers.set(1,run);return 1;},clearTimeout:id=>timers.delete(id),
  preview:()=>{throw Error('Файл Excel занят другой программой.');}
 });
 await x.toggle(true);
 assert.equal(timers.size,1);
 await x.auto.stopForWorkspaceChange();
 assert.equal(timers.size,0);
 assert.equal(x.requests('preview').length,1);
});

test('a workbook unlocked before the retry is imported exactly once',async()=>{
 let locked=true,now=1000,retry;
 const x=mount({
  Date:{now:()=>now},
  setTimeout:(run,delay)=>{assert.equal(delay,3000);retry=run;return 1;},
  clearTimeout:()=>{retry=null;},
  preview:(request,review)=>{
   if(locked)throw Error('Файл Excel занят другой программой.');
   return review;
  }
 });
 await x.toggle(true);
 assert.deepEqual(x.requests('apply'),[]);
 assert.equal(typeof retry,'function');
 locked=false;now+=3000;
 await retry();
 await x.auto.updateSnapshot(x.snapshot);
 assert.deepEqual(x.requests('apply').map(request=>request.name),['one.xlsx']);
 assert.equal(x.auto.fileStatus(x.snapshot.folder,x.snapshot.files[0],x.snapshot.rules['one.xlsx']),'imported');
});

function hintStorage(){
 const values=new Map();
 return {values,getItem:key=>values.get(key)??null,setItem:(key,value)=>values.set(key,value),removeItem:key=>values.delete(key)};
}
test('A/B hint is opt-in, profile-local, inert on restart and forgettable without a session',async()=>{
 const storage=hintStorage();
 const plain=await watched(undefined,storage);
 assert.equal(plain.saved,true);assert.equal(storage.values.size,0);
 await watched(()=>false,storage,true);assert.equal(storage.values.size,0);
 const x=await watched(undefined,storage,true);
 assert.equal(x.saved,'remembered');
 assert.equal(x.requests('enable').length,0);
 const [key]=storage.values.keys();
 const mapping={header_row:2,work_col:1,first_day_col:3,total_count_col:4,total_amount_col:null,ignored:'not a preference'};
 const options={...x.input.options,organizations:['private'],year:2026,sheets:['Дни'],mappings:{Дни:mapping}};
 await x.auto.rememberPartsFile({...x.input,options,rememberHint:true});
 assert.deepEqual(JSON.parse(storage.getItem(key)),{file:'one.xlsx',source:'Источник Б',sheets:['Дни'],year:2026,layout:[['Дни',2,1,3,4,null]]});
 const restart=(profile=storage)=>mount({workspace:{...x.workspace,workspace_token:'different database'},storage:profile});
 const y=restart();
 assert.equal(y.e.folderHint.hidden,false);assert.match(y.e.folderHintText.textContent,/one.xlsx.*Источник Б.*2026/);
 assert.match(y.e.folderHintText.textContent,/Дни.*строка заголовков 2/);
 assert.equal(y.e.sourceAutoImport.disabled,true);
 await y.auto.updateSnapshot(x.snapshot);await y.toggle(true);
 assert.deepEqual(y.calls,[]);assert.equal(y.auto.isEnabled(),false);
 assert.equal(restart(hintStorage()).e.folderHint.hidden,true);
 y.e.forgetFolderHint.events.click();
 assert.equal(storage.values.size,0);assert.equal(restart().e.folderHint.hidden,true);
});
test('A/B invalid hints, denied local storage and stale confirmations cannot authorize work',async()=>{
 const storage=hintStorage(),x=await watched(undefined,storage,true);
 const [key]=storage.values.keys(),good=storage.getItem(key);
 for(const value of ['{','null','{}','x'.repeat(8193),JSON.stringify({...JSON.parse(good),workspaceToken:'other'}),JSON.stringify({...JSON.parse(good),layout:[['foo',0,1,2,3,4]]})]){
  storage.setItem(key,value);
  const y=mount({workspace:x.workspace,storage});
  assert.match(y.e.folderHintText.textContent,/повреждена/);assert.deepEqual(y.calls,[]);
  y.e.forgetFolderHint.events.click();assert.equal(storage.values.size,0);
 }
 storage.setItem(key,good);
 const denied=()=>{throw Error('denied');};
 const y=await watched(undefined,{getItem:denied,setItem:denied,removeItem:denied},true);
 assert.equal(y.saved,'unavailable');assert.match(y.e.folderHintText.textContent,/прочитать/);
 y.e.forgetFolderHint.events.click();assert.match(y.e.folderHintText.textContent,/удалить/);
 assert.equal(y.auto.isEnabled(),false);
 const other={...x.input,review:{...x.review,source:{id:'a',name:'Другой'}}};
 await assert.rejects(x.auto.rememberPartsFile({...other,rememberHint:true,isCurrent:()=>false}),/Повторите/);
 await x.auto.rememberPartsFile(other);assert.equal(storage.getItem(key),good);
 let current=true;
 const original=x.api.nativePartsWatch;
 x.api.nativePartsWatch=async req=>{current=false;return original(req);};
 assert.equal(await x.auto.rememberPartsFile({...other,rememberHint:true,isCurrent:()=>current}),false);
 assert.equal(x.e.sourceAutoImport.disabled,true);assert.equal(storage.getItem(key),good);
 assert.equal(x.requests('reset').length,1);
});
