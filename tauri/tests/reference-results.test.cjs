const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
class Node{
 constructor(tag='div',text=''){this.tagName=tag.toUpperCase();this.children=[];this._text=text;this.dataset={};this.attrs={};this.listeners={};this.hidden=false;this.disabled=false;this.value='';this.className='';this.style={};this.classList={toggle:()=>{}};}
 append(...xs){for(const x of xs){if(x&&typeof x==='object')x.parentElement=this;this.children.push(x);}}replaceChildren(...xs){this.children=[];this._text='';this.append(...xs);}set textContent(x){this._text=String(x);this.children=[];}get textContent(){return this._text+this.children.map(x=>typeof x==='string'?x:x.textContent).join('');}
 setAttribute(k,v){this.attrs[k]=String(v);if(k==='id')this.id=v;if(k.startsWith('data-'))this.dataset[k.slice(5).replace(/-([a-z])/g,(_,x)=>x.toUpperCase())]=String(v);}getAttribute(k){return this.attrs[k]??null;}
 removeAttribute(k){delete this.attrs[k];}
 addEventListener(k,fn){(this.listeners[k]??=[]).push(fn);}async fire(k){for(const fn of this.listeners[k]||[])await fn({target:this,preventDefault(){}});}click(){return this.disabled?Promise.resolve():this.fire('click');}remove(){if(this.parentElement)this.parentElement.children=this.parentElement.children.filter(x=>x!==this);}focus(){this.focused=true;}get isConnected(){return this.tagName==='BODY'||Boolean(this.parentElement?.isConnected);}scrollIntoView(){}
 querySelectorAll(q){const parts=q.trim().split(/\s+/);const match=(n,s)=>{if(!(n instanceof Node))return false;const attr=s.match(/\[([^=\]]+)(?:=["']?([^\]"']+)["']?)?\]/);if(attr){const value=n.getAttribute(attr[1]);if(value===null||attr[2]!==undefined&&value!==attr[2])return false;s=s.replace(attr[0],'');}const id=s.match(/#([\w-]+)/);if(id&&n.id!==id[1])return false;for(const c of s.matchAll(/\.([\w-]+)/g))if(!n.className.split(/\s+/).includes(c[1]))return false;const tag=s.match(/^[a-z][a-z0-9]*/i);return !tag||n.tagName===tag[0].toUpperCase();};const found=[];const visit=n=>{for(const child of n.children){if(!(child instanceof Node))continue;if(match(child,parts.at(-1))){let p=child.parentElement,i=parts.length-2;for(;i>=0;i--){while(p&&!match(p,parts[i]))p=p.parentElement;if(!p)break;p=p.parentElement;}if(i<0)found.push(child);}visit(child);}};visit(this);return found;}
 get firstElementChild(){return this.children.find(x=>x instanceof Node)||null;}querySelector(q){return this.querySelectorAll(q)[0]||null;}
}
const flush=()=>new Promise(r=>setImmediate(r));
function deferred(){let resolve,reject;const promise=new Promise((a,b)=>{resolve=a;reject=b;});return {promise,resolve,reject};}
function fixture(overrides={}){
 const body=new Node('body');const add=(root,tag,cls='',text='')=>{const n=new Node(tag,text);n.className=cls;root.append(n);return n;};
 const s1=add(body,'section');s1.id='s1';const s2=add(body,'section');s2.id='s2';add(s1,'p','report-range');add(s1,'p','compact-report-range');add(s2,'p','report-range');
 for(const s of [s1,s2]){const note=add(s,'div','quality-notice');add(note,'span');add(note,'button','','Проверить отчёты');add(s,'button','','Печать / PDF');}
 const grid=add(s1,'section','metrics-grid');for(let i=0;i<3;i++){const c=add(grid,'div','metric-card');for(const cls of ['metric-name','metric-value','metric-delta'])add(c,'div',cls);}
 const selected=add(s1,'section');selected.id='selectedWorkSummary';selected.hidden=true;
 add(selected,'h2','','По выбранным работам и группам').id='selectedWorkSummaryTitle';
 add(selected,'p').id='selectedWorkSummaryScope';add(selected,'dl').id='selectedWorkSummaryMetrics';add(selected,'p').id='selectedWorkSummaryStatus';
 const table=add(s1,'table');table.setAttribute('aria-label','Распределение по подразделениям');add(table,'thead');add(table,'tbody');const data=add(s1,'div','data-card');add(data,'button','','Скачать CSV');
 const insight=add(s1,'div','insight-card');const header=add(insight,'header');add(header,'h2');add(insight,'button','','Все изменения →').id='referenceAllChanges';
 for(const direction of ['up','down'])add(insight,'button').setAttribute('data-leader-direction',direction);
 add(insight,'div','leader-list');
 for(let i=0;i<4;i++){const n=add(s2,'button','kpi');add(n,'div');const v=add(n,'div','num');v.setAttribute('data-count','');add(n,'div');}
 for(const kind of ['up','down','significant'])add(s2,'button').setAttribute('data-change-direction',kind);
 add(s2,'button','','Как читать результаты?');const sensitivity=add(s2,'div','filter-sensitivity');add(sensitivity,'button','filter-threshold');add(sensitivity,'span');const leaders=add(s2,'div','leaders');for(let i=0;i<2;i++){const c=add(leaders,'div','card');add(c,'div','leader-name');add(c,'div','leader-value');add(c,'div');}
 const input=add(s2,'input');input.setAttribute('placeholder','Название работы');const sort=add(s2,'select');sort.setAttribute('data-sort','');sort.value='delta';const metric=add(s2,'strong');metric.setAttribute('data-current-change-metric','');const heading=add(s2,'div','changes-heading');add(heading,'h2');add(heading,'span','excluded-orgs');
 add(s2,'p','match-note');const ct=add(add(s2,'div','table-viewport'),'table','changes-table');const head=add(ct,'thead'),tr=add(head,'tr');for(let i=0;i<6;i++)add(tr,'th');add(ct,'tbody');
 const empty=add(s2,'div','table-empty');add(empty,'div').id='referenceChangesMessage';
 add(empty,'button','btn','Повторить запрос').id='referenceChangesRetry';
 const status=add(body,'div');status.id='referenceChangesStatus';status.setAttribute('role','status');
 add(s2,'span','pager-footer');const exp=add(s2,'button','','Скачать CSV');exp.setAttribute('data-export-changes','');
 const total={count:10,amount:100,average:10},full={complete:true,periods:1,missing:0,total,available_reports:1,available_total:total,invalid_reports:0,duplicate_issues:0,overlap_issues:0,import_warning_reports:0};
 const calls=[],exports=[],notices=[],downloads=[];const api={nativeAnalysisCompare:async(...args)=>{calls.push(args);return {summary:{before:full,after:full},divisions:args[6].map(organization=>({organization,before:total,after:total})),top_amount:[],top_count:[]};},nativeAnalysisOrganizations:async(...args)=>args[4].map(org=>({org,complete:true,missing:0,total})),nativeAnalysisRange:async()=>full,referenceChanges:async()=>({rows:[{name:'Work',org:'A',before:1,after:2,delta:1,percent:100}],total:1,searched:1,significant:1,counts:{up:1,down:0,new:0,gone:0},leader:null,comparable:['A']}),referenceChangesPrint:async(q,emit)=>{const part=await api.referenceChanges({...q,page:0});if(part.rows.length)emit(part.rows);return part.comparable;},chooseCsvPath:async()=>'/tmp/changes.csv',referenceChangesCsv:async(...args)=>exports.push(args),referenceSummaryCsv:async(...args)=>exports.push(args),...overrides};
 const sheet=add(body,'dialog');sheet.id='sheet';sheet.open=false;sheet.close=async()=>{sheet.open=false;await sheet.fire('close');};
 const document={body,createElementNS:(_namespace,tag)=>new Node(tag),createElement:tag=>new Node(tag),querySelector:q=>body.querySelector(q),querySelectorAll:q=>body.querySelectorAll(q),getElementById:id=>body.querySelector('#'+id)};
 const {dashboardFixture}=require('./analytics-responses.cjs');
 const desktopAPI=new Proxy(api,{get(target,key){
  return key==='nativeAnalysisCompare'?(...args)=>dashboardFixture(target,target[key],args):target[key];
 }});
 const window={sqlRowScroll:require('./scroll-window-fixture.cjs'),desktopAPI,referenceDesktop:{dialog:()=>{sheet.open=true;const content=new Node('div');content.append(new Node('h2'));sheet.replaceChildren(content);return content;},setDialogApply:action=>sheet.append(action),navigate:id=>window.referenceResults.setScreen(id),notice:text=>notices.push(text)},referenceFilters:{setMetric:m=>{scope.metric=m;window.referenceResults.refresh(scope);}},unifiedCoverage:{render:async()=>{}},print(){}};
 const scope={revision:1,type:'day',from:'2024-01-02',to:'2024-01-02',baseFrom:'2024-01-01',baseTo:'2024-01-01',organizations:['A'],metric:'amount',source:'daily',displayType:'day'};
 vm.runInNewContext(fs.readFileSync(path.join(__dirname,'../analysis-summary.js'),'utf8'),{window,AbortController});
 const file=path.join(__dirname,'../reference-results.js');if(fs.existsSync(file))vm.runInNewContext(fs.readFileSync(file,'utf8'),{window,document,Intl,Number,Date,Set,Map,Promise,setTimeout,clearTimeout,console,Blob,TextEncoder,AbortController,URL:{createObjectURL:blob=>{downloads.push(blob);return 'blob:test';},revokeObjectURL(){}}});
 return {window,document,api,scope,s1,s2,selected,calls,exports,notices,downloads,full,total};
}
test('an empty database offers import while a database with reports keeps the regular summary',async()=>{
 const f=fixture(),card=new Node('section');card.id='summaryEmpty';card.hidden=true;
 const action=new Node('button','Импортировать Excel');action.id='summaryImport';card.append(action);f.s1.append(card);
 let opened=null;f.window.referenceDesktop.openPanel=(panel,opener)=>opened=[panel,opener];
 f.window.unifiedUI={snapshot:{revision:f.scope.revision,reports:0}};
 f.window.referenceResults.init();
 await f.window.referenceResults.refresh(f.scope);
 assert.equal(card.hidden,false);
 assert.equal(f.calls.length,0);
 await action.click();
 assert.deepEqual(opened,['upload',action]);
 f.window.unifiedUI.snapshot.reports=3;
 await f.window.referenceResults.refresh(f.scope);
 assert.equal(card.hidden,true);
 assert.equal(f.calls.length,1);
});
test('shortcut printing yields to keyboard dispatch, restores the origin and drops stale requests',async()=>{
 const f=fixture(),results=f.window.referenceResults;
 const origin=new Node('button','Сводка');
 f.document.body.append(origin);
 const button=f.s1.querySelectorAll('button').find(n=>n.textContent==='Печать / PDF');
 let prints=0;
 f.window.referenceDesktop.canPrintReport=()=>true;
 f.window.print=()=>{prints++;f.document.activeElement=f.document.body;};
 results.init();await results.refresh(f.scope);
 f.document.activeElement=origin;
 const first=results.printShortcut(button);
 assert.equal(prints,0);
 assert.equal(button.disabled,true);
 await results.printShortcut(button);
 await first;
 assert.equal(prints,1);
 assert.equal(origin.focused,true);
 assert.equal(button.disabled,false);
 const stale=results.printShortcut(button);
 await results.refresh(null);
 await stale;
 assert.equal(prints,1);
 assert.equal(button.disabled,false);
 assert.equal(f.document.getElementById('referencePrintDocument'),null);
});
test('a native print without keydown renders the current report and leaves other print jobs intact',async()=>{
 const f=fixture(),{body}=f.document,events={};
 f.window.addEventListener=(name,fn)=>{events[name]=fn;};
 f.window.print=()=>assert.fail('beforeprint must not recursively invoke the WebView printer');
 f.window.referenceResults.init();
 await f.window.referenceResults.refresh(f.scope);
 const root=()=>f.document.getElementById('referencePrintDocument');
 events.beforeprint();
 assert.equal(body.dataset.referencePrint,'document');
 assert.match(root().textContent,/Сводка выполненных работ/);
 assert.match(root().querySelector('.print-observed').textContent,/100,00/);
 events.beforeprint();
 assert.equal(f.document.querySelectorAll('#referencePrintDocument').length,1);
 events.afterprint();
 assert.equal(body.dataset.referencePrint,undefined);
 assert.ok(!root());
 await f.window.referenceResults.setScreen('s2');
 events.beforeprint();
 assert.match(root().textContent,/Строк: 1/);
 assert.match(root().querySelector('.print-changes').textContent,/Work/);
 events.afterprint();
 const detail=new Node('section','Печать графика');detail.id='printReport';body.append(detail);
 events.beforeprint();events.afterprint();
 assert.ok(!root());
 assert.equal(detail.textContent,'Печать графика');
 detail.hidden=true;
 body.dataset.referencePrint='document';
 const chart=new Node('section','График');chart.id='referencePrintDocument';body.append(chart);
 events.beforeprint();events.afterprint();
 assert.equal(root(),chart);
 assert.equal(body.dataset.referencePrint,'document');
});
test('a direct print never passes a partial SQL page or an obsolete workspace off as a full report',async()=>{
 const f=fixture(),events={},root=()=>f.document.getElementById('referencePrintDocument');
 f.window.addEventListener=(name,fn)=>{events[name]=fn;};
 f.window.sharedWorkspace={state:{workspace_token:'current'}};
 const query=f.api.referenceChanges;
 f.api.referenceChanges=async()=>({...await query(),total:72,searched:72,significant:72});
 f.window.referenceResults.init();
 await f.window.referenceResults.refresh({...f.scope,workspaceToken:'current'});
 await f.window.referenceResults.setScreen('s2');
 events.beforeprint();
 assert.match(root().textContent,/по фильтрам: 72.*Печать \/ PDF/);
 assert.doesNotMatch(root().textContent,/Work/);
 events.afterprint();
 await f.window.referenceResults.setScreen('s1');
 f.window.sharedWorkspace.state.workspace_token='other';
 events.beforeprint();
 assert.match(root().textContent,/Отчёт ещё не готов/);
 assert.ok(!root().querySelector('table'));
 events.afterprint();
});
test('summary presents observed partial totals for all selected organizations',async()=>{
 const f=fixture();assert.ok(f.window.referenceResults,'SQL reference results controller must be present');
 const incomplete={...f.full,complete:false,missing:1,single_missing:{org:'B',start:'2024-01-02'},total:{count:null,amount:null,average:null},available_total:{count:7,amount:70,average:10}};
 f.api.nativeAnalysisCompare=async(...args)=>{f.calls.push(args);return {summary:{before:f.full,after:args[6].length===2?incomplete:f.full},divisions:args[6].map(organization=>({organization,before:f.total,after:organization==='B'?{count:null,amount:null,average:null}:f.total})),top_amount:[],top_count:[]};};
 f.api.nativeAnalysisOrganizations=async()=>[{org:'A',complete:true,missing:0,total:f.total},{org:'B',complete:false,missing:1,total:{count:null,amount:null,average:null},available_total:incomplete.available_total}];f.scope.organizations=['A','B'];
 f.window.referenceResults.init();await f.window.referenceResults.refresh(f.scope);
 assert.match(f.s1.querySelector('.metric-value').textContent,/70/);assert.match(f.s1.querySelector('.quality-notice').textContent,/1 из 2/);assert.equal(f.calls.length,1);assert.deepEqual([...f.calls[0][6]],['A','B']);assert.doesNotMatch(f.s1.textContent,/₽|ед\./);
 assert.match(f.s1.querySelector('.quality-notice').textContent,/B · 02\.01\.2024: нет пригодного отчёта/);
 assert.equal(f.s1.querySelector('.report-range').textContent,'Сводка за выбранный период');
 assert.match(f.s1.querySelector('.compact-report-range').textContent,/2 января 2024/);
 assert.match(f.s2.querySelector('.report-range').children[2].textContent,/^Сравнение с /);
 await f.s1.querySelector('.metric-sample').click();const cells=f.document.querySelectorAll('.sample-values tbody tr');
 assert.deepEqual(cells.map(row=>row.children.map(c=>c.textContent)),[['Сумма','100,00','70,00'],['Количество','10,000','7,000']]);
 incomplete.missing=2;await f.window.referenceResults.refresh(f.scope);assert.doesNotMatch(f.s1.querySelector('.quality-notice').textContent,/02\.01\.2024/);
 delete incomplete.missing;await f.window.referenceResults.refresh(f.scope);
 assert.match(f.s1.querySelector('.quality-counters').textContent,/Пропусков: —/);
});
test('selection summary keeps general totals and compares the filtered works with the same baseline',async()=>{
 const f=fixture(),compare=f.api.nativeAnalysisCompare;
 f.api.nativeAnalysisCompare=async(...args)=>{
  if(args[8]===null)return compare(...args);
  f.calls.push(args);
  const total={count:2,amount:36,average:18};
  return {summary:{before:f.full,after:{...f.full,total,available_total:total},amount:{delta:-64,percent:-64},count:{delta:-8,percent:-80}}};
 };
 f.window.referenceResults.init();
 await f.window.referenceResults.refresh({...f.scope,allNames:false,selectedNames:['Группа','Работа,'],
  nameRows:[{kind:'group',name:'Группа'},{kind:'work',name:'Работа,'}]});
 const unfiltered=f.calls.find(args=>args[9]===true),filtered=f.calls.find(args=>args[9]===false);
 assert.equal(unfiltered[8],null);
 assert.deepEqual(Array.from(filtered[8]),['Группа','Работа,']);
 assert.deepEqual(filtered.slice(0,7),unfiltered.slice(0,7));
 assert.equal(f.s1.querySelector('.metric-value').textContent,'100,00');
 assert.equal(f.selected.hidden,false);
 assert.match(f.selected.textContent,/Группа \(группа\) · Работа,/);
 assert.deepEqual(f.selected.querySelectorAll('dd.num').map(node=>node.textContent),['36,00','2','18,00']);
 assert.match(f.selected.textContent,/Было 100,00.*64,00/);
 assert.deepEqual(f.selected.querySelectorAll('.selected-work-delta').map(node=>node.textContent),['▼\u00a0−64,00','▼\u00a0−8']);
 let printed;
 f.window.print=()=>{printed=f.document.getElementById('referencePrintDocument').textContent;};
 await f.s1.querySelectorAll('button').find(node=>node.textContent.includes('Печать')).click();
 assert.match(printed,/По выбранным работам и группам/);
 assert.match(printed,/Группа \(группа\) · Работа,.*ПоказательБылоСталоИзменениеСумма100,0036,00/);
 assert.match(printed,/36,00/);
 assert.match(printed,/▼ −8(?!,000)/);
});
test('the print lists the full selection and carries partial base warnings through the filtered comparison',async()=>{
 const f=fixture();
 const before={...f.full,amount_missing_rows:true,priced_rows:2,report_rows:3,
  total:{count:4,amount:null,average:null},available_total:{count:4,amount:355.5,average:118.5,summary_average:88.875,partial_average_quantity:3}};
 f.api.nativeAnalysisCompare=async(...args)=>({summary:{before:args[8]===null?f.full:before,after:f.full},divisions:[]});
 const names=Array.from({length:50},(_,i)=>'Работа '+(i+1));
 f.window.referenceResults.init();
 await f.window.referenceResults.refresh({...f.scope,allNames:false,selectedNames:names});
 assert.match(f.selected.textContent,/Сравниваются известные суммы.*База.*2 из 3 строк/);
 assert.doesNotMatch(f.selected.textContent,/Работа 50/);
 let output;
 f.window.print=()=>output=f.document.getElementById('referencePrintDocument').textContent;
 await f.s1.querySelectorAll('button').find(n=>n.textContent==='Печать / PDF').click();
 assert.match(output,/Работа 1 · Работа 2.*Работа 50.*по сопоставимым строкам.*База.*2 из 3 строк/);
 await f.window.referenceResults.refresh({...f.scope,allNames:true,excludedGroupKeys:['group:excluded'],excludedGroupNames:['Покраска']});
 assert.match(f.selected.textContent,/кроме.*Покраска/);
 await f.s1.querySelectorAll('button').find(n=>n.textContent==='Печать / PDF').click();
 assert.match(output,/кроме.*Покраска/);
 assert.doesNotMatch(output,/group:excluded|Работа 50/);
});

test('summary print waits for the selected-work totals after the general totals arrive',async()=>{
 const f=fixture(),compare=f.api.nativeAnalysisCompare,pending=deferred();
 f.api.nativeAnalysisCompare=(...args)=>args[8]===null?compare(...args):pending.promise;
 f.window.referenceResults.init();
 const refresh=f.window.referenceResults.refresh({...f.scope,allNames:false,selectedNames:['Ремонт']});
 const print=f.s1.querySelectorAll('button').find(node=>node.textContent.includes('Печать'));
 const documents=[];
 f.window.print=()=>documents.push(f.document.getElementById('referencePrintDocument').textContent);
 await flush();
 assert.equal(f.s1.querySelector('.metric-value').textContent,'100,00');
 assert.equal(f.document.getElementById('selectedWorkSummary').getAttribute('aria-busy'),'true');
 assert.equal(f.document.getElementById('selectedWorkSummaryStatus').textContent,'');
 assert.equal(print.disabled,true);
 await print.click();
 assert.deepEqual(documents,[]);
 pending.resolve({summary:{before:f.full,after:f.full}});
 await refresh;
 assert.equal(f.document.getElementById('selectedWorkSummary').getAttribute('aria-busy'),'false');
 assert.equal(print.disabled,false);
 await print.click();
 assert.match(documents[0],/По выбранным работам и группам.*Ремонт/);
 assert.doesNotMatch(documents[0],/Загрузка итогов/);
});
test('selection summary cancels stale queries, honors exclusions and skips a query for an empty selection',async()=>{
 const f=fixture(),compare=f.api.nativeAnalysisCompare,pending=deferred();
 let stale;
 f.api.nativeAnalysisCompare=async(...args)=>{
  if(args[8]===null)return compare(...args);
  f.calls.push(args);
  if(Array.isArray(args[8])){stale=args[10];return pending.promise;}
  throw Error('selection request failed');
 };
 f.window.referenceResults.init();
 const first=f.window.referenceResults.refresh({...f.scope,allNames:false,selectedNames:['Первая']});
 await flush();
 assert.equal(f.selected.getAttribute('aria-busy'),'true');
 assert.doesNotMatch(f.selected.textContent,/Загрузка итогов/);
 assert.equal(f.s1.querySelector('.metric-value').textContent,'100,00');
 await f.window.referenceResults.refresh({...f.scope,allNames:true,excludedGroupKeys:['group:a']});
 assert.equal(stale.aborted,true);
 assert.deepEqual(Array.from(f.calls.find(args=>args[8]?.excludeGroups)[8].excludeGroups),['group:a']);
 assert.match(f.selected.textContent,/selection request failed/);
 assert.equal(f.selected.getAttribute('aria-busy'),'false');
 pending.resolve({summary:{before:f.full,after:f.full}});await first;
 assert.match(f.selected.textContent,/selection request failed/);
 assert.doesNotMatch(f.selected.textContent,/Первая/);
 const queries=f.calls.filter(args=>args[8]!==null).length;
 await f.window.referenceResults.refresh({...f.scope,allNames:false,selectedNames:[]});
 assert.match(f.selected.textContent,/Отметьте работы или группы/);
 await f.window.referenceResults.refresh({...f.scope,allNames:true});
 assert.equal(f.selected.hidden,true);
 assert.equal(f.calls.filter(args=>args[8]!==null).length,queries);
});
test('summary cards and leaders compare available reports when every organization has gaps',async()=>{
 const f=fixture();
 const period=(amount,missing)=>({...f.full,complete:false,missing,total:{count:null,amount:null,average:null},available_total:{count:amount/10,amount,average:10}});
 const amount={base:100,current:140,delta:40,percent:40};
 f.api.nativeAnalysisCompare=async()=>({summary:{before:period(100,1),after:period(140,2),amount},
  divisions:[{organization:'A',before:{count:null},after:{count:null}}],amount_leaders:{up:[{name:'Ремонт',delta:40}],down:[{name:'Спад',delta:-3}]}});
 f.window.referenceResults.init();await f.window.referenceResults.refresh(f.scope);
 assert.match(f.s1.querySelector('.metric-delta').textContent,/\+40,00/);
 assert.match(f.s1.querySelector('.insight-card').textContent,/Ремонт/);
 await f.s1.querySelector('[data-leader-direction="down"]').click();
 assert.match(f.s1.querySelector('.leader-list').textContent,/Спад/);assert.doesNotMatch(f.s1.querySelector('.leader-list').textContent,/Ремонт/);
 const note=f.s1.querySelector('.quality-notice').textContent;
 assert.match(note,/по доступным отчётам/);assert.match(note,/Пропусков: 3/);
 await f.s1.querySelector('#referenceAllChanges').click();
 assert.match(f.s2.querySelector('.match-note').textContent,/Все позиции/);
});
test('summary keeps quantities and reports unavailable amounts in complete periods',async()=>{
 const f=fixture();
 const total={count:17,amount:null,average:null};
 const current={...f.full,total,available_total:total};
 f.api.nativeAnalysisCompare=async()=>({summary:{before:f.full,after:current,count:{delta:7,percent:70}},divisions:[{organization:'A',before:f.total,after:total}],top_amount:[],top_count:[]});
 f.api.nativeAnalysisOrganizations=async()=>[{org:'A',complete:true,missing:0,total}];
 f.window.referenceResults.init();
 await f.window.referenceResults.refresh({...f.scope,metric:'count'});
 assert.deepEqual(f.s1.querySelectorAll('.metric-value').map(n=>n.textContent),['—','17','—']);
 assert.match(f.s1.querySelector('.quality-counters').textContent,/Есть строки без суммы/);
 const details=f.s1.querySelector('.quality-details');
 assert.match(details.textContent,/За отчётный период количество учтено, а сумма недоступна/);
 assert.doesNotMatch(details.textContent,/заполненным ячейкам|показана сумма/);
 assert.match(f.s1.querySelector('.quality-counters').textContent,/Пропусков: 0/);
 await f.s1.querySelector('.metric-sample').click();
 assert.match(f.document.querySelector('#sheet').textContent,/A: полные отчёты за оба интервала/);
});
test('coverage explains a known zero and unknown amounts separately from an absent report',async()=>{
 const f=fixture();
 const unknown={...f.full,amount_missing_rows:true,total:{amount:null,count:5,average:null},available_total:{amount:null,count:5,average:null}};
 const zero={...f.full,amount_missing_rows:true,total:{amount:null,count:9,average:null},available_total:{amount:0,count:9,average:0}};
 const absent={...f.full,complete:false,missing:1,available_reports:0,total:{amount:null,count:null,average:null},available_total:null};
 const summary={before:unknown,after:zero};
 f.api.nativeAnalysisCompare=async()=>({summary,
  divisions:[{organization:'A',before:summary.before.total,after:summary.after.total}]});
 f.window.referenceResults.init();
 await f.window.referenceResults.refresh(f.scope);
 const details=()=>f.s1.querySelector('.quality-details').textContent;
 assert.equal(f.s1.querySelector('.metric-value').textContent,'0,00');
 assert.match(details(),/За отчётный период количество учтено, а сумма рассчитана по заполненным ячейкам/);
 assert.match(details(),/За базовый период количество учтено, а сумма недоступна/);
 summary.before=absent;
 summary.after=f.full;
 await f.window.referenceResults.refresh(f.scope);
 assert.match(details(),/Пропуск — сочетание «подразделение × период»/);
 assert.doesNotMatch(details(),/сумма недоступна|заполненным ячейкам/);
 assert.match(f.s1.querySelector('.quality-counters').textContent,/Пропусков: 1/);
});
test('null refresh rejects stale summary and changes replies',async()=>{
 const delayed=deferred(),f=fixture({nativeAnalysisCompare:()=>delayed.promise});assert.ok(f.window.referenceResults);f.window.referenceResults.init();const pending=f.window.referenceResults.refresh(f.scope);await f.window.referenceResults.refresh(null);delayed.resolve({summary:{before:f.full,after:f.full},divisions:[],top_amount:[],top_count:[]});await pending;assert.doesNotMatch(f.s1.querySelector('.metric-value').textContent,/100/);
});
test('changes categories search pagination and full export carry the captured SQL request',async()=>{
 const requests=[],f=fixture({referenceChanges:async request=>{requests.push(request);return {rows:[{name:'=Literal Work',org:'A',before:0,after:0,delta:0,percent:null}],total:25,searched:30,significant:25,counts:{up:2,down:3,new:4,gone:5},leader:null,comparable:['A']};}});assert.ok(f.window.referenceResults);f.window.referenceResults.init();await f.window.referenceResults.refresh(f.scope);await f.window.referenceResults.setScreen('s2');await flush();
 assert.match(f.s2.querySelector('.match-note').textContent,/Значимые позиции · 25Показать все 30/);assert.match(f.s2.querySelector('.filter-sensitivity span').textContent,/Минимум: сумма 1\s000, количество 5/);assert.equal(f.s2.querySelectorAll('.changes-table tbody tr').length,1);assert.equal(f.s2.querySelectorAll('.changes-table .mobile-position').length,1,'mobile layout needs its visible value card');assert.match(f.s2.querySelector('.changes-table tbody').textContent,/0,00|0/);await f.s2.querySelector('.table-viewport').scrollWindow.go(2);assert.equal(requests.at(-1).page,2);await f.s2.querySelectorAll('.kpi')[2].click();await flush();assert.equal(requests.at(-1).kind,'new');assert.equal(requests.at(-1).page,0);const input=f.s2.querySelector('input');input.value='Literal';await input.fire('input');await new Promise(r=>setTimeout(r,220));assert.equal(requests.at(-1).search,'Literal');await f.s2.querySelector('[data-export-changes]').click();assert.equal(f.exports.length,1);assert.equal(f.exports[0][0].search,'Literal');assert.equal(f.exports[0][1],'/tmp/changes.csv');
});

test('summary CSV uses native save and rejects a stale scope while its chooser is open',async()=>{
 const f=fixture();f.window.referenceResults.init();await f.window.referenceResults.refresh(f.scope);await f.s1.querySelector('.data-card button').click();assert.equal(f.downloads.length,0);assert.equal(f.exports.length,1);assert.deepEqual(Array.from(f.exports[0][0].organizations),['A']);assert.equal(f.exports[0][1],'/tmp/changes.csv');
 const wait=deferred();f.api.chooseCsvPath=()=>wait.promise;const pending=f.s1.querySelector('.data-card button').click();await f.window.referenceResults.refresh(null);wait.resolve('/tmp/stale.csv');await pending;assert.equal(f.exports.length,1);
});
test('a named source change cancels pending CSV and the next save uses the new displayed order',async()=>{
 const f=fixture();
 const request={...f.scope,organizations:['A','B'],data:{source_id:'a'},dataLabel:'Первый'};
 const results=f.window.referenceResults;
 f.api.nativeDailyAnalysisCompare=async ({request:scope})=>({
  summary:{before:f.full,after:f.full},divisions:[],top_amount:[],top_count:[],
  organization_ranges:{after:scope.organizations.map(org=>({...f.full,org,total:{...f.total,amount:org==='B'?130:60}})),before:[]}
 });
 f.api.nativeDailySummaryCsv=async (...args)=>f.exports.push(args);
 results.init();
 await results.refresh(request);
 await f.s1.querySelector('.division-sort').click();
 await f.s1.querySelector('.division-sort').click();
 const csv=f.s1.querySelector('.data-card button'),chooser=deferred();
 f.api.chooseCsvPath=()=>chooser.promise;
 const pending=csv.click();
 await results.refresh({...request,data:{source_id:'b'},dataLabel:'Второй'});
 chooser.resolve('/tmp/stale.csv');
 await pending;
 assert.equal(f.exports.length,0);
 f.api.chooseCsvPath=async()=>'/tmp/current.csv';
 await csv.click();
 assert.equal(f.exports.length,1);
 const [{scope},path]=f.exports[0];
 assert.equal(scope.data.source_id,'b');
 assert.equal(scope.revision,request.revision);
 assert.deepEqual(Array.from(scope.organizations),['B','A']);
 assert.equal(path,'/tmp/current.csv');
});

test('null and empty selections are informative instead of loading forever and print styles are cleared',async()=>{
 const f=fixture();f.window.referenceResults.init();await f.window.referenceResults.refresh(null);assert.doesNotMatch(f.s1.textContent,/Загрузка/);await f.window.referenceResults.refresh({...f.scope,organizations:[]});assert.doesNotMatch(f.s1.textContent,/Загрузка/);assert.match(f.s1.textContent,/Выберите периоды/);assert.doesNotMatch(f.s2.textContent,/Загрузка/);assert.match(f.s2.querySelector('.table-empty').textContent,/Выберите периоды/);assert.equal(f.s2.querySelector('[data-export-changes]').disabled,true);
 await f.window.referenceResults.refresh(f.scope);const print=f.s1.querySelectorAll('button').find(n=>n.textContent.includes('Печать'));await print.click();assert.equal(f.document.body.dataset.referencePrint,undefined);
});

test('summary orders observed amounts with null last and warns for either missing interval with focus return',async()=>{
 const f=fixture(),tot=amount=>({count:1,amount,average:amount});f.scope.organizations=['A','B','C','D'];
 f.api.nativeAnalysisCompare=async(...args)=>({summary:{before:f.full,after:f.full},divisions:args[6].map(organization=>({organization,before:organization==='B'?{count:null,amount:null,average:null}:tot(1),after:organization==='C'?{count:null,amount:null,average:null}:tot(1)})),top_amount:[],top_count:[]});
 f.api.nativeAnalysisOrganizations=async()=>[{org:'A',complete:true,total:tot(50)},{org:'B',complete:true,total:tot(100)},{org:'C',complete:false,total:{count:null,amount:null,average:null}},{org:'D',complete:true,total:tot(-5)}];f.api.nativeAnalysisRange=async()=>({...f.full,available_reports:0,available_total:{count:null,amount:null,average:null}});
 f.window.referenceResults.init();await f.window.referenceResults.refresh(f.scope);const rows=f.s1.querySelectorAll('tbody tr');assert.deepEqual(rows.map(row=>row.children[0].textContent),['B','A','D','C Нет данных']);
 const sortButtons=()=>f.s1.querySelectorAll('.division-sort');
 await sortButtons()[0].click();
 assert.deepEqual(f.s1.querySelectorAll('tbody tr').map(row=>row.children[0].textContent),['A','B','C Нет данных','D']);
 await sortButtons()[1].click();await sortButtons()[1].click();
 assert.deepEqual(f.s1.querySelectorAll('tbody tr').map(row=>row.children[0].textContent),['D','A','B','C Нет данных']);
 assert.equal(sortButtons()[1].parentElement.getAttribute('aria-sort'),'ascending');
 assert.equal(f.s1.querySelector('tfoot tr').children[4].textContent,'10,00');
 const warnings=f.s1.querySelectorAll('.org-warning');assert.equal(warnings.length,1);assert.match(warnings[0].getAttribute('aria-label'),/^B/);await warnings[0].click();assert.match(f.document.getElementById('sheet').textContent,/неполный базовый интервал/);assert.match(f.document.getElementById('sheet').textContent,/Сравнить только подразделения с полными отчётами/);await f.document.getElementById('sheet').close();assert.equal(warnings[0].focused,true);await warnings[0].click();await f.window.referenceResults.refresh(null);assert.equal(f.document.getElementById('sheet').open,false,'stale sample modal must close on refresh');
});
test('KPI direction follows the displayed precision and preserves measurable differences',async()=>{
 const f=fixture();
 const summary={before:f.full,after:f.full};
 f.api.nativeAnalysisCompare=async()=>({summary,divisions:[{organization:'A',before:f.total,after:f.total}],top_amount:[],top_count:[]});
 const marks=()=>f.s1.querySelectorAll('.metric-delta').map(n=>[n.firstElementChild.textContent,n.firstElementChild.className]);
 f.window.referenceResults.init();
 Object.assign(summary,{amount:{delta:0,percent:0},count:{delta:0.00049,percent:1},average:{delta:-0.004,percent:-0.0002}});
 await f.window.referenceResults.refresh(f.scope);
 assert.deepEqual(marks(),[['Без изменений (0,0%)','neutral'],['≈ без изменений (+1,0%)','neutral'],['По сопоставимым строкам · ≈ без изменений (< 0,1%)','neutral']]);
 Object.assign(summary,{amount:{delta:-0.005,percent:-0.01},count:{delta:0.0005,percent:0.05},average:{delta:-1e-10,percent:-1e-9}});
 await f.window.referenceResults.refresh(f.scope);
 assert.deepEqual(marks(),[['▼ −0,01 (< 0,1%)','down'],['▲ +0,001 (+0,1%)','up'],['По сопоставимым строкам · Без изменений (< 0,1%)','neutral']]);
});
test('changes table and leader display subprecision values without a signed zero',async()=>{
 const row={name:'Work',org:'A',before:100,after:99.996,delta:-0.004,percent:-0.004};
 const f=fixture({referenceChanges:async()=>({rows:[row],total:1,searched:1,significant:1,counts:{up:0,down:0,new:0,gone:0},leader:row,comparable:['A']})});
 f.window.referenceResults.init();await f.window.referenceResults.refresh(f.scope);await f.window.referenceResults.setScreen('s2');await flush();
 const cells=f.s2.querySelector('.changes-table tbody tr').children;
 assert.deepEqual(cells.slice(4,6).map(c=>[c.textContent,c.className]),[['0,00','num neutral'],['≈ 0,0%','num neutral']]);
 assert.equal(f.s2.querySelectorAll('.leader-value')[1].textContent,'≈ без изменений');
 assert.match(cells[6].textContent,/0,00 · ≈ 0,0%/);
});

test('changes show observed partial values alongside significant rows and preserve zero',async()=>{
 const rows=[
  {name:'Полная строка',org:'A',before:30,after:60,delta:30,percent:100},
  {name:'Частичная строка',org:'B',before:20,after:0,delta:null,percent:null}
 ];
 const f=fixture({referenceChanges:async()=>({rows,total:2,searched:3,significant:1,partial_fallback:true,counts:{up:1,down:0,new:0,gone:0},leader:rows[0],comparable:['A']})});
 f.scope.organizations=['A','B'];
 f.window.referenceResults.init();await f.window.referenceResults.refresh(f.scope);await f.window.referenceResults.setScreen('s2');
 const displayed=f.s2.querySelectorAll('.changes-table tbody tr');
 assert.deepEqual(displayed.map(row=>row.children.slice(0,6).map(cell=>cell.textContent)),[
  ['Полная строка','A','30,00','60,00','+30,00','+100,0%'],
  ['Частичная строка','B','20,00','0,00','—','—']
 ]);
 const caption=f.s2.querySelector('.match-note');
 assert.equal(f.s2.querySelector('[data-change-direction="significant"]').textContent,'Все · 2');
 assert.match(caption.textContent,/Значимые позиции · 1 · Доступные значения · 1/);
 assert.match(caption.textContent,/Показать все 3/);
 assert.equal(f.s2.querySelector('.excluded-orgs').hidden,true);
});

test('direction counters include lifecycle rows and retain the searched default size across filters',async()=>{
 const f=fixture({referenceChanges:async q=>{
  const counts={up:1,down:2,new:1,gone:1};
  const total=q.kind==='significant'?5:counts[q.kind];
  return {rows:Array.from({length:total},(_,i)=>({name:'Работа '+i,org:'A',before:i,after:1,delta:1-i})),
   total,searched:8,significant:5,default_total:5,searched_up:1,searched_down:2,counts,comparable:['A']};
 }});
 f.window.referenceResults.init();
 await f.window.referenceResults.refresh(f.scope);
 await f.window.referenceResults.setScreen('s2');
 const all=f.s2.querySelector('[data-change-direction="significant"]');
 assert.equal(all.textContent,'Все · 5');
 await f.s2.querySelector('[data-change-direction="down"]').click();
 assert.equal(f.s2.querySelectorAll('.changes-table tbody tr').length,2);
 assert.equal(all.textContent,'Все · 5');
 await all.click();
 assert.equal(f.s2.querySelectorAll('.changes-table tbody tr').length,5);
 assert.match(f.s2.querySelector('.match-note').textContent,/Показать все 8/);
});

test('incomplete amounts identify the two denominators in the summary and in print',async()=>{
 const f=fixture();
 const available={count:4,amount:355.5,average:118.5,summary_average:88.875,partial_average_quantity:3};
 const after={...f.full,amount_missing_rows:true,total:{count:4,amount:null,average:null},available_total:available};
 f.api.nativeAnalysisCompare=async()=>({summary:{before:f.full,after},divisions:[]});
 f.window.referenceResults.init();await f.window.referenceResults.refresh(f.scope);
 const card=f.s1.querySelectorAll('.metric-card')[2];
 assert.match(card.querySelector('.metric-name').textContent,/Известная сумма/);
 assert.equal(card.querySelector('.metric-value').textContent,'88,88');
 assert.match(card.textContent,/355,50 \/ 4.*3 из 4.*118,50/);
 let output;
 f.window.print=()=>output=f.document.getElementById('referencePrintDocument').textContent;
 await f.s1.querySelectorAll('button').find(n=>n.textContent==='Печать / PDF').click();
 assert.match(output,/по сопоставимым строкам.*118,50.*Известная сумма.*88,88.*3 из 4/);
});

test('incomplete baseline flags the difference between known amounts in the card and print',async()=>{
 const f=fixture();
 const before={...f.full,amount_missing_rows:true,priced_rows:2,report_rows:3,
  total:{count:4,amount:null,average:null},available_total:{count:4,amount:355.5,average:118.5,summary_average:88.875,partial_average_quantity:3}};
 const after={...f.full,total:{count:6,amount:1155.5,average:1155.5/6}};
 after.available_total=after.total;
 f.api.nativeAnalysisCompare=async()=>({summary:{before,after,amount:{delta:800,percent:80000/355.5}},divisions:[]});
 f.window.referenceResults.init();await f.window.referenceResults.refresh(f.scope);
 const card=f.s1.querySelectorAll('.metric-card')[0];
 assert.match(card.textContent,/800,00.*Сравниваются известные суммы.*пропуски в Excel/);
 let output;
 f.window.print=()=>output=f.document.getElementById('referencePrintDocument').textContent;
 await f.s1.querySelectorAll('button').find(n=>n.textContent==='Печать / PDF').click();
 assert.match(output,/Сравниваются известные суммы.*База · Частичное среднее.*2 из 3 строк/);
});

test('print includes every filtered SQL row in order from page zero while leaving the visible page unchanged',async()=>{
 const queries=[],prints=[],rows=Array.from({length:51},(_,i)=>({name:'Position '+String(i+1).padStart(2,'0'),org:'A',before:i===50?0:1,after:i+2,delta:i+1,percent:i===50?null:100}));
 const f=fixture({referenceChanges:async q=>{queries.push({...q});return {rows:rows.slice(q.page*50,(q.page+1)*50),total:51,searched:51,significant:51,comparable:['A'],counts:{up:51,down:0,new:0,gone:0}};},referenceChangesPrint:async(q,emit)=>{prints.push(q);emit(rows.slice(0,50));emit(rows.slice(50));return ['A'];}});
 f.window.referenceResults.init();await f.window.referenceResults.refresh(f.scope);await f.window.referenceResults.setScreen('s2');
 const viewport=f.s2.querySelector('.table-viewport');
 assert.equal(viewport.scrollWindow.size,50);
 assert.equal(f.s2.querySelectorAll('.changes-table tbody tr').length,50);
 await viewport.scrollWindow.go(1);
 let printed;f.window.print=()=>{const root=f.document.getElementById('referencePrintDocument');printed={text:root?.textContent,rows:root?.querySelectorAll('.print-changes tbody tr').map(n=>n.children.map(c=>c.textContent)),mode:f.document.body.dataset.referencePrint};};
 const button=f.s2.querySelectorAll('button').find(n=>n.textContent==='Печать / PDF');await button.click();
 assert.deepEqual(printed.rows.map(row=>row[0]),rows.map(row=>row.name));assert.equal(printed.mode,'document');
 assert.equal(printed.rows[50][2],'0,00');assert.equal(printed.rows[50][5],'—');
 assert.match(printed.text,/Значимые изменения/);assert.match(printed.text,/Подразделения с полными отчётами: 1 из 1/);
 assert.deepEqual(queries.map(q=>q.page),[0,1]);assert.deepEqual(prints.map(q=>q.page),[1]);assert.ok(queries.every(q=>q.metric==='amount'&&q.kind==='significant'&&q.revision===1));
 assert.equal(f.s2.querySelectorAll('.changes-table tbody tr').length,1);assert.equal(f.s2.querySelector('.changes-table tbody tr').children[0].textContent,'Position 51');
 assert.equal(f.document.getElementById('referencePrintDocument'),null);assert.equal(f.document.body.dataset.referencePrint,undefined);assert.equal(button.disabled,false);assert.equal(button.focused,true);
});
test('changed scope or incomplete SQL print page never prints a partial document',async()=>{
 const delayed=deferred(),f=fixture();f.window.referenceResults.init();await f.window.referenceResults.refresh(f.scope);await f.window.referenceResults.setScreen('s2');
 let signal;f.api.referenceChangesPrint=async(q,emit,stop)=>{signal=stop;const reply=await delayed.promise;emit(reply.rows);return reply.comparable;};let prints=0;f.window.print=()=>prints++;
 const button=f.s2.querySelectorAll('button').find(n=>n.textContent==='Печать / PDF'),pending=button.click();await flush();
 await f.window.referenceResults.refresh(null);assert.equal(signal.aborted,true);delayed.resolve({rows:[{name:'old',org:'A'}],total:1,comparable:['A']});await pending;
 assert.equal(prints,0);assert.equal(f.document.getElementById('referencePrintDocument'),null);
 await f.window.referenceResults.refresh(f.scope);f.api.referenceChangesPrint=async()=>['A'];f.api.referenceChanges=async()=>({rows:[],total:1,searched:1,significant:1,comparable:['A'],counts:{up:1,down:0,new:0,gone:0}});await f.window.referenceResults.setScreen('s2');await button.click();assert.equal(prints,0);assert.match(f.notices.at(-1),/страниц|полнот|строк/i);
});
test('change table has one read-only metric and headings follow the active category',async()=>{
 const f=fixture();f.window.referenceResults.init();await f.window.referenceResults.refresh(f.scope);await f.window.referenceResults.setScreen('s2');
 assert.equal(f.s2.querySelectorAll('[data-change-metric]').length,0);assert.equal(f.s2.querySelector('[data-current-change-metric]').textContent,'Сумма');
 assert.equal(f.s2.querySelector('.changes-heading h2').textContent,'Значимые изменения');
 await f.s2.querySelectorAll('.kpi')[0].click();assert.equal(f.s2.querySelector('.changes-heading h2').textContent,'Рост');
 await f.s2.querySelectorAll('.kpi')[2].click();assert.equal(f.s2.querySelector('.changes-heading h2').textContent,'Новые работы');
 await f.s2.querySelectorAll('.kpi')[3].click();assert.equal(f.s2.querySelector('.changes-heading h2').textContent,'Только в периоде сравнения');
 f.scope.metric='count';await f.window.referenceResults.refresh(f.scope);assert.equal(f.s2.querySelector('[data-current-change-metric]').textContent,'Количество');
});

test('summary print uses the same observed comparison as the cards',async()=>{
 const f=fixture();f.scope.organizations=['A','B'];
 const partial={...f.full,complete:false,missing:1,available_total:{count:15,amount:150,average:10},total:{count:null,amount:null,average:null}};
 f.api.nativeAnalysisCompare=async(...args)=>({summary:{before:f.full,after:partial,amount:{delta:50,percent:50}},divisions:args[6].map(organization=>({organization,before:f.total,after:organization==='B'?{count:null,amount:null,average:null}:f.total})),top_amount:[],top_count:[]});
 f.api.nativeAnalysisOrganizations=async()=>[{org:'A',complete:true,total:f.total},{org:'B',complete:false,total:{count:null,amount:null,average:null},available_total:{count:5,amount:50,average:10}}];
 f.window.referenceResults.init();await f.window.referenceResults.refresh(f.scope);
 let proof;f.window.print=()=>{const root=f.document.getElementById('referencePrintDocument');proof={text:root.textContent,comparison:root.querySelector('.print-comparison tbody').textContent,observed:root.querySelector('.print-observed tbody').textContent};};
 const anchor=f.s1.querySelectorAll('button').find(n=>n.textContent==='Печать / PDF');await anchor.click();
 assert.match(proof.text,/Область работ: Все работы/);assert.match(proof.text,/Полные отчёты у 1 из 2/);assert.match(proof.text,/B: неполный анализируемый интервал/);
 assert.match(proof.comparison,/100,00150,00\+50,00/);assert.match(proof.observed,/150,00/);assert.equal(anchor.focused,true);
});

test('summary, sample and print distinguish reported periods from incomplete metrics',async()=>{
 const f=fixture();
 const strict={count:null,amount:null,average:null};
 const period=amount=>({...f.full,total:strict,available_total:{...strict,amount},
  quantity_missing_rows:true,amount_missing_rows:true});
 const before=period(40),after=period(60);
 f.api.nativeAnalysisCompare=async()=>({summary:{before,after,amount:{delta:20,percent:50}},
  divisions:[{organization:'A',before:strict,after:strict,before_complete:true,after_complete:true,before_observed:true,after_observed:true}],
  top_amount:[],top_count:[]});
 f.api.nativeAnalysisOrganizations=async()=>[{org:'A',...after}];
 f.window.referenceResults.init();
 await f.window.referenceResults.refresh(f.scope);
 assert.equal(f.s1.querySelector('.metric-value').textContent,'60,00');
 await f.s1.querySelector('.metric-sample').click();
 const sample=f.document.getElementById('sheet').textContent;
 assert.match(sample,/Полные отчёты у 1 из 1/);
 assert.match(sample,/A: полные отчёты за оба интервала.*нет полного значения: количество, сумма/);
 let printed;
 f.window.print=()=>{printed=f.document.getElementById('referencePrintDocument').textContent;};
 await f.s1.querySelectorAll('button').find(n=>n.textContent==='Печать / PDF').click();
 assert.match(printed,/Подразделения с полными отчётами: 1 из 1/);
 assert.match(printed,/A: полные отчёты за оба интервала.*нет полного значения: количество, сумма/);
 assert.doesNotMatch(printed,/нет пригодных отчётов/);
});

test('same-revision summary and changes keep their own completed captions and rows during SQL, then clear explicitly on failure',async()=>{
 const f=fixture();f.window.referenceResults.init();await f.window.referenceResults.refresh(f.scope);await f.window.referenceResults.setScreen('s2');
 const oldRow=f.s2.querySelector('tbody tr'),oldSummary=f.s1.querySelector('tbody tr');
 const oldCaption=f.s1.querySelector('.report-range').textContent;
 const summary=deferred(),changes=deferred();f.api.nativeAnalysisCompare=()=>summary.promise;f.api.referenceChanges=()=>changes.promise;
 const pending=f.window.referenceResults.refresh({...f.scope,from:'2024-02-01',to:'2024-02-02'});
 assert.equal(f.s2.querySelector('tbody tr'),oldRow);assert.equal(f.s1.querySelector('tbody tr'),oldSummary);
 assert.equal(f.s1.querySelector('.report-range').textContent,oldCaption);
 assert.equal(f.s1.getAttribute('aria-busy'),'true');assert.equal(f.s2.getAttribute('aria-busy'),'true');
 changes.reject(Error('read failed'));summary.reject(Error('read failed'));await pending;
 assert.match(f.s2.querySelector('.table-empty').textContent,/read failed/);assert.match(f.s1.querySelector('.quality-notice').textContent,/read failed/);
 assert.equal(f.s1.querySelector('tbody tr'),null);assert.equal(f.s2.querySelector('tbody tr'),null);
 assert.equal(f.s1.getAttribute('aria-busy'),'false');assert.equal(f.s2.getAttribute('aria-busy'),'false');
});

test('zero-base comparison prints confirmed zero without a negative sign and leaves percent unavailable',async()=>{
 const f=fixture(),zero={amount:-0,count:-0,average:null};f.api.nativeAnalysisCompare=async()=>({summary:{before:{...f.full,total:zero,available_total:zero},after:f.full,amount:{delta:100,percent:null},count:{delta:10,percent:null}},divisions:[{organization:'A',before:zero,after:f.total}],top_amount:[],top_count:[]});
 f.window.referenceResults.init();await f.window.referenceResults.refresh(f.scope);
 let rows;f.window.print=()=>{rows=f.document.getElementById('referencePrintDocument').querySelectorAll('.print-comparison tbody tr').map(row=>row.children.map(cell=>cell.textContent));};
 await f.s1.querySelectorAll('button').find(n=>n.textContent==='Печать / PDF').click();
 assert.deepEqual(rows[0].slice(1),['0,00','100,00','+100,00','—']);assert.equal(rows[1][1],'0,000');assert.equal(rows[2][1],'—');
});

test('new search immediately blocks print and CSV until rows match the search box',async()=>{
 const names=['Ремонт','Покраска'],requested=[],printed=[];
 const f=fixture({referenceChanges:async q=>{
  requested.push(q.search);
  const rows=names.filter(name=>name.includes(q.search)).map(name=>({name,org:'A',before:1,after:2,delta:1,percent:100}));
  return {rows,total:rows.length,searched:rows.length,significant:rows.length,comparable:['A'],counts:{up:2,down:0,new:0,gone:0}};
 }});
 f.window.referenceResults.init();await f.window.referenceResults.refresh(f.scope);
 await f.window.referenceResults.setScreen('s2');
 const print=f.s2.querySelectorAll('button').find(b=>b.textContent==='Печать / PDF');
 const csv=f.s2.querySelector('[data-export-changes]'),input=f.s2.querySelector('input');
 f.window.print=()=>printed.push(f.document.getElementById('referencePrintDocument')
  .querySelectorAll('.print-changes tbody tr').map(row=>row.children[0].textContent));
 input.value='Ремонт';await input.fire('input');
 await print.click();await csv.click();
 assert.deepEqual(printed,[]);assert.deepEqual(f.exports,[]);assert.deepEqual(requested,['']);
 assert.equal(f.s2.getAttribute('aria-busy'),'true');assert.equal(print.inert,true);
 await new Promise(resolve=>setTimeout(resolve,180));
 await print.click();await csv.click();
 assert.deepEqual(printed,[['Ремонт']]);assert.equal(f.exports[0][0].search,'Ремонт');
 assert.equal(f.s2.getAttribute('aria-busy'),'false');
});

test('editing the search invalidates pending print pages, save chooser and earlier search replies',async()=>{
 const f=fixture(),sql=deferred(),chooser=deferred(),olderSearch=deferred(),newerSearch=deferred();
 const page=name=>({rows:[{name,org:'A',before:1,after:2,delta:1,percent:100}],total:1,searched:1,
  significant:1,comparable:['A'],counts:{up:1,down:0,new:0,gone:0}});
 f.window.referenceResults.init();await f.window.referenceResults.refresh(f.scope);await f.window.referenceResults.setScreen('s2');
 const print=f.s2.querySelectorAll('button').find(b=>b.textContent==='Печать / PDF');
 const csv=f.s2.querySelector('[data-export-changes]'),input=f.s2.querySelector('input'),requests=[];
 let prints=0;f.window.print=()=>prints++;f.api.chooseCsvPath=()=>chooser.promise;
 f.api.referenceChanges=q=>{requests.push(q.search);return q.search==='A'?olderSearch.promise:q.search==='B'?newerSearch.promise:sql.promise;};
 const printing=print.click(),exporting=csv.click();await flush();
 input.value='A';await input.fire('input');
 sql.resolve(page('До поиска'));chooser.resolve('/tmp/before-search.csv');await Promise.all([printing,exporting]);
 assert.equal(prints,0);assert.deepEqual(f.exports,[]);
 await new Promise(resolve=>setTimeout(resolve,180));assert.deepEqual(requests,['','A']);
 input.value='B';await input.fire('input');olderSearch.resolve(page('Устаревшая строка'));await flush();
 assert.equal(f.s2.getAttribute('aria-busy'),'true');assert.doesNotMatch(f.s2.querySelector('.changes-table').textContent,/Устаревшая/);
 await new Promise(resolve=>setTimeout(resolve,180));newerSearch.resolve(page('Строка B'));await flush();
 assert.match(f.s2.querySelector('.changes-table').textContent,/Строка B/);
 assert.equal(f.s2.getAttribute('aria-busy'),'false');
});

test('failed changes reads distinguish unknown counts from zero and clear the old sample; summary CSV ignores changes controls',async()=>{
 const f=fixture(),results=f.window.referenceResults;f.scope.organizations=['A','B'];
 results.init();await results.refresh(f.scope);await results.setScreen('s2');
 const chip=f.s2.querySelector('.excluded-orgs'),search=f.s2.querySelector('input');
 assert.equal(chip.hidden,true);
 assert.match(f.s2.querySelector('.quality-counters').textContent,/полные подразделения: 1 из 2/);
 assert.match(f.s2.querySelector('.quality-details').textContent,/изменения по доступным отчётам/);
 assert.deepEqual(f.s2.querySelectorAll('[data-count]').map(n=>n.textContent),['▲ 1','▼ 0','0','0']);
 await f.s2.querySelectorAll('.kpi')[2].click();f.s2.querySelector('[data-sort]').value='percent';
 let calls=0;f.api.referenceChanges=async()=>{calls++;throw Error('read rejected');};
 search.value='я'.repeat(256);await search.fire('input');await new Promise(resolve=>setTimeout(resolve,180));
 assert.equal(calls,1);assert.match(f.s2.querySelector('.table-empty').textContent,/read rejected/);
 assert.deepEqual(f.s2.querySelectorAll('[data-count]').map(n=>n.textContent),['—','—','—','—']);
 assert.ok(f.s2.querySelectorAll('.kpi').every(n=>n.getAttribute('aria-label').includes('нет данных')));
 assert.equal(chip.hidden,true);assert.equal(chip.textContent,'');
 search.value+='я';await search.fire('input');await new Promise(resolve=>setTimeout(resolve,180));
 assert.equal(calls,1);assert.match(f.s2.querySelector('.table-empty').textContent,/512 байт UTF-8/);
 assert.equal(search.getAttribute('aria-invalid'),'true');
 assert.equal(search.getAttribute('aria-describedby'),'referenceChangesMessage');
 assert.equal(f.document.getElementById('referenceChangesRetry').hidden,true);
 assert.equal(f.s2.querySelector('[data-export-changes]').disabled,true);
 await results.setScreen('s1');await f.s1.querySelector('.data-card button').click();
 assert.equal(f.exports.length,1);const q=f.exports[0][0];
 assert.deepEqual([q.search,q.kind,q.sort,q.page,q.minAmount,q.minCount,q.percent],['','all','name',0,0,0,0]);
 assert.deepEqual(Array.from(q.organizations),['A','B']);assert.equal(q.from,f.scope.from);
});
test('retry announces each attempt, keeps the query and allows only one read at a time',async()=>{
 const f=fixture(),results=f.window.referenceResults,requests=[];
 const read=f.api.referenceChanges;
 let reply=()=>Promise.reject(Error('Временный сбой'));
 f.api.referenceChanges=q=>{requests.push(q);return reply(q);};
 results.init();await results.refresh(f.scope);
 f.s2.querySelector('input').value='Обслуживание';f.s2.querySelector('[data-sort]').value='percent';
 await results.setScreen('s2');await f.s2.querySelectorAll('.kpi')[1].click();
 const retry=f.document.getElementById('referenceChangesRetry'),status=f.document.getElementById('referenceChangesStatus');
 const failed=requests.at(-1);
 assert.equal(failed.kind,'down');assert.equal(failed.search,'Обслуживание');assert.equal(failed.sort,'percent');
 assert.equal(retry.hidden,false);assert.match(status.textContent,/Временный сбой/);
 const pending=deferred();reply=()=>pending.promise;
 const retrying=retry.click();await flush();
 assert.equal(retry.hidden,false);assert.equal(retry.getAttribute('aria-disabled'),'true');
 assert.equal(status.textContent,'Загрузка изменений…');
 await retry.click();assert.equal(requests.length,3);assert.deepEqual(requests[2],failed);
 pending.reject(Error('Сбой повторился'));await retrying;
 assert.equal(retry.getAttribute('aria-disabled'),'false');assert.match(status.textContent,/Сбой повторился/);
 reply=read;f.document.activeElement=retry;await retry.click();
 assert.deepEqual(requests[3],failed);assert.equal(retry.hidden,true);
 assert.equal(f.s2.querySelector('.changes-heading h2').focused,true);
 assert.match(status.textContent,/Изменения загружены/);
 assert.match(f.s2.querySelector('.changes-table').textContent,/Work/);
});
test('bounds transition invalidates reads, choosers and controls through screen switches and recovers after failure',async()=>{
 const f=fixture(),r=f.window.referenceResults;r.init();await r.refresh(f.scope);await r.setScreen('s2');
 const chooser=deferred();f.api.chooseCsvPath=()=>chooser.promise;
 const exportPending=f.s2.querySelector('[data-export-changes]').click();
 const reply=deferred();let reads=0,signal;f.api.referenceChanges=(_request,control)=>{reads++;signal=control;return reply.promise;};
 const readPending=r.refresh(f.scope),oldRow=f.s2.querySelector('tbody tr'),caption=f.s2.querySelector('.report-range').textContent;
 r.beginScopeChange(f.scope.revision);assert.equal(signal.aborted,true);
 chooser.resolve('/tmp/obsolete.csv');await exportPending;assert.equal(f.exports.length,0);
 await r.setScreen('s1');await r.setScreen('s2');
 await f.s2.querySelector('input').fire('input');await new Promise(resolve=>setTimeout(resolve,180));
 reply.resolve({rows:[],total:0,searched:0,significant:0,comparable:[],counts:{up:0,down:0,new:0,gone:0}});await readPending;
 assert.equal(reads,1);assert.equal(f.s2.querySelector('tbody tr'),oldRow);assert.equal(f.s2.querySelector('.report-range').textContent,caption);
 for(const screen of [f.s1,f.s2])assert.equal(screen.getAttribute('aria-busy'),'true');
 r.failScopeChange('Не удалось прочитать даты источника');
 assert.equal(f.s2.querySelector('tbody tr'),null);assert.match(f.s2.querySelector('.table-empty').textContent,/даты источника/);
 assert.equal(f.s1.querySelector('.metric-value').textContent,'—');assert.match(f.s1.querySelector('.quality-notice').textContent,/даты источника/);
 assert.equal(f.s2.querySelector('[data-export-changes]').disabled,true);assert.equal(f.s1.querySelector('.data-card button').disabled,true);
 await r.setScreen('s1');await r.setScreen('s2');assert.equal(reads,1);
 await r.refresh(f.scope);assert.equal(reads,2);assert.match(f.s1.querySelector('.metric-value').textContent,/100/);
 r.beginScopeChange(2);assert.equal(f.s1.querySelector('.metric-value').textContent,'—');
});

test('summary and changes print historical quality counts once, separately from each interval',async()=>{
 const f=fixture();
 f.full.invalid_reports=1;
 f.full.import_warning_reports=1;
 const printed=[];
 f.window.print=()=>printed.push(f.document.getElementById('referencePrintDocument').querySelectorAll('p').map(row=>row.textContent));
 f.window.referenceResults.init();
 await f.window.referenceResults.refresh(f.scope);
 for(const [id,screen] of [['s1',f.s1],['s2',f.s2]]){
  await f.window.referenceResults.setScreen(id);
  const counters=screen.querySelector('.quality-counters'),info=screen.querySelector('.quality-info'),details=screen.querySelector('.quality-details');
  assert.match(counters.textContent,/Пропусков: 0.*Есть замечания/);
  assert.doesNotMatch(counters.textContent,/За всю историю|Пропуск —/);
  assert.equal(details.hidden,true);assert.equal(info.getAttribute('aria-controls'),details.id);
  await info.click();assert.equal(details.hidden,false);assert.equal(info.getAttribute('aria-expanded'),'true');
  const banner=details.textContent;
  await info.click();assert.equal(details.hidden,true);
  assert.match(banner,/За всю историю отчётов этого типа: ошибочных отчётов по всем подразделениям — 1/);
  await screen.querySelectorAll('button').find(node=>node.textContent.includes('Печать')).click();
  const paragraphs=printed.at(-1);
  assert.deepEqual(paragraphs.filter(line=>/^(База|Анализ): пропусков отчётов/.test(line)),
   ['База: пропусков отчётов — 0.','Анализ: пропусков отчётов — 0.']);
  assert.equal(paragraphs.filter(line=>line.includes('отчётов с замечаниями в выбранных подразделениях — 1')).length,1);
 }
});

test('a blank sensitivity threshold keeps the dialog open and explicit zero remains valid',async()=>{
 const requests=[];
 const f=fixture({referenceChanges:async q=>{
  requests.push(q);return {rows:[],total:0,searched:0,significant:0,counts:{up:0,down:0,new:0,gone:0},comparable:['A']};
 }});
 f.window.referenceResults.init();await f.window.referenceResults.refresh(f.scope);
 await f.window.referenceResults.setScreen('s2');
 await f.s2.querySelector('.filter-threshold').click();
 const sheet=f.document.getElementById('sheet');
 const [slider,quantity,amount]=sheet.querySelectorAll('input');
 const apply=sheet.querySelectorAll('button').find(b=>b.textContent==='Применить');
 const before=requests.length;
 amount.value='';await apply.click();
 assert.equal(sheet.open,true);assert.equal(requests.length,before);
 slider.value='30';quantity.value='5';amount.value='0';await apply.click();
 assert.equal(sheet.open,false);assert.equal(requests.at(-1).minAmount,0);
});

test('missing baseline explains an unavailable comparison while preserving an observed zero',async()=>{
 const f=fixture();
 const zero={count:0,amount:0,average:null};
 const observed={...f.full,total:zero,available_total:zero};
 const unavailable={...f.full,complete:false,missing:1,total:{count:null,amount:null,average:null},available_reports:0,available_total:{count:null,amount:null,average:null}};
 f.api.nativeAnalysisCompare=async()=>({summary:{before:unavailable,after:observed},divisions:[{organization:'A',before:unavailable.total,after:zero}],top_amount:[],top_count:[]});
 f.api.nativeAnalysisOrganizations=async()=>[{org:'A',complete:true,missing:0,total:zero}];
 f.api.referenceChanges=async()=>({rows:[],total:0,searched:0,significant:0,counts:{up:0,down:0,new:0,gone:0},leader:null,comparable:[]});
 f.window.referenceResults.init();
 await f.window.referenceResults.refresh(f.scope);
 await f.window.referenceResults.setScreen('s2');
 assert.deepEqual(f.s2.querySelectorAll('[data-count]').map(n=>n.textContent),['—','—','—','—']);
 assert.equal(f.s1.querySelector('.metric-value').textContent,'0,00');
 for(const screen of [f.s1,f.s2]){
  const notice=screen.querySelector('.quality-notice').textContent;
  assert.match(notice,/За базовый интервал нет пригодных данных/);
  assert.doesNotMatch(notice,/Сравнение по 0 из/);
 }
 await f.s1.querySelector('.metric-sample').click();
 const sample=f.document.getElementById('sheet');
 assert.match(sample.textContent,/За базовый интервал нет пригодных данных/);
 assert.deepEqual(sample.querySelector('.sample-values tbody tr').children.map(n=>n.textContent),['Сумма','—','0,00']);
 await sample.close();
 let printed,totals;
 f.window.print=()=>{const root=f.document.getElementById('referencePrintDocument');printed=root.textContent;totals=root.querySelector('.print-comparison tbody tr').children.map(n=>n.textContent);};
 const print=f.s2.querySelectorAll('button').find(button=>button.textContent==='Печать / PDF');
 await print.click();
 assert.match(printed,/За базовый интервал нет пригодных данных/);
 assert.deepEqual(totals,['Сумма','—','0,00','—','—']);
});

test('summary uses all known amounts and counts only in the overall average',async()=>{
 const f=fixture(),known={amount:100,count:10,average:10},partial={amount:60,count:5,average:null};
 const current={...f.full,quantity_missing_rows:true,amount_missing_rows:true,available_total:{amount:160,count:15,average:10,summary_average:160/15,partial_average_quantity:10}};
 const baseline={...f.full,available_total:{amount:64,count:8,average:8}};
 f.api.nativeAnalysisCompare=async()=>({summary:{before:baseline,after:current,average:{delta:2,percent:25}},divisions:[],top_amount:[],top_count:[]});
 f.api.nativeAnalysisOrganizations=async()=>[
  {org:'A',complete:false,missing:1,available_total:known,amount_share:62.5},
  {org:'B',complete:false,missing:1,available_total:partial,amount_share:37.5}
 ];
 f.scope.organizations=['A','B'];
 f.window.referenceResults.init();
 await f.window.referenceResults.refresh(f.scope);
 const rows=f.s1.querySelectorAll('tbody tr');
 assert.deepEqual(rows.map(row=>row.children.slice(3).map(cell=>cell.textContent)),[['62,5%','10,00','—'],['37,5%','Нет сопоставимых строк','—']]);
 assert.match(f.s1.querySelector('.quality-notice').textContent,/Доли рассчитаны по заполненным суммам/);
 assert.equal(rows[0].querySelector('.bar i').style.width,'62.5%');
 const card=f.s1.querySelectorAll('.metric-card')[2];
 assert.deepEqual(f.s1.querySelectorAll('.metric-value').map(node=>node.textContent),['160,00','15','10,67']);
 const comparison=card.querySelector('.metric-delta');
 assert.match(comparison.textContent,/По доступным данным/);
 assert.equal(comparison.children.find(node=>node.dataset.metricVariant==='full').textContent,
  'По сопоставимым строкам · ▲ +2,00 (+25,0%)');
 assert.equal(comparison.children.find(node=>node.dataset.metricVariant==='compact').textContent,
  'По сопоставимым строкам · ▲ +25,0%');
 assert.equal(comparison.querySelector('.metric-base').textContent,'Было по сопоставимым строкам 8,00');
 assert.equal(f.s1.querySelector('tfoot tr').children[4].textContent,'10,00');
 assert.equal(card.querySelector('.metric-value').textContent,'10,67');
 let printed;
 f.window.print=()=>{const root=f.document.getElementById('referencePrintDocument');printed={
  observed:root.querySelector('.print-observed').textContent, context:root.textContent
 };};
 const print=f.s1.querySelectorAll('button').find(button=>button.textContent==='Печать / PDF');
 await print.click();
 assert.match(printed.observed,/10,67 По доступным данным/);
 assert.match(printed.context,/строкам с указанными суммой и количеством/);
 current.available_total={amount:60,count:null,average:null};
 await f.window.referenceResults.refresh(f.scope);
 await print.click();
 assert.match(printed.observed,/60,00/);
 assert.doesNotMatch(printed.observed,/Количество0|По доступным данным/);
 for(const [amount,count,text] of [[0,9,'0,00'],[7,0,'—'],[7,-2,'—'],[null,5,'—'],[60,null,'—'],[null,null,'—']]){
  current.available_total={amount,count,average:null,summary_average:amount===0?0:null};
  await f.window.referenceResults.refresh(f.scope);
  assert.equal(card.querySelector('.metric-value').textContent,text);
  const note=f.s1.querySelector('#summaryCsvExplanation'),check=f.s1.querySelector('#summaryPairedCsv');
  const csvValue=text==='—'?'пустая ячейка':text;
  assert.equal(note.querySelector('.csv-average strong').textContent,'Среднее в строке «Итого» — '+csvValue);
  check.checked=true;await check.fire('change');
  assert.deepEqual(note.querySelectorAll('.csv-average strong').map(item=>item.textContent),
   ['Среднее в строке «Итого» — пустая ячейка','Отдельная строка — '+csvValue]);
  assert.doesNotMatch(note.textContent,/NaN|Infinity|совпадают/);
  if(text==='—')assert.equal(f.s1.querySelector('tfoot tr').children[4].textContent,'—');
 }
 assert.equal(f.s1.querySelector('tbody tr').children[3].textContent,'—');
 assert.equal(f.s1.querySelector('.bar'),null);
});

test('summary card separates the paired change from all known values for unequal denominators',async()=>{
 const f=fixture(),base={amount:16,count:2,average:8};
 f.window.referenceResults.init();
 for(const [amount,paired,known,percent] of [[20,10,5,25],[24,12,6,50]]){
  const available={amount,count:4,average:paired,summary_average:known,partial_average_quantity:2};
  const before={...f.full,available_total:base},after={...f.full,available_total:available,amount_missing_rows:true};
  f.api.nativeDailyAnalysisCompare=async()=>({
   summary:{before,after,average:{delta:paired-8,percent},summary_average:{delta:known-8,percent:(known-8)*12.5}},
   divisions:[],organization_ranges:{after:[{...after,org:'A'}]},top_amount:[],top_count:[]
  });
  await f.window.referenceResults.refresh({...f.scope,data:{source_id:null},metric:'average'});
  const card=f.s1.querySelectorAll('.metric-card')[2];
  assert.equal(card.querySelector('.metric-name').textContent+card.querySelector('.metric-value').textContent,
   'Известная сумма / всё количество — '+known+',00');
  assert.equal(card.querySelector('.paired-average').textContent,
   'Среднее по заполненным строкам — '+paired+',00, было 8,00, +'+percent+'%');
  for(const variant of ['full','compact']){
   const change=card.querySelector('.metric-delta').children.find(node=>node.dataset.metricVariant===variant);
   assert.ok(change.textContent.includes('▲')&&change.textContent.includes('+'+percent+',0%'));
  }
  assert.equal(f.s1.querySelector('tbody tr').children[4].textContent,paired+',00');
  const note=f.s1.querySelector('#summaryCsvExplanation'),check=f.s1.querySelector('#summaryPairedCsv');
  const rows=()=>note.querySelectorAll('.csv-average').map(item=>item.textContent);
  assert.equal(check.checked,false);
  assert.deepEqual(rows(),['Среднее в строке «Итого» — '+known+',00 Известная сумма / всё количество']);
  const table=f.s1.querySelector('table').textContent;
  check.checked=true;await check.fire('change');
  assert.deepEqual(rows(),['Среднее в строке «Итого» — '+paired+',00 По строкам с суммой и количеством',
   'Отдельная строка — '+known+',00 Известная сумма / всё количество']);
  assert.doesNotMatch(note.textContent,/совпадают/);
  assert.equal(f.s1.querySelector('table').textContent,table);
  assert.equal(f.exports.length,0);
 }
});

test('summary card honors zero, missing and suppressed paired comparisons on refresh',async()=>{
 const f=fixture();
 f.window.referenceResults.init();
 for(const [base,paired,delta,expected] of [
  [8,0,-8,'0,00, было 8,00, −100%'],[0,10,10,'10,00, было 0,00'],
  [null,10,null,'10,00, нет базы сравнения'],[8,10,null,'10,00, сравнение недоступно'],
  [8,null,null,'Нет сопоставимых строк']
 ]){
  const before={...f.full,available_total:{count:2,amount:base==null?null:base*2,average:base}};
  const after={...f.full,amount_missing_rows:true,available_total:{amount:paired===null?1:paired*2,count:4,
   average:paired,summary_average:paired===null?0.25:paired/2,partial_average_quantity:paired===null?null:2}};
  f.api.nativeAnalysisCompare=async()=>({summary:{before,after,average:{delta,percent:delta===-8?-100:base===0?100:null}},
   divisions:[],top_amount:[],top_count:[]});
  await f.window.referenceResults.refresh(f.scope);
  const card=f.s1.querySelectorAll('.metric-card')[2];
  assert.equal(card.querySelector('.paired-average').textContent,'Среднее по заполненным строкам — '+expected);
  if(delta!==-8)assert.doesNotMatch(card.textContent,/%/);
 }
});

test('summary and print use the paired footer while the observed card keeps all known quantities',async()=>{
 const f=fixture(),base={amount:16,count:2,average:8};
 const current={amount:20,count:4,average:10,partial_average_quantity:2,summary_average:5};
 const before={...f.full,available_total:base},after={...f.full,amount_missing_rows:true,available_total:current};
 f.api.nativeDailyAnalysisCompare=async()=>({
  summary:{before,after,average:{delta:2,percent:25},summary_average:{delta:-3,percent:-37.5}},
  divisions:[{organization:'A',before:base,after:current,average:{delta:2,percent:25}}],
  organization_ranges:{after:[{...after,org:'A',amount_share:100}]},top_amount:[],top_count:[]
 });
 f.window.referenceResults.init();
 await f.window.referenceResults.refresh({...f.scope,data:{source_id:null},metric:'average'});
 const card=f.s1.querySelectorAll('.metric-card')[2];
 assert.equal(card.querySelector('.metric-value').textContent,'5,00');
 assert.equal(card.querySelector('.paired-average').textContent,'Среднее по заполненным строкам — 10,00, было 8,00, +25%');
 assert.doesNotMatch(card.textContent,/37,5%/);
 assert.equal(f.s1.querySelector('tbody tr').children[4].textContent,'10,00');
 assert.equal(f.s1.querySelector('tfoot tr').children[4].textContent,'10,00');
 let printed;
 f.window.print=()=>{printed=f.document.getElementById('referencePrintDocument');};
 await f.s1.querySelectorAll('button').find(b=>b.textContent==='Печать / PDF').click();
 const cells=table=>printed.querySelectorAll(table+' tbody tr').map(r=>r.children.map(c=>c.textContent));
 assert.deepEqual(cells('.print-organizations').map(row=>row.slice(4)),[['10,00','+2,00'],['10,00','+2,00']]);
 assert.deepEqual(cells('.print-observed').at(-1),['Известная сумма / всё количество','5,00 По доступным данным']);
 assert.deepEqual(cells('.print-comparison').at(-1).slice(1),['8,00','10,00','+2,00','+25,0%']);
});

test('paired footer preserves zero and missing values independently of the observed ratio and the baseline',async()=>{
 const f=fixture();
 f.window.referenceResults.init();
 for(const [available,paired,known] of [
  [{amount:0,count:4,average:0,partial_average_quantity:2,summary_average:0},'0,00','0,00'],
  [{amount:null,count:4,average:null,summary_average:null},'—','—'],
  [{amount:1,count:2,average:null,summary_average:0.5},'—','0,50'],
  [{amount:35000,count:19,average:35000/15,partial_average_quantity:15,summary_average:35000/19},'2\u00a0333,33','1\u00a0842,11']
 ]){
  const before={...f.full,complete:false,available_reports:0,available_total:{count:null,amount:null,average:null}};
  const after={...f.full,available_total:available,amount_missing_rows:true};
  f.api.nativeAnalysisCompare=async()=>({summary:{before,after,average:{delta:null,percent:null}},divisions:[],top_amount:[],top_count:[]});
  await f.window.referenceResults.refresh(f.scope);
  const card=f.s1.querySelectorAll('.metric-card')[2];
  assert.equal(f.s1.querySelector('tfoot tr').children[4].textContent,paired);
  assert.equal(card.querySelector('.metric-value').textContent,known);
  assert.doesNotMatch(card.textContent,/%|▲|▼/);
 }
});

test('printed summary separates the paired change from the known sum per total quantity',async()=>{
 const f=fixture(),base={amount:16,count:2,average:8};
 f.window.referenceResults.init();
 for(const [amount,paired,known,percent] of [[20,10,5,25],[24,12,6,50]]){
  const current={amount,count:4,average:paired,partial_average_quantity:2,summary_average:known};
  const before={...f.full,available_total:base},after={...f.full,amount_missing_rows:true,available_total:current};
  const average={delta:paired-8,percent};
  f.api.nativeDailyAnalysisCompare=async()=>({
   summary:{before,after,average,summary_average:{delta:known-8,percent:(known-8)*12.5}},
   divisions:[{organization:'A',before:base,after:current,average}],
   organization_ranges:{after:[{...after,org:'A',amount_share:100}]},top_amount:[],top_count:[]
  });
  await f.window.referenceResults.refresh({...f.scope,data:{source_id:null},metric:'average'});
  let printed;
  f.window.print=()=>{printed=f.document.getElementById('referencePrintDocument');};
  await f.s1.querySelectorAll('button').find(b=>b.textContent==='Печать / PDF').click();
  const rows=printed.querySelectorAll('.print-organizations tbody tr');
  assert.deepEqual(rows.map(row=>row.children[4].textContent),[paired+',00',paired+',00']);
  assert.equal(printed.querySelectorAll('.print-observed tbody tr').at(-1).children[1].textContent,known+',00 По доступным данным');
  assert.deepEqual(printed.querySelectorAll('.print-averages span').map(n=>n.textContent),[
   'Среднее по заполненным строкам — '+paired+',00, было 8,00, +'+percent+'%',
   'Известная сумма / всё количество — '+known+',00'
  ]);
 }
});

test('printed average captions respect missing pairs, zero and unavailable comparisons',async()=>{
 const f=fixture();
 f.window.referenceResults.init();
 for(const [base,paired,delta,expected] of [
  [8,0,-8,'0,00, было 8,00, −100%'],[0,10,10,'10,00, было 0,00'],
  [null,10,null,'10,00, нет базы сравнения'],[8,10,null,'10,00, сравнение недоступно'],
  [8,null,null,'Нет сопоставимых строк']
 ]){
  const before={...f.full,available_total:{count:2,amount:base==null?null:base*2,average:base}};
  const after={...f.full,amount_missing_rows:true,available_total:{amount:paired===null?1:paired*2,count:4,
   average:paired,summary_average:paired===null?0.25:paired/2,partial_average_quantity:paired===null?null:2}};
  f.api.nativeAnalysisCompare=async()=>({summary:{before,after,average:{delta,percent:delta===-8?-100:null}},
   divisions:[],top_amount:[],top_count:[]});
  await f.window.referenceResults.refresh(f.scope);
  let printed;
  f.window.print=()=>{printed=f.document.getElementById('referencePrintDocument');};
  await f.s1.querySelectorAll('button').find(b=>b.textContent==='Печать / PDF').click();
  const captions=printed.querySelectorAll('.print-averages span');
  assert.equal(captions[0]?.textContent,'Среднее по заполненным строкам — '+expected);
  assert.equal(captions[1]?.textContent,'Известная сумма / всё количество — '+(paired===null?'0,25':paired===0?'0,00':'5,00'));
 }
});

test('summary CSV paired averages require an explicit selection for each save',async()=>{
 for(const daily of [false,true]){
  const f=fixture(),s={...f.scope};
  if(daily){
   s.data={source_id:'a'};
   f.api.nativeDailyAnalysisCompare=async()=>({
    summary:{before:f.full,after:f.full},divisions:[],top_amount:[],top_count:[],
    organization_ranges:{after:[{...f.full,org:'A'}],before:[]}
   });
   f.api.nativeDailySummaryCsv=async(...args)=>f.exports.push(args);
  }
  const results=f.window.referenceResults;
  results.init();await results.refresh(s);
  const option=f.s1.querySelector('#summaryPairedCsv'),save=f.s1.querySelector('.data-card button');
  assert.ok(option);assert.equal(option.checked,false);
  const names=[];f.api.chooseCsvPath=async name=>{names.push(name);return name;};
  await save.click();
  option.checked=true;await save.click();
  assert.equal(option.checked,false);
  await save.click();
  assert.deepEqual(names,['svodka-2024-01-02-2024-01-02.csv','svodka-paired-2024-01-02-2024-01-02.csv',names[0]]);
  assert.equal(f.exports.length,3);
  assert.deepEqual(f.exports.map(args=>args[daily?3:2]),[undefined,true,undefined]);
  assert.deepEqual(f.exports[0][0],f.exports[1][0]);
  option.checked=true;f.api.chooseCsvPath=async()=>null;await save.click();
  assert.equal(f.exports.length,3);assert.equal(option.checked,false);
  const pending=deferred();f.api.chooseCsvPath=()=>pending.promise;
  option.checked=true;await option.fire('change');const saving=save.click();
  const note=f.s1.querySelector('#summaryCsvExplanation');
  assert.ok(option.disabled&&option.checked);
  assert.match(note.textContent,/Отдельная строка/);
  await results.refresh(null);
  assert.ok(note.hidden&&!option.checked);
  assert.equal(note.textContent,'');
  pending.resolve('stale.csv');await saving;
  assert.equal(f.exports.length,3);assert.equal(option.disabled,true);
 }
});

test('summary retry cannot double send or retry an obsolete selection',async()=>{
 const f=fixture(),api=f.window.referenceResults,read=f.api.nativeAnalysisCompare;
 api.init();
 f.api.nativeAnalysisCompare=async()=>{throw Error('failed')};
 await api.refresh(f.scope);
 const retry=()=>f.s1.querySelectorAll('button').find(b=>b.textContent==='Повторить расчёт');
 const obsolete=retry();assert.ok(obsolete);
 await f.s1.querySelectorAll('button').find(n=>n.textContent==='Проверить отчёты').click();
 const dialog=f.document.getElementById('sheet');
 assert.doesNotMatch(dialog.textContent,/К составу сравнения/);
 assert.match(dialog.textContent,/Состав сравнения будет доступен после расчёта сводки/);
 assert.ok(dialog.querySelectorAll('button').some(b=>b.textContent==='Повторить расчёт'));
 await dialog.close();
 await api.refresh({...f.scope,from:'2024-02-01',to:'2024-02-02'});
 let requests=0;const gate=deferred();
 f.api.nativeAnalysisCompare=async(...args)=>{requests++;await gate.promise;return read(...args);};
 await obsolete.click();assert.equal(requests,0);
 const current=retry(),pending=current.click();await current.click();
 assert.equal(requests,1);gate.resolve();await pending;
 assert.equal(f.s1.getAttribute('aria-busy'),'false');assert.equal(retry(),undefined);
});

test('summary CSV explains each one-time choice and resets it on picker and write failures',async()=>{
 const f=fixture(),results=f.window.referenceResults;
 results.init();await results.refresh(f.scope);
 const save=f.s1.querySelector('.data-card button'),check=f.s1.querySelector('#summaryPairedCsv');
 const note=f.s1.querySelector('#summaryCsvExplanation');
 for(const node of [save,check])assert.equal(node.getAttribute('aria-describedby'),note.id);
 assert.equal(note.getAttribute('aria-live'),'polite');assert.equal(note.getAttribute('aria-atomic'),'true');
 assert.equal(note.hidden,false);assert.match(note.textContent,/Только для следующего CSV.*Сводка не изменится.*Итого» — 10,00.*всё количество/);
 const initial=note.textContent;
 const names=[];
 for(const fail of ['picker','write']){
  check.checked=true;await check.fire('change');
  assert.match(note.textContent,/Оба значения совпадают.*Итого» — 10,00.*с суммой и количеством.*Отдельная строка — 10,00.*всё количество/);
  f.api.chooseCsvPath=async name=>{assert.equal(check.disabled,true);names.push(name);if(fail==='picker')throw Error('picker');return name;};
  f.api.referenceSummaryCsv=async()=>{throw Error('write');};
  await save.click();
  assert.equal(check.checked,false);assert.equal(check.disabled,false);
  assert.equal(note.textContent,initial);
  f.api.chooseCsvPath=async name=>{names.push(name);return null;};
  await save.click();
 }
 assert.deepEqual(names.map(n=>n.includes('paired')),[true,false,true,false]);
 await results.refresh(null);assert.equal(note.hidden,true);
});

test('CSV preview distinguishes rounding, hides stale numbers and follows table visibility',async()=>{
 const f=fixture(),results=f.window.referenceResults;
 const current={...f.full,available_total:{count:4,amount:40,average:10.001,summary_average:10,partial_average_quantity:2}};
 f.api.nativeAnalysisCompare=async()=>({summary:{before:f.full,after:current},divisions:[],top_count:[],top_amount:[]});
 results.init();await results.refresh(f.scope);
 const check=f.s1.querySelector('#summaryPairedCsv'),note=f.s1.querySelector('#summaryCsvExplanation');
 check.checked=true;await check.fire('change');
 assert.match(note.textContent,/После округления значения совпадают/);
 assert.doesNotMatch(note.textContent,/Оба значения совпадают/);
 const loading=deferred(),read=f.api.nativeAnalysisCompare;
 f.api.nativeAnalysisCompare=()=>loading.promise;
 const refresh=results.refresh(f.scope);
 assert.equal(check.checked,false);assert.equal(check.disabled,true);
 assert.equal(note.textContent,'');assert.equal(note.hidden,true);
 loading.reject(Error('failed'));await refresh;
 assert.equal(note.hidden,true);assert.equal(check.disabled,true);
 f.api.nativeAnalysisCompare=read;
 f.window.reportPicker={active:{blocks:[{id:'table',visible:false}]}};
 await results.refresh(f.scope);
 assert.ok(check.parentElement.hidden&&note.hidden&&f.s1.querySelector('.data-card button').hidden);
});

test('metric-only changes use the successful display snapshot, including selected work, but not other workspaces or stale data',async()=>{
 const f=fixture(),r=f.window.referenceResults;
 f.window.sharedWorkspace={state:{workspace_token:'common'}};
 f.window.unifiedUI={snapshot:{revision:1,reports:3},revision:1};
 r.init();
 let s={...f.scope,workspaceToken:'common',allNames:false,selectedNames:['work']};
 await r.refresh(s);assert.equal(f.calls.length,2);
 const values=f.selected.textContent;
 for(const metric of ['count','amount']){
  s={...s,metric};await r.refresh(s);
  assert.equal(f.calls.length,2);
  assert.equal(f.selected.textContent,values);
  assert.equal(f.s1.getAttribute('aria-busy'),'false');
 }
 await r.refresh(s);assert.equal(f.calls.length,4,'explicit refresh');
 f.window.sharedWorkspace.state.workspace_token='personal';
 s={...s,workspaceToken:'personal',metric:'count'};await r.refresh(s);
 assert.equal(f.calls.length,6);
 f.window.unifiedUI.snapshot={revision:1,reports:3};
 await r.refresh({...s,metric:'amount'});assert.equal(f.calls.length,8);
 await r.refresh({...s,selectedNames:['other']});assert.equal(f.calls.length,10);
});
test('active changes reuse the ready page, merge parallel clicks and retry failures',async()=>{
 const f=fixture(),r=f.window.referenceResults,gate=deferred(),read=f.api.referenceChanges;
 let n=0;
 f.api.referenceChanges=async q=>{n++;if(n===1)await gate.promise;if(n===2)throw Error('rejected');return read(q);};
 r.init();await r.refresh(f.scope);
 const first=r.setScreen('s2'),repeat=r.setScreen('s2');gate.resolve();await Promise.all([first,repeat]);
 assert.equal(n,1);
 await r.setScreen('s2');assert.equal(n,1);
 await r.refresh({...f.scope,revision:2});assert.equal(n,2);
 await r.setScreen('s2');assert.equal(n,3);
 await r.setScreen('s2');assert.equal(n,3);
});

test('a delayed comparison cannot join a new snapshot at the same revision and token',async()=>{
 const f=fixture(),r=f.window.referenceResults,gate=deferred(),read=f.api.nativeAnalysisCompare;
 f.window.unifiedUI={snapshot:{revision:1,reports:3},generation:1};
 r.init();
 let n=0;
 f.api.nativeAnalysisCompare=async(...params)=>{
  const i=++n;
  if(i===1)await gate.promise;
  const result=await read(...params);
  const total={...f.total,amount:i===1?111111:222222};
  result.summary={...result.summary,after:{...f.full,total,available_total:total}};
  return result;
 };
 const a=r.refresh(f.scope);
 f.window.unifiedUI.snapshot={revision:1,reports:3};f.window.unifiedUI.generation++;
 r.beginScopeChange(1,true);
 const b=r.refresh(f.scope);
 gate.resolve();await Promise.all([a,b]);assert.equal(n,2);
 await r.refresh({...f.scope,metric:'count'});
 assert.equal(n,2);
 assert.match(f.s1.textContent.replace(/\s/g,''),/222222/);
 assert.doesNotMatch(f.s1.textContent.replace(/\s/g,''),/111111/);
});
test('metric change during selected work comparison shares the pending read',async()=>{
 const f=fixture(),r=f.window.referenceResults,gate=deferred(),read=f.api.nativeAnalysisCompare;
 const s={...f.scope,allNames:false,selectedNames:['work']};
 r.init();
 let n=0;
 f.api.nativeAnalysisCompare=async(...args)=>{if(++n===2)await gate.promise;return read(...args);};
 const first=r.refresh(s);await new Promise(resolve=>setImmediate(resolve));
 const second=r.refresh({...s,metric:'count'});gate.resolve();await Promise.all([first,second]);
 assert.equal(n,2);assert.equal(f.selected.hidden,false);assert.equal(f.selected.getAttribute('aria-busy'),'false');
});

test('a replaced snapshot unlocks pending panels and blocks a stale repeat at the same revision',async()=>{
 const f=fixture(),r=f.window.referenceResults,gate=deferred();
 f.window.unifiedUI={snapshot:{revision:1,reports:3},generation:1};
 const read=f.api.referenceChanges;
 let count=0;
 f.api.referenceChanges=async q=>{count++;await gate.promise;return read(q);};
 r.init();await r.refresh(f.scope);
 const old=r.setScreen('s2');
 f.window.unifiedUI.snapshot={revision:1,reports:3};
 gate.resolve();await old;
 assert.equal(f.s2.getAttribute('aria-busy'),'false');
 assert.equal(f.s2.querySelector('[data-export-changes]').disabled,true);
 await r.setScreen('s2');assert.equal(count,1);
 await r.refresh(f.scope);assert.equal(count,2);
 assert.equal(f.s2.getAttribute('aria-busy'),'false');
});
test('a replacement snapshot during the path picker cannot write the previous summary',async()=>{
 const f=fixture(),r=f.window.referenceResults,gate=deferred();
 f.window.unifiedUI={snapshot:{revision:1,reports:3},generation:1};
 r.init();await r.refresh(f.scope);
 let writes=0,asked=0;
 f.api.chooseCsvPath=async()=>{asked++;await gate.promise;return 'example.csv';};
 f.api.referenceSummaryCsv=async()=>{writes++;};
 const pending=f.s1.querySelector('.data-card button').click();
 assert.equal(asked,1);
 f.window.unifiedUI.snapshot={revision:1,reports:3};
 gate.resolve();await pending;
 assert.equal(writes,0);
 await r.refresh(f.scope);await f.s1.querySelector('.data-card button').click();
 assert.equal(writes,1);
});
