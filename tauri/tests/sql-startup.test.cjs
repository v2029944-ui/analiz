'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path'),os=require('node:os');
const {prepare}=require('../prepare.cjs');
test('installed and GUI-test applications open the canonical index directly',()=>{
 for(const file of ['src-tauri/tauri.conf.json','tests/ci-webview2.json'])assert.equal(JSON.parse(fs.readFileSync(path.join(__dirname,'..',file),'utf8')).app.windows[0].url,'index.html');
});
test('the 2.0 preview has its own Windows identity and the same desktop entry and sizing',()=>{
 const stable=require('../src-tauri/tauri.conf.json'),preview=require('../src-tauri/tauri.preview.conf.json');
 assert.notEqual(preview.identifier,stable.identifier);
 assert.equal(preview.identifier,'local.analiz.rabot.tauri.preview.ab');
 assert.match(preview.version,/^2\.0\.0-preview\.[0-9]+$/);
 assert.deepEqual(preview.app.windows,[{...stable.app.windows[0],title:preview.productName}]);
});
test('clean rebuild removes obsolete routes and startup preference without touching unrelated files',()=>{
 const output=fs.mkdtempSync(path.join(os.tmpdir(),'single-startup-'));
 try{
  for(const file of ['startup.html','native-workspace.html','tauri-startup.js','tauri-startup-preference.js','tauri-native-reader.js'])fs.writeFileSync(path.join(output,file),'obsolete');
  fs.writeFileSync(path.join(output,'keep.txt'),'unrelated');fs.writeFileSync(path.join(output,'user-file.js'),'unrelated script');prepare({output});
  assert.deepEqual(fs.readdirSync(output).filter(file=>file.endsWith('.html')),['index.html']);
  assert.ok(!fs.existsSync(path.join(output,'tauri-startup.js')));assert.ok(!fs.existsSync(path.join(output,'tauri-native-reader.js')));
  assert.equal(fs.readFileSync(path.join(output,'keep.txt'),'utf8'),'unrelated');assert.equal(fs.readFileSync(path.join(output,'user-file.js'),'utf8'),'unrelated script');
  assert.doesNotMatch(fs.readFileSync(path.join(output,'index.html'),'utf8'),/sqlStartupPreference|startup-preference|native-workspace|legacyWorkspaceLink/);
 }finally{fs.rmSync(output,{recursive:true,force:true});}
});

test('the default installer frontend contains exactly the current generated files after rebuilding',()=>{
 const root=fs.mkdtempSync(path.join(os.tmpdir(),'tauri-distribution-'));
 try{
  const tauri=path.join(__dirname,'..'),copy=path.join(root,'tauri'),output=path.join(copy,'web');
  fs.cpSync(tauri,copy,{recursive:true,filter:file=>{
   const [top]=path.relative(tauri,file).split(path.sep);
   return !top||['assets','workspace','tsconfig.workspace.json'].includes(top)||/\.(?:js|cjs|css|html)$/.test(top);
  }});
  for(const name of ['typescript','react','react-dom','scheduler','esbuild','@esbuild']){
   fs.cpSync(path.join(tauri,'node_modules',name),path.join(copy,'node_modules',name),{recursive:true});
  }
  fs.copyFileSync(path.join(tauri,'../index.html'),path.join(root,'index.html'));
  // Run the real CLI in its own process. Otherwise the copied esbuild worker
  // keeps its executable locked on Windows until the test process exits.
  const prepareDistribution=()=>require('node:child_process').execFileSync(
   process.execPath,[path.join(copy,'prepare.cjs')],{cwd:copy,windowsHide:true}
  );
  prepareDistribution();
  const entries=()=>fs.readdirSync(output,{recursive:true}).sort();
  const expected=entries();
  assert.ok(expected.includes('tauri-workspace.js')&&expected.includes('tauri-workspace.css'));
  const bundle=fs.readFileSync(path.join(output,'tauri-workspace.js'),'utf8');
  assert.match(bundle,/analizWorkspace/);
  assert.equal(bundle.includes('react.development.js'),false);
  for(const name of ['tauri-retired-extra.js','assets/fonts/embedded-999.woff2','assets/figma/obsolete.png','legacy/index.html']){
   const file=path.join(output,name);
   fs.mkdirSync(path.dirname(file),{recursive:true});
   fs.writeFileSync(file,'obsolete generated resource');
  }
  prepareDistribution();
  assert.deepEqual(entries(),expected);
 }finally{fs.rmSync(root,{recursive:true,force:true,maxRetries:3});}
});

test('the personal projection writer does not depend on the startup dispatcher that holds the gate', () => {
  const database = path.join(__dirname, '../src-tauri/src/database');
  const writer = fs.readFileSync(path.join(database, 'personal_projection.rs'), 'utf8');
  assert.doesNotMatch(writer, /\bstartup_indexes\b|\bindex_unified_startup_(?:type|page)\b/);
});
