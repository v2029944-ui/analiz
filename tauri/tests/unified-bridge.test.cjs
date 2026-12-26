'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm'),path=require('node:path');
const {execFileSync,spawnSync}=require('node:child_process');
const {tmpdir}=require('node:os');

test('IPC declarations match Rust and type-check bridge calls',()=>{
 const cwd=path.resolve(__dirname,'..');
 execFileSync(process.execPath,['check-ipc.cjs'],{cwd});
 execFileSync(process.execPath,[require.resolve('typescript/bin/tsc'),'--project','tsconfig.ipc.json'],{cwd});
});

test('IPC checks accept Windows line endings and reject Rust or bridge contract drift',t=>{
 const source=path.resolve(__dirname,'..');
 const cwd=fs.mkdtempSync(path.join(tmpdir(),'analiz-ipc-'));
 t.after(()=>fs.rmSync(cwd,{recursive:true,force:true}));
 const declaration='ipc-contract.d.ts';
 const worksheets='src-tauri/src/commands/import/mod.rs';
 const indexPage='src-tauri/src/commands/native_analysis_queries.rs';
 const deletion='src-tauri/src/management/unified_data_admin.rs';
 const groups='src-tauri/src/commands/unified_management.rs';
 const storage='src-tauri/src/storage.rs';
 const main='src-tauri/src/main.rs';
 for(const file of [
  'check-ipc.cjs',
  declaration,
  'src-tauri/src/commands/unified_commands.rs',
  'src-tauri/src/commands/native_management.rs',
  'src-tauri/src/commands/native_reference_changes.rs',
  'src-tauri/src/commands/native_coverage.rs',
  'src-tauri/src/commands/native_pagination.rs',
  'src-tauri/src/analytics/presentation/analysis_coverage.rs',
  'src-tauri/src/commands/native_advanced_analysis.rs',
  'src-tauri/src/analytics/analytics.rs',
  'src-tauri/src/analytics/calendar/mod.rs',
  'src-tauri/src/analytics/calendar/year.rs',
  'src-tauri/src/commands/import/parts_watch.rs',
  'src-tauri/src/commands/import/form.rs',
  'src-tauri/src/analytics/daily/daily_scope.rs',
  'src-tauri/src/reports/part_sources.rs',
  'src-tauri/src/commands/personal/managed_reports.rs',
  ...['mod','workbook','database','registry','document','summary','exchange/report_csv','import','session']
    .map(file=>'src-tauri/src/reports/managed/'+file+'.rs'),
  'src-tauri/src/analytics/daily/daily_source.rs',
  'src-tauri/src/analytics/daily/daily_filter_context.rs',
  'src-tauri/src/commands/native_shared_runtime.rs',
  'src-tauri/src/commands/isolated_smoke.rs',
  'src-tauri/src/commands/personal/personal_switch_smoke.rs',
  'src-tauri/src/commands/personal/personal_switch_settings.rs',
  'src-tauri/src/shared/shared_runtime.rs',
  'src-tauri/src/analytics/ranges.rs',
  'src-tauri/src/analytics/trends.rs',
  'src-tauri/src/analytics/comparison.rs',
  'src-tauri/src/analytics/changes.rs',
  'src-tauri/src/analytics/presentation/advanced_analysis.rs',
  'src-tauri/src/analytics/presentation/unified_analytics.rs',
  'src-tauri/src/analytics/presentation/reference_changes.rs',
  storage,
  'src-tauri/src/management/management.rs',
  'src-tauri/src/database/recovery.rs',
  'src-tauri/src/database/activation.rs',
  'src-tauri/src/database/personal_wal_start.rs',
  'src-tauri/src/shared/shared_parts_import.rs',
  'src-tauri/src/import/import_apply.rs',
  'import-core/src/prepared.rs',
  'import-core/src/wide.rs',
  'import-core/src/legacy_layout.rs',
  main,
  deletion,
  groups,
  worksheets,
  indexPage,
  'bridge.js',
  'bridge-window.d.ts',
  'tsconfig.ipc.json'
 ]){
  const destination=path.join(cwd,file);
  fs.mkdirSync(path.dirname(destination),{recursive:true});
  const contents=fs.readFileSync(path.join(source,file),'utf8');
  fs.writeFileSync(destination,contents.replace(/\r?\n/g,'\r\n'));
 }
 const run=()=>spawnSync(process.execPath,['check-ipc.cjs'],{cwd,encoding:'utf8'});
 const windows=run();
 assert.equal(windows.status,0,windows.stderr);

 // Wrapping a serde attribute must preserve its options, including the
 // distinction between a missing field and a field accepting explicit null.
 const rules=path.join(cwd,storage);
 const originalRules=fs.readFileSync(rules,'utf8');
 const wrapped=/,\s*deserialize_with\s*=\s*"present_option"/;
 assert.match(originalRules,wrapped);
 fs.writeFileSync(rules,originalRules.replace(wrapped,',\r\n        skip_deserializing'));
 const unsupported=run();
 assert.equal(unsupported.status,1);
 assert.match(unsupported.stderr,/Unsupported serde declaration for Rule/);
 fs.writeFileSync(rules,originalRules);

 const formula=path.join(cwd,'src-tauri/src/reports/managed/registry.rs');
 const originalFormula=fs.readFileSync(formula,'utf8');
 for(const [before,after] of [
  ['with = "coefficient"','with = "other"'],
  ['out.serialize_str(&text)','out.serialize_f64(*value)'],
  ['String::deserialize(input)','f64::deserialize(input)']
 ]){
  const changed=originalFormula.replace(before,after);
  assert.notEqual(changed,originalFormula);
  fs.writeFileSync(formula,changed);
  const refused=run();
  assert.equal(refused.status,1);
  assert.match(refused.stderr,/Unsupported Formula/);
 }
 fs.writeFileSync(formula,originalFormula);

 for(const [file,before,after] of [
  [declaration,'revision: number;','revision: string;'],
  [declaration,'factor: string','factor: number'],
  ['src-tauri/src/shared/shared_parts_import.rs', /#\[serde\(skip\)\]\s+pub watch_layout: [^\r\n]+,/, 'pub watch_layout: String,'],
  ['src-tauri/src/shared/shared_parts_import.rs', 'pub review_token: String,', '#[serde(skip)]\r\n    pub review_token: String,'],
  ['src-tauri/src/reports/managed/import.rs','pub together: bool,','pub together: String,'],
  ['src-tauri/src/reports/managed/session.rs','selection: String,','selected: String,'],
  ['src-tauri/src/reports/managed/summary.rs','pub trend: bool,','pub trend: String,'],
  ['src-tauri/src/reports/managed/exchange/report_csv.rs','pub rows: Vec<Vec<String>>,','pub rows: Vec<String>,'],
  ['src-tauri/src/reports/managed/registry.rs','numerator: usize','numerator: String'],
  [storage,wrapped,''],
  [worksheets,/rename\s*=\s*"dailyWide"/,'rename = "wideDaily"'],
  [indexPage,'structure_limit: usize => "structureLimit"','structure_limit: String => "structureLimit"'],
  [indexPage,'structure_limit: usize => "structureLimit"','structure_limit: usize => "limit"'],
  [indexPage,'processed: usize','processed_count: usize'],
  [main,'revision: Option<i64>,','revision: i64,'],
  [deletion,/Selected(?=\s*\{\s*ids:)/,'Chosen'],
  [groups,/Delete(?=\s*\{\s*group:)/,'Remove'],
  [groups,/delete_descendants:\s*bool,/,'delete_descendants: String,']
 ]){
  const destination=path.join(cwd,file);
  const contents=fs.readFileSync(destination,'utf8');
  // Use wire-visible changes so the regenerated declaration must differ.
  const changed=contents.replace(before,after);
  assert.notEqual(changed,contents);
  fs.writeFileSync(destination,changed);
  const stale=run();
  assert.equal(stale.status,1);
  assert.match(stale.stderr,/IPC contract changed/);
  fs.writeFileSync(destination,contents);
 }

 const entry=path.join(cwd,main);
 const registered=fs.readFileSync(entry,'utf8');
 fs.writeFileSync(entry,registered.replace(/^(\s*)native_delete_report,/m,'$1unregistered_test_command,'));
 const missing=run();
 assert.equal(missing.status,1);
 assert.match(missing.stderr,/IPC command is not registered: native_delete_report/);
 fs.writeFileSync(entry,registered);

 const bridge=path.join(cwd,'bridge.js');
 const contents=fs.readFileSync(bridge,'utf8');
 const withTypos=contents
  .replace("'native_import_sheets',{source,...(rule?{rule}:{})})",
   "'native_import_sheets',{soruce:source,...(rule?{rule}:{})}).then(sheets=>sheets[0].dailyWdie)")
  .replace("'native_analysis_index_page',{revision,reportType,after,limit})",
   "'native_analysis_index_page',{revision,reportTpye:reportType,after,limit}).then(page=>page.procesed)")
  .replace("'unified_clear_reports',{revision,",
   "'unified_clear_reports',{revision:null,")
  .replace("'unified_report_deletion_count',{revision,scope})",
   "'unified_report_deletion_count',{revision,scope:{kind:'unknown'}})")
  .replace("'native_legacy_import_apply',{source,options,reviewToken,confirmation,...(attemptId?{attemptId}:{})},onProgress,signal)",
   "'native_legacy_import_apply',{source,options,reviewToken,confrimation:confirmation,...(attemptId?{attemptId}:{})},onProgress,signal)")
  .replace("'reference_summary_csv',{request,destination},'saves')",
   "'reference_summary_csv',{request,destinatoin:destination},'saves')")
  .replace("'unified_group_tree_edit',{revision,action,",
   "'unified_group_tree_edit',{revision,action:{kind:'delete',group:'one',deleteDescendants:true,confirmed:true},")
  .replace("'unified_groups_delete',{revision,handles,confirmedCount,backup,confirmed:true,",
   "'unified_groups_delete',{revision,handles,confirmedCount,backup,confirmed:'yes',")
  .replace("'native_personal_rename_parts_source',args,'saves')",
   "'native_personal_rename_parts_source',{...args,generation:7},'saves')")
  .replace("'native_folder_import_apply',{request,reviewToken},'saves')",
   "'native_folder_import_apply',{request,reviewTokne:reviewToken},'saves').then(receipt=>receipt.reportCount)");
 assert.notEqual(withTypos,contents);
 fs.writeFileSync(bridge,withTypos);
 const invalid=spawnSync(process.execPath,[require.resolve('typescript/bin/tsc'),'--project','tsconfig.ipc.json'],{cwd,encoding:'utf8'});
 assert.equal(invalid.status,2,invalid.stderr);
 for(const typo of ['soruce','dailyWdie','reportTpye','procesed','reviewTokne','reportCount','confrimation','destinatoin','deleteDescendants','generation']){
  assert.match(invalid.stdout,new RegExp(`Property '${typo}'|'${typo}' does not exist`));
 }
 assert.match(invalid.stdout,/Type 'null' is not assignable to type 'number'/);
 assert.match(invalid.stdout,/Type 'string' is not assignable to type 'boolean'/);
 assert.match(invalid.stdout,/Type '"unknown"' is not assignable to type/);
});

function mount(handle=async()=>({ok:true})){const calls=[],events=[];const window={__TAURI__:{core:{invoke:async(command,args)=>{calls.push({command,args});return handle(command,args);}},dialog:{open:async()=>null,save:async()=>null}},dispatchEvent:event=>events.push(event)};class CustomEvent{constructor(type,init){this.type=type;this.detail=init.detail;}}vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../bridge.js'),'utf8'),{window,CustomEvent});return{api:window.desktopAPI,calls,events};}
test('worksheet metadata discovery is a tracked read with the original source path',async()=>{
 const m=mount();await m.api.nativeImportSheets('C:/Excel/quarters.xlsx');
 assert.deepEqual(JSON.parse(JSON.stringify(m.calls[0])),{command:'native_import_sheets',args:{source:'C:/Excel/quarters.xlsx'}});
 assert.equal(m.events.at(-1).detail.reads,0);
});
test('unified reads retain bounded cursors and complete server filters',async()=>{const m=mount(),request={revision:7,source:'daily'},options={search:'строка',direction:'down',sort:'amountDesc'};await m.api.unifiedChangesPage(request,options,'opaque');await m.api.unifiedNameOptions(7,'Ёж','next',50);await m.api.managementReportPage(7,{organization:'А'},null,50);assert.deepEqual(JSON.parse(JSON.stringify(m.calls)),[{command:'unified_changes_page',args:{request,options,after:'opaque'}},{command:'unified_name_options',args:{revision:7,search:'Ёж',after:'next',limit:50}},{command:'unified_report_page',args:{revision:7,filter:{organization:'А'},after:null,limit:50}}]);assert.equal(m.events.at(-1).detail.reads,0);});

test('cache diagnostics read native counters and preserve a cancellation code',async()=>{
 const counters={snapshot:{hits:9,queuedReads:1},catalog:{hits:3},processRetainedTempBytes:16384};
 const cancelled={code:'cancelled',message:'Чтение аналитики отменено.'};
 const m=mount(async command=>{
  if(command==='analysis_cache_diagnostics')return counters;
  throw cancelled;
 });
 assert.equal(await m.api.analysisCacheDiagnostics(),counters);
 await assert.rejects(m.api.referenceChanges({revision:7}),error=>error.code==='cancelled');
 assert.equal(m.events.at(-1).detail.reads,0);
});

test('daily summary sends both ranges with the same source and revision',async()=>{
 const request={
  revision:17,data:{source_id:'source-a'},organizations:['Север'],
  base:{from:'2024-01-01',to:'2024-01-07'},current:{from:'2024-01-08',to:'2024-01-14'}
 };
 const selectedNames={excludeGroups:['group:g']};
 const response={revision:17,data:request.data,base:{total:{amount:130}},current:{available_reports:0}};
 const m=mount(async()=>response);
 assert.equal(await m.api.nativeDailyAnalysisSummary(request,selectedNames),response);
 assert.deepEqual(JSON.parse(JSON.stringify(m.calls)),[
  {command:'native_daily_analysis_summary',args:{request,selectedNames}}
 ]);
 assert.equal(m.events.at(-1).detail.reads,0);
});

test('daily changes page and CSV use the same captured source, windows and filters',async()=>{
 const request={
  scope:{revision:17,data:{source_id:'source-a'},organizations:['Север'],
   base:{from:'2024-01-01',to:'2024-01-07'},current:{from:'2024-01-08',to:'2024-01-14'}},
  metric:'amount',percent:30,min_count:5,min_amount:1000,kind:'up',search:'Монтаж',sort:'percent',page:1
 };
 const destination='C:/Exports/changes.csv';
 const {api,calls,events}=mount();
 await api.nativeDailyChanges(request);
 await api.nativeDailyChangesCsv(request,destination);
 assert.deepEqual(JSON.parse(JSON.stringify(calls)),[
  {command:'native_daily_changes',args:{request}},
  {command:'native_daily_changes_csv',args:{request,destination}}
 ]);
 assert.deepEqual(events.filter(event=>event.detail.saves>0).map(event=>event.detail.command),[
  'native_daily_changes_csv'
 ]);
});

test('daily comparison and group page forward the same source, revision and windows',async()=>{
 const request={
  revision:17,data:{source_id:'source-a'},organizations:['Север'],
  base:{from:'2024-01-01',to:'2024-01-07'},current:{from:'2024-01-08',to:'2024-01-14'}
 };
 const args={request,selectedNames:['Группа']};
 const page={...args,organization:'Север',pageIndex:0,limit:50};
 const {api,calls}=mount();
 await api.nativeDailyAnalysisCompare(args);
 await api.nativeDailyAnalysisCompareWindow(page);
 assert.deepEqual(calls,[
  {command:'native_daily_analysis_compare',args},
  {command:'native_daily_analysis_compare_window',args:page}
 ]);
});

test('daily trends cancel the superseded source and deliver the other request independently',async()=>{
 const pending=[];
 const sent=[];
 const window={__TAURI__:{
  core:{Channel:class{},invoke:(command,args)=>new Promise((resolve,reject)=>pending.push({command,args,resolve,reject}))},
  dialog:{open:async()=>null},
  event:{emit:async name=>sent.push(name)}
 }};
 vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../bridge.js'),'utf8'),{window});
 const request={
  revision:17,data:{source_id:'source-a'},organizations:['Север'],
  range:{from:'2024-01-01',to:'2024-01-07'},grouping:'week',target:{kind:'works',keys:['group:g']}
 };
 const first=new AbortController();
 const previous=window.desktopAPI.nativeDailyAnalysisTrends({request,selectedNames:['Группа']},first.signal);
 first.abort();
 const next={...request,data:{source_id:'source-b'}};
 const current=window.desktopAPI.nativeDailyAnalysisTrends({request:next,selectedNames:['Группа']});
 assert.deepEqual(pending.map(call=>[call.command,call.args.request]),[
  ['native_daily_analysis_trends',request],['native_daily_analysis_trends',next]
 ]);
 pending[0].args.control.onmessage('cancel-daily-trends-source-a');
 assert.deepEqual(sent,['cancel-daily-trends-source-a']);
 const result={kind:'works',timelines:[{key:'group:g',points:[{available_total:{amount:60}}]}]};
 pending[1].resolve(result);
 assert.equal(await current,result);
 pending[0].reject({code:'cancelled'});
 await assert.rejects(previous,error=>error.code==='cancelled');
});

test('work timelines send the ordered keys and scope in one read',async()=>{
 const m=mount(),keys=['group:g','work:Шины'],selectedNames=['Ремонт','Шины'];
 await m.api.nativeWorkTimelines(7,'day','2024-01-01','2024-01-07',['A'],keys,'week',selectedNames);
 assert.deepEqual(JSON.parse(JSON.stringify(m.calls)),[{
  command:'native_analysis_work_timelines',args:{revision:7,reportType:'day',from:'2024-01-01',to:'2024-01-07',
   organizations:['A'],keys,grouping:'week',selectedNames}
 }]);
 assert.equal(m.events.at(-1).detail.reads,0);
});
test('work timeline cancellation is delivered even before SQLite reports readiness',async()=>{
 const pending=[];
 const sent=[];
 const window={
  __TAURI__:{
   core:{Channel:class{},invoke:(command,args)=>new Promise(resolve=>pending.push({command,args,resolve}))},
   dialog:{open:async()=>null},
   event:{emit:async name=>{sent.push(name);}}
  }
 };
 vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../bridge.js'),'utf8'),{window});
 const controller=new AbortController();
 const series=window.desktopAPI.nativeWorkTimelines(
  7,'day','2024-01-01','2024-01-07',['A'],['work:Шины'],null,null,controller.signal
 );
 assert.equal(pending[0].command,'native_analysis_work_timelines');
 controller.abort();
 assert.deepEqual(sent,[]);
 pending[0].args.control.onmessage('work-timelines-cancel-7');
 assert.deepEqual(sent,['work-timelines-cancel-7']);
 pending[0].resolve([]);
 await series;
 pending[0].args.control.onmessage('work-timelines-cancel-obsolete');
 assert.deepEqual(sent,['work-timelines-cancel-7']);
});
test('a failed cancellation is diagnosed without exposing the event or replacing the read result',async()=>{
 const pending=[],warnings=[];
 const window={__TAURI__:{
  core:{Channel:class{},invoke:(command,args)=>new Promise(resolve=>pending.push({args,resolve}))},
  dialog:{open:async()=>null},
  event:{emit:async()=>{throw Error('private cancellation failure');}}
 }};
 vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../bridge.js'),'utf8'),{
  window,console:{warn:(...args)=>warnings.push(args)}
 });
 const controller=new AbortController();
 const series=window.desktopAPI.nativeWorkTimelines(
  7,'day','2024-01-01','2024-01-07',['A'],['work:Шины'],null,null,controller.signal
 );
 pending[0].args.control.onmessage('private cancellation event');
 controller.abort();
 pending[0].resolve([]);
 assert.deepEqual(await series,[]);
 assert.equal(window.tauriOperations.reads,0);
 assert.equal(warnings.length,1);
 assert.equal(warnings[0][1].code,'read-cancellation-failed');
 assert.equal(warnings[0][1].command,'native_analysis_work_timelines');
 assert.doesNotMatch(JSON.stringify(warnings),/private cancellation/);
});
test('direct pages carry absolute indices and exact server filters without invented cursors',async()=>{
 const m=mount(),request={revision:7,source:'daily'},options={search:'Работа'},before={from:'2024-01-01',to:'2024-01-31'};
 await m.api.unifiedNameOptionsAtPage(7,'Ёж',6,10);
 await m.api.unifiedChangesPageAtPage(request,options,3);
 await m.api.unifiedPatternPageAtPage(request,'regularity',4,options,2);
 await m.api.nativeCompositionPageAtPage(request,before,'contributions','amount',4);
 await m.api.unifiedComparisonWindow(request,before,'А',6,10);
 await m.api.managementReportWindow(7,{organization:'А'},4,50);
 await m.api.managementReportOrgWindow(7,'r1',2,50);
 await m.api.nativeQualityMatrixReportsAtPage(7,'day','2024-01-01','А',3,20);
 assert.deepEqual(m.calls.map(c=>c.args.pageIndex),[6,3,2,4,6,4,2,3]);
 assert.ok(m.calls.slice(0,4).every(c=>c.args.after===null));
 assert.equal(m.calls[4].command,'unified_comparison_window');assert.equal(m.calls[5].command,'unified_report_window');assert.equal(m.calls[6].command,'unified_report_org_window');assert.equal(m.calls[7].command,'native_quality_matrix_reports_at_page');
 assert.equal(m.calls[0].args.limit,10);assert.equal(m.calls[4].args.limit,10);assert.equal(m.calls[3].args.structureLimit,null);assert.equal(m.events.at(-1).detail.saves,0);
 const args={request,options:{search:'',status:'all',range_window:true},windowSize:4,pageIndex:3,dailyData:{source_id:'b'}};
 await m.api.unifiedDailyDeviationsPage(args);
 assert.deepEqual(JSON.parse(JSON.stringify(m.calls.at(-1))),{command:'unified_pattern_page',args:{...args,mode:'usual'}});
 const frequency={...args,options:{search:'Группа',status:'all',baseline:before}};
 await m.api.unifiedDailyFrequencyPage(frequency);
 assert.deepEqual(JSON.parse(JSON.stringify(m.calls.at(-1))),{command:'unified_pattern_page',args:{...frequency,mode:'regularity'}});
 assert.equal(m.calls[2].args.dailyData,undefined);
});
test('report detail cursor is optional and leaves the requested page and revision intact',async()=>{
 const m=mount();
 await m.api.managementReportRowsWindow(7,'r1',0,50);
 await m.api.managementReportRowsWindow(7,'r1',1,50,{after:58});
 await m.api.managementReportRowsWindow(7,'r1',0,50,{before:60});
 assert.deepEqual(JSON.parse(JSON.stringify(m.calls)),[
  {command:'unified_report_rows_window',args:{revision:7,id:'r1',pageIndex:0,limit:50}},
  {command:'unified_report_rows_window',args:{revision:7,id:'r1',pageIndex:1,limit:50,cursor:{after:58}}},
  {command:'unified_report_rows_window',args:{revision:7,id:'r1',pageIndex:0,limit:50,cursor:{before:60}}}
 ]);
});
test('atomic changes forward revision and review hash; deletion needs no backup destination',async()=>{const m=mount();await m.api.unifiedGroupsImport(7,'/groups.json','hash',true);await m.api.unifiedClearReports(7);await m.api.nativeDeleteReport(7,'one-report');assert.deepEqual(JSON.parse(JSON.stringify(m.calls)),[{command:'unified_groups_import',args:{revision:7,source:'/groups.json',hash:'hash',confirmed:true}},{command:'unified_clear_reports',args:{revision:7}},{command:'native_delete_report',args:{revision:7,id:'one-report'}}]);assert.equal(m.events.at(-1).detail.saves,0);});
test('group import forwards an explicit choice to skip recovery',async()=>{
 const m=mount();
 await m.api.unifiedGroupsImport(7,'/groups.json','hash',true,false);
 assert.deepEqual(JSON.parse(JSON.stringify(m.calls)),[{command:'unified_groups_import',
  args:{revision:7,source:'/groups.json',hash:'hash',confirmed:true,createRecovery:false}}]);
});
test('comparison, regularity and structure preserve added query options',async()=>{const m=mount(),request={revision:7},before={from:'2026-01-01',to:'2026-01-02'},options={search:'работа',status:'new'};await m.api.unifiedComparisonPage(request,before,'А','cursor',50);await m.api.unifiedPatternPage(request,'regularity',6,options,null);await m.api.nativeCompositionPage(request,before,'structure','count',null,20);assert.equal(m.calls[0].args.organization,'А');assert.equal(m.calls[1].args.windowSize,6);assert.equal(m.calls[1].args.options,options);assert.equal(m.calls[2].args.structureLimit,20);});
test('coverage forwards the requested page and source on the original interval',async()=>{
 const m=mount();
 for(const pageIndex of [0,11]) {
  await m.api.nativeQualityMatrixPage(7,'day','2024-01-01','2024-12-31',['А'],{source_id:'a'},pageIndex);
  assert.deepEqual(JSON.parse(JSON.stringify(m.calls.at(-1))),{command:'native_quality_matrix_page',
   args:{revision:7,reportType:'day',from:'2024-01-01',to:'2024-12-31',organizations:['А'],dailyData:{source_id:'a'},pageIndex}});
 }
});
test('quality evidence forwards bounded cells and opaque report cursors as reads',async()=>{const m=mount();await m.api.nativeQualityMatrixPage(7,'week','2024-12-30','2025-01-06',['А']);await m.api.nativeQualityMatrixReports(7,'week','2024-12-30','А','opaque',20);await m.api.nativeQualityMatrixReports(7,'day','2024-12-30',null);assert.deepEqual(JSON.parse(JSON.stringify(m.calls)),[{command:'native_quality_matrix_page',args:{revision:7,reportType:'week',from:'2024-12-30',to:'2025-01-06',organizations:['А']}},{command:'native_quality_matrix_reports',args:{revision:7,reportType:'week',start:'2024-12-30',organization:'А',after:'opaque',limit:20}},{command:'native_quality_matrix_reports',args:{revision:7,reportType:'day',start:'2024-12-30',organization:null,after:null,limit:20}}]);assert.equal(m.events.at(-1).detail.reads,0);assert.equal(m.events.at(-1).detail.saves,0);});

// The UI no longer offers these actions; isolated native recovery checks still
// use the same revision-independent source verification token and IPC routes.
test('recovery IPC remains available without exposing desktop restoration controls',async()=>{
 const m=mount(),hash='a'.repeat(64);
 await m.api.nativeRestoreCopy('/snapshot.sqlite3',hash,'/copy.sqlite3');
 await m.api.nativeRestoreSchedule('/snapshot.sqlite3',hash);
 await m.api.nativeRestoreSchedule('/snapshot.sqlite3',hash,null);
 await m.api.nativeRestoreCancel();
 assert.deepEqual(JSON.parse(JSON.stringify(m.calls)),[
  {command:'native_restore_copy',args:{source:'/snapshot.sqlite3',verification:hash,destination:'/copy.sqlite3'}},
  {command:'native_restore_schedule',args:{source:'/snapshot.sqlite3',verification:hash}},
  {command:'native_restore_schedule',args:{source:'/snapshot.sqlite3',verification:hash,revision:null}},
  {command:'native_restore_cancel',args:{}}
 ]);
 assert.equal(m.events.at(-1).detail.saves,0);
});

test('worksheet auto-rule metadata forwards only the selected native rule',async()=>{
 const m=mount(),rule={format:'auto',type:'week',start:'2024-02-05',sheet:'Second'};
 await m.api.nativeImportSheets('C:/Excel/two.xlsx',rule);
 assert.deepEqual(JSON.parse(JSON.stringify(m.calls[0])),{command:'native_import_sheets',args:{source:'C:/Excel/two.xlsx',rule}});
});

test('all-work series paging distinguishes keyed rows from selectable names',async()=>{
 const m=mount();
 await m.api.unifiedNameOptionsAtPage(7,'',1,8,true);
 await m.api.unifiedNameOptionsAtPage(7,'',1,8);
 assert.equal(m.calls[0].args.allSeries,true);
 assert.equal(m.calls[1].args.allSeries,undefined);
});

test('organization work pages carry the same scope, revision and absolute page as the detailed table',async()=>{
 const m=mount(),request={revision:7,source:'daily',displayType:'day',organizations:['B','A'],selectedNames:[],query:{from:'2025-03-01',to:'2025-03-02'}};
 await m.api.unifiedOrganizationWorkWindow(request,1,50);
 assert.deepEqual(JSON.parse(JSON.stringify(m.calls[0])),{command:'unified_organization_work_window',args:{request,pageIndex:1,limit:50}});
 assert.equal(m.events.at(-1).detail.reads,0);
});

test('critical IPC forwards reviewed requests, optional fields and native errors', async () => {
 const nativeError=Error('Stale SQLite revision');
 const m=mount(async command=>{if(command==='unified_delete_reports')throw nativeError;return {ok:true};});
 const importRequest={revision:7,session:'session-token',folder:'C:/Excel',name:'day.xlsx',signature:'file-signature'};
 const deletion={kind:'period',from:'2024-01-01',to:'2024-01-02'};
 const summaryRequest={revision:7,reportType:'day',organizations:['A'],from:'2024-01-02',to:'2024-01-02',
  baseFrom:'2024-01-01',baseTo:'2024-01-01',metric:'amount',percent:0,minCount:0,minAmount:0,kind:'all',search:'',sort:'name',page:0};
 const request={revision:7,source:'daily',displayType:'day',organizations:['A'],selectedNames:[],
  query:{method:'range',from:'2024-01-02',to:'2024-01-02',percent:0,min_count:0,min_amount:0}};
 const detail={request,section:'organizations',metric:'amount',before:null,baseOrg:'A',limit:null};
 await m.api.nativeFolderImportPreview(importRequest);
 await m.api.nativeFolderImportApply(importRequest,'review-token');
 await m.api.unifiedReportDeletionCount(7,deletion);
 await assert.rejects(m.api.unifiedDeleteReports(7,deletion,2),error=>error===nativeError);
 await m.api.referenceSummaryCsv(summaryRequest,'C:/export/summary.csv');
 await m.api.referenceDetailCsv(detail,'C:/export/detail.csv');
 await m.api.nativeRestoreSchedule('C:/backups/profile.sqlite3','verified-hash',7);
 assert.deepEqual(JSON.parse(JSON.stringify(m.calls)),[
  {command:'native_folder_import_preview',args:{request:importRequest}},
  {command:'native_folder_import_apply',args:{request:importRequest,reviewToken:'review-token'}},
  {command:'unified_report_deletion_count',args:{revision:7,scope:deletion}},
  {command:'unified_delete_reports',args:{revision:7,scope:deletion,confirmedCount:2}},
  {command:'reference_summary_csv',args:{request:summaryRequest,destination:'C:/export/summary.csv'}},
  {command:'reference_detail_csv',args:{payload:detail,destination:'C:/export/detail.csv'}},
  {command:'native_restore_schedule',args:{source:'C:/backups/profile.sqlite3',verification:'verified-hash',revision:7}}
 ]);
 assert.deepEqual(m.events.map(event=>[event.detail.reads,event.detail.saves]),[
  [1,0],[0,0],[0,1],[0,0],[1,0],[0,0],[0,1],[0,0],[0,1],[0,0],[0,1],[0,0],[0,1],[0,0]
 ]);
});

test('management bridge tracks revision-checked settings reads and writes',async()=>{
 const groupHandle='9223372036854775700',handle='9223372036854775710';
 const calls=[];
 const window={__TAURI__:{dialog:{open(){}},core:{invoke:async(command,args)=>{
  calls.push({command,args,saves:window.tauriOperations.saves,reads:window.tauriOperations.reads});
 }}}};
 vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../bridge.js'),'utf8'),{window});
 const action={kind:'delete_catalog',handle};
 await window.desktopAPI.nativeMemberPage(4,groupHandle,handle);
 await window.desktopAPI.nativeCatalogPage(4,handle);
 await window.desktopAPI.nativeSettingsEdit(4,action);
 const request={revision:4};
 await window.desktopAPI.unifiedGroupAuditAssign(request,'all:active','сервис',['Услуга'],5870,groupHandle);
 assert.deepEqual(JSON.parse(JSON.stringify(calls)),[
  {command:'native_member_page',args:{revision:4,group:groupHandle,afterHandle:handle,limit:50},saves:0,reads:1},
  {command:'native_catalog_page',args:{revision:4,afterHandle:handle,limit:50},saves:0,reads:1},
  {command:'native_settings_edit',args:{revision:4,action},saves:1,reads:0},
  {command:'unified_group_audit_assign',args:{request,mode:'all:active',search:'сервис',excluded:['Услуга'],expectedCount:5870,group:groupHandle},saves:1,reads:0}
 ]);
 assert.equal(window.tauriOperations.saves,0);
});

test('cancellable manual imports send progress and control together',async()=>{
 const calls=[];
 class Channel {constructor(handler){this.onmessage=handler;}}
 const window={__TAURI__:{core:{Channel,invoke:async(command,args)=>{calls.push({command,args});return {};}},
  dialog:{open:async()=>null},event:{emit:async()=>{}}}};
 vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../bridge.js'),'utf8'),{window});
 for(const name of ['nativeLegacyImportApply','nativeWideImportApply']){
  const progress=[];
  const saving=window.desktopAPI[name]('synthetic.xlsx',{},'review-token',{},x=>progress.push(x),new AbortController().signal);
  const {args}=calls.at(-1);
  assert.ok(args.control instanceof Channel);
  assert.ok(args.progress instanceof Channel);
  args.progress.onmessage({phase:'before_commit'});
  await saving;
  args.progress.onmessage({phase:'finished'});
  assert.deepEqual(progress,[{phase:'before_commit'}]);
 }
});
