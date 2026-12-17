'use strict';
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const test=require('node:test');
const workflows=path.resolve(__dirname,'../../.github/workflows');

test('desktop Node requirements agree with the locked package and the Windows build',()=>{
 const manifest=require('../package.json');
 const lock=require('../package-lock.json');
 const ci=fs.readFileSync(path.join(workflows,'tauri-windows.yml'),'utf8');
 const version=ci.match(/node-version:\s*["']?(\d+\.\d+\.\d+)/)?.[1];
 assert.ok(version,'the desktop Windows build must name a tested Node version');
 assert.deepEqual(lock.packages[''].engines,manifest.engines);
 const major=Number(version.split('.')[0]);
 assert.equal(manifest.engines.node,'>='+version+' <'+(major+1));
});

test('remote workflow actions resolve to immutable commits',()=>{
 const files=fs.readdirSync(workflows).filter(name=>/\.ya?ml$/.test(name));
 let actions=0;
 for(const file of files){
  const source=fs.readFileSync(path.join(workflows,file),'utf8');
  for(const [,action] of source.matchAll(/^\s*(?:-\s*)?uses:\s*["']?([^\s"']+)/gm)){
   if(action.startsWith('./'))continue;
   assert.match(action,/@[a-f0-9]{40}$/,file+' uses '+action);
   actions++;
  }
 }
 assert.ok(actions>0);
});

test('shared Rust dependencies stay on the same patch within each release line',()=>{
 const versions=new Map();
 for(const project of ['src-tauri','storage-core','import-core']){
  const lock=fs.readFileSync(path.join(__dirname,'..',project,'Cargo.lock'),'utf8');
  for(const block of lock.split('[[package]]')){
   if(!block.includes('source = "registry+'))continue;
   const name=block.match(/^name = "([^"]+)"/m)?.[1];
   const version=block.match(/^version = "((\d+\.\d+)\.[^"]+)"/m);
   assert.ok(name&&version,project+' has an invalid registry entry');
   const key=name+'@'+version[2];
   if(!versions.has(key))versions.set(key,new Map());
   const projects=versions.get(key);
   if(!projects.has(project))projects.set(project,new Set());
   projects.get(project).add(version[1]);
  }
 }
 assert.ok(versions.size);
 for(const [name,projects] of versions){
  const [[first,expected],...others]=projects;
  for(const [project,actual] of others)assert.deepEqual(actual,expected,name+' differs between '+first+' and '+project);
 }
});
