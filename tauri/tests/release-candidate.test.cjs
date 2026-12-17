'use strict';
const test=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');

test('current Tauri version is synchronized and has concrete versioned release notes',()=>{
 const config=JSON.parse(fs.readFileSync(path.join(__dirname,'../src-tauri/tauri.conf.json'),'utf8'));
 const pkg=JSON.parse(fs.readFileSync(path.join(__dirname,'../package.json'),'utf8'));
 const cargo=fs.readFileSync(path.join(__dirname,'../src-tauri/Cargo.toml'),'utf8');
 const v=cargo.match(/^version\s*=\s*"([^"]+)"/m);
 assert.ok(v,'Cargo package version must be defined');
 assert.equal(config.version,pkg.version);
 assert.equal(config.version,v[1]);
 const filename=path.join(__dirname,'../release-notes',config.version+'.md');
 assert.ok(fs.existsSync(filename),'Every candidate needs version-specific changelog');
 const notes=fs.readFileSync(filename,'utf8');
 assert.match(notes,/^#\s+.+/m);
 assert.match(notes,/^[-*]\s+.+/m);
 assert.match(notes,/## Что добавлено/);
 assert.match(notes,/## Обновление и ограничения/);
 assert.ok(notes.length>400,'No generic placeholder is allowed for a release');
});

test('signed upgrades require a pinned release from this project and never an icon fixture',()=>{
 const read=file=>fs.readFileSync(path.resolve(__dirname,file),'utf8');
 const candidate=JSON.parse(read('../package.json')).version;
 const script=read('windows_icon.ps1');
 const {version,sha256}=JSON.parse(read('published-windows.json'));
 assert.match(script,/published-windows\.json/);
 assert.match(script,/\$oldDigest -ne \$published\.sha256/);
 assert.match(script,/\[version\]\$baseline -ge \[version\]\$env:EXPECTED_VERSION/);
 assert.match(script,/github\.com\/v2029944-ui\/analiz\/releases\/download/);
 assert.match(script,/\$oldHash -ne \$env:ICON_FIXTURE_SHA256/);
 assert.notEqual(JSON.parse(read('icon-fixture.json')).version,candidate);
 for(const file of ['../../README.md','../README.md']){
  const published=read(file).match(/releases\/download\/tauri-v(\d+\.\d+\.\d+)\/Analiz-rabot-Tauri-Windows-x64-setup\.exe/)?.[1];
  if(version===null){
   assert.equal(sha256,null);
   assert.equal(published,undefined,'No published installer may be advertised without a pin');
   assert.match(candidate,/^2\.\d+\.\d+-preview\.\d+$/);
  }else{
   assert.match(version,/^2\.\d+\.\d+$/);
   assert.notEqual(version,candidate);
   assert.match(sha256,/^[a-f0-9]{64}$/);
   assert.ok(published,'Missing Windows installer in '+file);
   if(published!==candidate)assert.equal(version,published,'Update the signed upgrade baseline and installer hash');
  }
 }
});
