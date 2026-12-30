'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm');
const path=require('node:path');
const {manifest}=require('../release.cjs');
async function fixture({preview=false,configured=true,available=true,deferred='',storageFailure=false,version='0.2.0',currentVersion='0.1.0',onConfirm,verifyDownload}={}){
  const ids={},events=[];
  class Node{
    constructor(tag,text){this.tag=tag;this.textContent=text;this.children=[];this.listeners={};}
    set id(value){ids[value]=this;} setAttribute(k,v){this[k]=v;} getAttribute(k){return this[k];} append(...nodes){this.children.push(...nodes);} prepend(...nodes){this.children.unshift(...nodes);} showModal(){this.open=true;} close(){this.open=false;}
    addEventListener(name,fn){this.listeners[name]=fn;}
  }
  ids.onlineUpdates=new Node('section');ids.refSettings=new Node('button');const main=new Node('main');main.inert=false;const saved=new Map(deferred?[['work-reports-update-deferred-v1',deferred]]:[]);
  let downloads=0,checks=0,closed=0,error=null,approved=false;
  const update={version,body:'Изменения <script>bad()</script>',currentVersion,close:async()=>closed++,downloadAndInstall:async onEvent=>{
    downloads++;if(error)throw error;
    if(verifyDownload)verifyDownload();
    for(const value of [{event:'Started',data:{contentLength:100}},{event:'Progress',data:{chunkLength:50}},{event:'Finished'}])onEvent(value);
  }};
  const ctx={localStorage:{getItem:k=>{if(storageFailure)throw Error('blocked');return saved.get(k);},setItem:(k,v)=>{if(storageFailure)throw Error('blocked');saved.set(k,v);}},state:{},elem:(tag,text)=>new Node(tag,text),document:{getElementById:id=>ids[id],querySelector:()=>main},confirm:async()=>{if(onConfirm)await onConfirm(ctx);return approved;}};
  ctx.window={sharedWorkspace:{state:{parts_only:preview}},tauriOperations:{saves:0,reads:0,updating:false},appReady:Promise.resolve(),__TAURI__:{core:{invoke:async()=>configured},updater:{check:async()=>{checks++;if(error)throw error;return available?update:null;}}}};
  await vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../updates.js'),'utf8'),ctx);
  return {ids,ctx,main,saved,counts:()=>({downloads,checks,closed}),approve:value=>approved=value,fail:value=>error=value};
}
test('updater checks on launch, cancellation never downloads, approval installs',async()=>{
  const f=await fixture();assert.equal(f.counts().checks,1);assert.equal(f.ids.installAppUpdate.hidden,false);
  await f.ids.installAppUpdate.listeners.click();assert.equal(f.counts().downloads,0);assert.equal(f.ctx.state.appUpdating,false);
  f.approve(true);await f.ids.installAppUpdate.listeners.click();assert.equal(f.counts().downloads,1);
  assert.equal(f.main.inert,false);assert.equal(f.ctx.state.appUpdating,false);
});
test('unsigned build and no newer version never offer installation',async()=>{
  const unsigned=await fixture({configured:false});assert.equal(unsigned.counts().checks,0);assert.equal(unsigned.ids.installAppUpdate.hidden,true);
  const current=await fixture({available:false});assert.equal(current.ids.installAppUpdate.hidden,true);
});
test('network/signature errors are visible and recover without locking the interface',async()=>{
  const f=await fixture();f.fail(Error('Invalid signature'));f.approve(true);
  await f.ids.installAppUpdate.listeners.click();assert.match(f.ids.appUpdateStatus.textContent,/не установлено.*Invalid signature/);
  assert.equal(f.main.inert,false);assert.equal(f.ctx.state.appUpdating,false);assert.equal(f.ids.installAppUpdate.disabled,false);
  await f.ids.checkAppUpdate.listeners.click();assert.match(f.ids.appUpdateStatus.textContent,/Не удалось проверить/);
  assert.equal(f.ids.checkAppUpdate.disabled,false);
  f.fail(null);await f.ids.checkAppUpdate.listeners.click();assert.equal(f.ids.installAppUpdate.hidden,false);
});
test('the visible Analytics notice reports an import blocker and an invalid signature',async()=>{
  const f=await fixture();f.approve(true);
  // Even after deferral, a failed installation attempt must be visible outside Settings.
  f.ids.deferAppUpdate.listeners.click();assert.equal(f.ids.appUpdateNotice.hidden,true);
  f.ctx.state.excelImports=1;
  await f.ids.installAppUpdate.listeners.click();
  assert.equal(f.counts().downloads,0);
  assert.equal(f.ids.appUpdateNotice.hidden,false);
  assert.equal(f.ids.appUpdateNoticeStatus.hidden,false);
  assert.match(f.ids.appUpdateNoticeStatus.textContent,/Завершите импорт/);
  f.ctx.state.excelImports=0;f.fail(Error('Invalid signature'));
  await f.ids.noticeInstallUpdate.listeners.click();
  assert.equal(f.ids.appUpdateNotice.hidden,false);
  assert.equal(f.ids.appUpdateNoticeStatus.hidden,false);
  assert.match(f.ids.appUpdateNoticeStatus.textContent,/не установлено.*Invalid signature/);
  assert.equal(f.main.inert,false);
  assert.equal(f.ctx.state.appUpdating,false);
  f.fail(null);await f.ids.noticeInstallUpdate.listeners.click();
  assert.match(f.ids.appUpdateNoticeStatus.textContent,/Обновление передано установщику/);
  assert.equal(f.ids.appUpdateNoticeStatus.hidden,false);
});
test('updater does not start during an active import',async()=>{
  const f=await fixture();f.ctx.state.desktopSyncing=true;f.approve(true);
  await f.ids.installAppUpdate.listeners.click();assert.equal(f.counts().downloads,0);
});
test('release manifest points at a distinct HTTPS Tauri installer',()=>{
  const version=require('../package.json').version,tag='tauri-v'+version;
  const m=manifest(version,tag,'signed-value\n');assert.equal(m.version,version);
  const notes=fs.readFileSync(require.resolve('../release-notes/'+version+'.md'),'utf8').trim();
  assert.equal(m.notes,notes);
  assert.equal(m.platforms['windows-x86_64'].signature,'signed-value');
  assert.equal(m.platforms['windows-x86_64'].url,'https://github.com/v2029944-ui/analiz/releases/download/'+tag+'/Analiz-rabot-Tauri-Windows-x64-setup.exe');
  assert.throws(()=>manifest('0.2.0','tauri-updates','sig'));assert.throws(()=>manifest('0.2.0','tag',''));
});

test('the signed Windows build passes --locked through to Cargo',()=>{
 const source=fs.readFileSync(require.resolve('../release.cjs'),'utf8');
 assert.match(source,/\['build','--config',override,'--','--locked'\]/);
});

test('Tauri WebView has an explicit local CSP without eval permissions',()=>{
  const config=JSON.parse(fs.readFileSync(path.join(__dirname,'../src-tauri/tauri.conf.json'),'utf8'));
  assert.match(config.app.security.csp,/default-src 'self'/);
  assert.match(config.app.security.csp,/script-src 'self'/);
  assert.match(config.app.security.csp,/connect-src ipc: http:\/\/ipc.localhost/);
  assert.equal(config.app.security.csp.includes('unsafe-eval'),false);
});

test('notification can be deferred per version; badge remains and a manual check reveals it',async()=>{
 const f=await fixture();assert.equal(f.ids.appUpdateNotice.hidden,false);assert.equal(f.ids.appUpdateBadge.hidden,false);
 f.ids.deferAppUpdate.listeners.click();assert.equal(f.ids.appUpdateNotice.hidden,true);
 assert.equal(f.saved.get('work-reports-update-deferred-v1'),'0.2.0');
 const reopened=await fixture({deferred:'0.2.0'});assert.equal(reopened.ids.appUpdateNotice.hidden,true);assert.equal(reopened.ids.appUpdateBadge.hidden,false);
 assert.ok(reopened.ids.refSettings.children.includes(reopened.ids.appUpdateBadge));
 assert.match(reopened.ids.refSettings['aria-label'],/доступно обновление 0\.2\.0/);
 await reopened.ids.checkAppUpdate.listeners.click();assert.equal(reopened.ids.appUpdateNotice.hidden,false);
 const next=await fixture({deferred:'0.2.0',version:'0.3.0'});assert.equal(next.ids.appUpdateNotice.hidden,false);
});
test('release notes are plain text; missing descriptions and unavailable preferences are handled',async()=>{
 const f=await fixture({storageFailure:true});f.ids.noticeWhatsNew.listeners.click();assert.equal(f.ids.appUpdateNotes.open,true);
 assert.match(f.ids.appUpdateNotes.children[1].textContent,/<script>bad/);f.ids.closeUpdateNotes.listeners.click();assert.equal(f.ids.appUpdateNotes.open,false);
 f.ids.deferAppUpdate.listeners.click();assert.match(f.ids.appUpdateStatus.textContent,/Сохранить отсрочку не удалось/);
});
for(const target of ['excelImports','folderImport','reads','saves'])test('installation is blocked by '+target,async()=>{
 const f=await fixture();f.approve(true);
 if(['reads','saves'].includes(target))f.ctx.window.tauriOperations[target]=1;else f.ctx.state[target]=1;
 await f.ids.noticeInstallUpdate.listeners.click();assert.equal(f.counts().downloads,0);assert.equal(f.ctx.state.appUpdating,undefined);
});
test('operations are checked again after the confirmation resolves',async()=>{
 const f=await fixture({onConfirm:ctx=>{ctx.window.tauriOperations.saves=1;}});f.approve(true);
 await f.ids.installAppUpdate.listeners.click();assert.equal(f.counts().downloads,0);assert.equal(f.ctx.window.tauriOperations.updating,false);
});
test('an active synchronization or pending publication keeps the running version until data is settled',async()=>{
 const f=await fixture();f.approve(true);
 f.ctx.window.sharedWorkspace={busy:true,state:{pending:false}};
 await f.ids.installAppUpdate.listeners.click();assert.equal(f.counts().downloads,0);
 f.ctx.window.sharedWorkspace={busy:false,state:{pending:true}};
 await f.ids.installAppUpdate.listeners.click();assert.equal(f.counts().downloads,0);
 f.ctx.window.sharedWorkspace.state.pending=false;
 await f.ids.installAppUpdate.listeners.click();assert.equal(f.counts().downloads,1);
});

test('Preview only checks on request and requires confirmation before installation',async()=>{
  for (const [currentVersion,version] of [
    ['2.0.0-preview.15','2.0.0-preview.16'],
    ['2.0.0-preview.15','2.0.0-preview.17'],
    ['2.0.0-preview.16','2.0.0-preview.17'],
    ['2.0.0-preview.15','2.0.0-preview.18'],
    ['2.0.0-preview.16','2.0.0-preview.18'],
    ['2.0.0-preview.17','2.0.0-preview.18'],
  ]) {
    const f=await fixture({preview:true,version,currentVersion});
    assert.equal(f.counts().checks,0);
    assert.match(f.ids.appUpdateStatus.textContent,/Preview/);
    assert.equal(f.ids.installAppUpdate.hidden,true);
    await f.ids.checkAppUpdate.listeners.click();
    assert.equal(f.counts().checks,1);
    assert.equal(f.ids.appUpdateStatus.textContent,`Доступна версия ${version} (установлена ${currentVersion}).`);
    assert.equal(f.ids.installAppUpdate.hidden,false);
    await f.ids.installAppUpdate.listeners.click();
    assert.equal(f.counts().downloads,0);
    f.approve(true);
    await f.ids.installAppUpdate.listeners.click();
    assert.equal(f.counts().downloads,1);
  }
});
test('Preview rotation verifies the signed payload behind the update button',async t=>{
  const {vectors}=require('./fixtures/preview-rotation.cjs');
  const {verifyPreviewPayload,verifyPreviewRelease,requirePreviewKey}=require('../preview-release.cjs');
  const {bridge,next,oldKey,newKey,manual,upgrade,other,mismatch,unbound}=vectors();
  const dir=fs.mkdtempSync(path.join(require('node:os').tmpdir(),'rotation-'));
  t.after(()=>fs.rmSync(dir,{recursive:true,force:true}));
  const payload=path.join(dir,'fixture.bin');
  assert.throws(()=>requirePreviewKey(newKey),/ключ/);
  fs.writeFileSync(payload,manual.body);
  const digest=require('node:crypto').createHash('sha256').update(manual.body).digest('hex');
  assert.throws(()=>verifyPreviewRelease(payload,newKey,manual.signature,manual.document,digest),/ключ/);
  assert.throws(()=>requirePreviewKey('invalid'),/формат/);
  assert.throws(()=>verifyPreviewPayload(payload,oldKey,manual.signature,manual.document,bridge),/Подпись/);
  verifyPreviewPayload(payload,newKey,manual.signature,manual.document,bridge);
  fs.writeFileSync(payload,upgrade.body);
  const check=sample=>verifyPreviewPayload(payload,newKey,sample.signature,sample.document,next);
  for(const invalid of [other,mismatch,unbound])assert.throws(()=>check(invalid),/Подпис/);
  const changed=structuredClone(upgrade);
  changed.document.platforms['windows-x86_64'].url=manual.document.platforms['windows-x86_64'].url;
  assert.throws(()=>check(changed),/Манифест/);
  assert.throws(()=>check({...upgrade,signature:other.signature}),/Манифест/);
  assert.throws(()=>check({...upgrade,document:{...upgrade.document,version:bridge}}),/Манифест/);
  let accepted=0;
  const ui=await fixture({preview:true,currentVersion:bridge,version:next,
    verifyDownload(){check(upgrade);accepted++;}});
  await ui.ids.checkAppUpdate.listeners.click();
  ui.approve(true);
  fs.writeFileSync(payload,'changed');
  await ui.ids.installAppUpdate.listeners.click();
  assert.equal(accepted,0);
  assert.match(ui.ids.appUpdateStatus.textContent,/Обновление не установлено.*Подпись/);
  assert.equal(ui.ids.installAppUpdate.disabled,false);
  fs.writeFileSync(payload,upgrade.body);
  await ui.ids.installAppUpdate.listeners.click();
  assert.equal(accepted,1);
  assert.match(ui.ids.appUpdateStatus.textContent,/передано установщику/);
});

test('Preview refuses an unconfigured channel and a release outside Preview',async()=>{
  const empty=await fixture({preview:true,configured:false});
  await empty.ids.checkAppUpdate.listeners.click();
  assert.equal(empty.counts().checks,0);
  assert.equal(empty.ids.installAppUpdate.hidden,true);
  for(const [currentVersion,version] of [
    ['2.0.0-preview.12','2.0.0-preview.13'],
    ['2.0.0-preview.13','2.0.0-preview.15'],
    ['2.0.0-preview.15','2.0.0'],
    ['2.0.0-preview.15','2.1.0-preview.16'],
    ['2.0.0-preview.15','2.0.0-preview.15'],
    ['2.0.0-preview.16','2.0.0-preview.15'],
    ['2.0.0-preview.15','2.0.0-preview.4294967296']
  ]) {
    const wrong=await fixture({preview:true,currentVersion,version});
    await wrong.ids.checkAppUpdate.listeners.click();
    assert.equal(wrong.ids.installAppUpdate.hidden,true);
    wrong.approve(true);
    await wrong.ids.installAppUpdate.listeners.click();
    assert.equal(wrong.counts().downloads,0);
    assert.equal(wrong.counts().closed,1);
  }
});

test('the update blocker describes actual operation types without starting an installer',async()=>{
 for(const [kind,op,reason] of [['reads','unified_reports',/чтения/],['reads','native_parts_import_preview',/проверки Excel/],['saves','native_parts_import_apply',/сохранения/],['reads','shared_workspace_sync',/синхронизации/]]){
  const f=await fixture();f.approve(true);
  Object.assign(f.ctx.window.tauriOperations,{[kind]:1,activeCommands:[op]});
  await f.ids.installAppUpdate.listeners.click();
  assert.match(f.ids.appUpdateStatus.textContent,reason);assert.equal(f.counts().downloads,0);
 }
});
