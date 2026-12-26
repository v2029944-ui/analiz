'use strict';
const test=require('node:test');
const assert=require('node:assert/strict');
const vm=require('node:vm');
const fs=require('node:fs');
const path=require('node:path');

test('folder watcher does not notify after unsubscribe while scan is in flight',async()=>{
  let calls=0,resolvePending,poll,changes=0;
  const listingOptions=[];
  const window={__TAURI__:{
    core:{invoke:async (name,args)=>{
      if(name!=='list_excel')return {ok:true};
      listingOptions.push(args.background ?? false);
      if(++calls===1)return {folder:'C:/Reports',files:[{name:'Day.xlsx',signature:'old'}]};
      if(args.background)return new Promise(resolve=>{resolvePending=resolve;});
      return {folder:'C:/Reports',files:[]};
    }},
    dialog:{open:async()=>null}
  }};
  vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../bridge.js'),'utf8'),{
    window,setInterval:fn=>{poll=fn;return 1;},clearInterval:()=>{}
  });
  const unsubscribe=window.desktopAPI.onFilesChanged(()=>changes++);
  await new Promise(resolve=>setImmediate(resolve));
  assert.equal(changes,0);
  const pendingPoll=poll();
  assert.equal(calls,2);
  unsubscribe();
  resolvePending({folder:'C:/Reports',files:[{name:'Day.xlsx',signature:'new'}]});
  await pendingPoll;
  assert.equal(changes,0,'Unsubscribed watcher must not emit delayed change');
  await window.desktopAPI.list();
  assert.deepEqual(listingOptions,[true,true,false]);
});

test('a saved Excel rule refreshes its row even if the workbook has not changed',async()=>{
 let poll,changes=0;
 const file={name:'Day.xlsx',signature:'old',nativeSignature:'same'};
 const listing={folder:'C:/Reports',files:[file],revision:9,rules:{}};
 const window={__TAURI__:{
  core:{invoke:async (command,args)=>{
   assert.equal(command,'list_excel');assert.equal(args.background,true);
   return structuredClone(listing);
  }},
  dialog:{open:async()=>null}
 }};
 vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../bridge.js'),'utf8'),{
  window,setInterval:fn=>{poll=fn;return 1;},clearInterval:()=>{}
 });
 const stop=window.desktopAPI.onFilesChanged(()=>changes++);
 await new Promise(resolve=>setImmediate(resolve));
 assert.equal(changes,0);
 listing.revision++;
 listing.rules[file.name]={type:'day',format:'legacy',start:'2025-02-01',sheet:''};
 await poll();assert.equal(changes,1,'The row has a rule now');
 listing.revision++;
 await poll();assert.equal(changes,1,'An unrelated SQLite write is not a folder change');
 listing.rules['absent.xlsx']={...listing.rules[file.name]};
 await poll();assert.equal(changes,1,'A rule for a missing file does not affect this listing');
 listing.rules[file.name].start='2025-03-01';listing.revision++;
 await poll();assert.equal(changes,2,'A different rule invalidates the previous result');
 delete listing.rules[file.name];listing.revision++;
 await poll();assert.equal(changes,3,'Removing a rule also changes the row');
 stop();
});

test('Preview reconciles the first listing after each opt-in even if the change predates that poll',async()=>{
 let poll,signature='between enable and subscription',events=0;
 const window={__TAURI__:{
  core:{invoke:async (command,args)=>{
   assert.equal(command,'list_excel');assert.equal(args.background,true);
   return {folder:'C:/Reports',files:[{name:'Day.xlsx',nativeSignature:signature}]};
  }},
  dialog:{open:async()=>null}
 }};
 vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../bridge.js'),'utf8'),{
  window,setInterval:fn=>{poll=fn;return 1;},clearInterval:()=>{}
 });
 const subscribe=()=>window.desktopAPI.onFilesChanged(()=>events++,{reconcileInitial:true});
 const stop=subscribe();
 await new Promise(resolve=>setImmediate(resolve));assert.equal(events,1);
 await poll();assert.equal(events,1);
 signature='changed';await poll();assert.equal(events,2);
 stop();signature='while paused';await poll();assert.equal(events,2);
 const pause=subscribe();await new Promise(resolve=>setImmediate(resolve));
 assert.equal(events,3);await poll();assert.equal(events,3);
 pause();subscribe()();await new Promise(resolve=>setImmediate(resolve));assert.equal(events,3);
});
