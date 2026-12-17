const fs=require('node:fs');
const vm=require('node:vm');
const assert=require('node:assert/strict');
const {test}=require('node:test');

const html=require('./browser-source.cjs').browserSource(fs.readFileSync('index.html','utf8'));
const scripts=[...html.matchAll(/<script(?:\s[^>]*)?>([\s\S]*?)<\/script>/g)];
assert.equal(scripts.length,2,'The application must remain standalone with two inline scripts');

class MockNode {
  constructor(tag){
    this.tag=tag;
    this.children=[];
    this.dataset={};
    this.attributes={};
    this.listeners={};
    this.clientWidth=900;
    this.style={setProperty(name,value){this[name]=value;}};
  }
  append(...nodes){this.children.push(...nodes);}
  replaceChildren(...nodes){this.children=[...nodes];}
  setAttribute(name,value){this.attributes[name]=value;}
  addEventListener(name,listener){this.listeners[name]=listener;}
  contains(){return false;}
  querySelector(){return null;}
  focus(){}
  querySelectorAll(){return [];}
}
const context=vm.createContext({
  console,
  window:{matchMedia:()=>({matches:false})},
  document:{
    createElement:tag=>new MockNode(tag),
    createElementNS:(_ns,tag)=>new MockNode(tag)
  }
});
vm.runInContext(scripts[1][1].replace(/\n(?:window\.appReady=)?main\(\);\s*$/,'\n'),context);
const run=(expression,values={})=>{
  Object.assign(context,values);
  return vm.runInContext(expression,context);
};

test('standalone date ranges keep the final month and reject a week crossing the last year',()=>{
  assert.deepEqual(Array.from(run(`[
    addDays('0001-01-01',-1),addMonths('9999-12-01',1),periodEnd('9999-12-27','week'),
    lastDayOfMonth('9999-12-01'),validReportDate('0000-12-31'),
    rangePeriods('day','9999-12-31','9999-12-31').length,
    rangePeriods('week','9999-12-27','9999-12-27').length
  ]`)),[null,null,null,'9999-12-31',false,1,0]);
});

test('standalone period tables render only the selected page',()=>{
  const result=run(`(()=>{
    const root=elem('div'),periods=Array.from({length:366},(_,i)=>i);
    const pages=[];
    renderPeriodTables(root,periods,(tables,page,offset)=>{
      pages.push([offset,page.length,page[0],page.at(-1),tables.children.length]);
      tables.append(elem('table'));
    });
    const select=root.children[0].children[1];
    select.value=select.children.at(-1).value;
    select.listeners.change();
    return JSON.stringify(pages);
  })()`);
  assert.deepEqual(JSON.parse(result),[[0,24,0,23,0],[360,6,360,365,0]]);
});

test('group coverage counts unique names from all sources, including saved groups',()=>{
  const result=run(`(()=>{
    const oldReports=state.reports,oldSettings=state.settings;
    try{
      state.reports=[{rows:[{work:'Альфа',organization:'СМУ16'},{work:'Альфа',organization:'АВТО'},{work:'Бета',organization:'АВТО'}]}];
      state.settings={...oldSettings,catalog:[{work:'Альфа'},{work:'Каталог'}],groups:[{id:'a',name:'Группа',works:['Альфа','Бета']},{id:'b',name:'Архив',works:['Старая работа']}]};
      return groupingCoverage();
    }finally{state.reports=oldReports;state.settings=oldSettings;}
  })()`);
  assert.equal(result.total,4);assert.equal(result.grouped,3);assert.equal(result.ungrouped,1);
});

test('three periods versus three reuse grouped weighted totals for days, weeks and months',()=>{
  for(const type of ['day','week','month']){
    const result=run(`(()=>{
      const organizations=['СМУ16','АВТО'],groups=[{id:'g',name:'Общая группа',works:['Альфа','Бета']}];
      const reports=Array.from({length:6},(_,i)=>{
        const start=shiftPeriod(type,type==='week'?'2026-09-07':'2026-01-01',i),k=i+1;
        return {id:start,type,start,end:periodEnd(start,type),organizations,totals:[],warnings:[],rows:[{organization:organizations[0],work:'Альфа',count:k/2,amount:10*k*k},{organization:organizations[1],work:'Бета',count:1.5*k,amount:20*k*k}]};
      });
      const index=buildReportIndex(reports,groups,{type,organizations});
      const before=aggregateReportRange(index,{from:reports[0].start,to:reports[2].start,organizations,names:new Set(['Общая группа'])});
      const after=aggregateReportRange(index,{from:reports[3].start,to:reports[5].start,organizations,names:new Set(['Общая группа'])});
      const changes=analyzeContributions(before,after);
      return {before,after,changes,groups:before.by.size};
    })()`,{type});
    assert.equal(result.before.complete,true);assert.equal(result.after.complete,true);assert.equal(result.groups,1);
    assert.equal(result.before.total.count,12);assert.equal(result.before.total.amount,420);assert.equal(result.before.total.average,35);
    assert.equal(result.after.total.count,30);assert.equal(result.after.total.amount,2310);assert.equal(result.after.total.average,77);
    assert.equal(result.changes.amount.delta,1890);assert.equal(result.changes.amount.reconciled,true);assert.equal(result.changes.count.delta,18);
  }
});

test('known amounts contribute to browser totals while incomplete averages and comparisons stay unavailable',()=>{
  const result=run(`(()=>{
    const organizations=['A'],orgs=new Set(organizations);
    const row=(work,count,amount)=>({organization:'A',work,count,amount});
    const report=(start,rows)=>({id:start,type:'day',start,end:start,organizations,rows});
    const first=report('2026-11-01',[row('one',10,100),row('two',5,null)]);
    const second=report('2026-11-02',[row('one',4,null),row('zero',0,0)]);
    const third=report('2026-11-03',[row('one',10,100),row('zero',0,50)]);
    const groups=[{id:'g',name:'Group',works:['one','two']}];
    const index=buildReportIndex([first,second,third],groups,{type:'day',organizations});
    const ungrouped=buildReportIndex([first,second,third],[],{type:'day',organizations});
    const range=(source,from,to=from,names=null)=>aggregateReportRange(source,{from,to,organizations,names});
    const current=range(index,first.start),across=range(ungrouped,first.start,second.start,new Set(['one']));
    const zero=range(ungrouped,second.start),allKnown=range(ungrouped,third.start);
    const unknown=range(ungrouped,first.start,first.start,new Set(['two']));
    const missing=range(index,first.start,'2026-11-04');
    let selected;
    const oldSelection=state.selectedCategories,oldGroups=state.settings.groups;
    try {
      state.selectedCategories=new Set(['one','two']);state.settings.groups=[];
      selected=selectedSummary(first,orgs);
    } finally {state.selectedCategories=oldSelection;state.settings.groups=oldGroups;}
    return {
      current:current.total,orgAmount:current.orgs.get('A').amount,group:current.by.get('group:g'),
      groupAverage:rangeMetric(current,null,'group:g','average'),across:across.total,work:across.by.get('work:one'),
      selected,zero:zero.total,allKnown:allKnown.total,unknown:unknown.total,missing:missing.total,
      delta:analyzeContributions(current,current).amount.delta,shares:analyzeStructure(current,current,'amount',12).sharesValid,
      formatted:formatTotal(current.total,'amount')
    };
  })()`);
  assert.equal(result.current.count,15);
  assert.equal(result.current.amount,100);
  assert.equal(result.current.average,null);
  assert.equal(result.current.amountPartial,true);
  assert.equal(result.orgAmount,100);
  assert.equal(result.group.amount,null);
  assert.equal(result.groupAverage,null);
  assert.equal(result.across.count,14);
  assert.equal(result.across.amount,100);
  assert.equal(result.across.average,null);
  assert.equal(result.work.amount,null);
  assert.equal(result.selected.amount,100);
  assert.equal(result.selected.amountPartial,true);
  assert.equal(result.selected.by.get('two').amount,null);
  assert.equal(result.zero.amount,0);
  assert.equal(result.zero.amountPartial,true);
  assert.equal(result.allKnown.amount,150);
  assert.equal(result.allKnown.average,15);
  assert.equal(result.allKnown.amountPartial,undefined);
  assert.equal(result.unknown.amount,null);
  assert.equal(result.missing.amount,null);
  assert.equal(result.delta,null);
  assert.equal(result.shares,false);
  assert.match(result.formatted,/100,00 \(частично\)/);
});

test('range comparisons do not turn missing, duplicate or overlapping reports into zero',()=>{
  const result=run(`(()=>{
    const organizations=['СМУ16','АВТО'];
    const make=i=>{const start=shiftPeriod('week','2026-09-07',i);return {id:String(i),type:'week',start,end:periodEnd(start,'week'),organizations,rows:organizations.map(organization=>({organization,work:'Работа',count:0,amount:0})),totals:[],warnings:[]};};
    const reports=Array.from({length:6},(_,i)=>make(i));
    const get=items=>{const index=buildReportIndex(items,[],{type:'week',organizations});return aggregateReportRange(index,{from:reports[0].start,to:reports[2].start,organizations});};
    const zero=get(reports),missing=get(reports.filter((_,i)=>i!==1)),duplicate=get([...reports,{...reports[1],id:'copy'}]);
    const start=addDays(reports[1].start,1),overlap=get([...reports,{...reports[1],id:'overlap',start,end:periodEnd(start,'week')}]);
    return {zero,missing,duplicate,overlap,zeroPercent:changeMeasure(0,12,0,0).percent};
  })()`);
  assert.equal(result.zero.complete,true);assert.equal(result.zero.total.count,0);assert.equal(result.zero.total.amount,0);assert.equal(result.zero.total.average,null);assert.equal(result.zeroPercent,null);
  for(const key of ['missing','duplicate','overlap']){assert.equal(result[key].complete,false,key);assert.equal(result[key].total.amount,null,key);}
});

test('name search puts prefixes before substrings for every query length',()=>{
  const names=['Проверка датчика','Датчик Б','Замена датчика','Демонтаж','Датчик А','Диагностика'];
  assert.deepEqual(Array.from(run("searchNames(names,' д ')",{names})),['Датчик А','Датчик Б','Демонтаж','Диагностика','Замена датчика','Проверка датчика']);
  assert.deepEqual(Array.from(run("searchNames(names,'ДИ')",{names})),['Диагностика']);
  assert.deepEqual(Array.from(run("searchNames(names,'ДАТ')",{names})),['Датчик А','Датчик Б','Замена датчика','Проверка датчика']);
  assert.deepEqual(Array.from(run("searchNames(names,'   ')",{names})),names,'Empty query retains the original order');
  assert.equal(names[0],'Проверка датчика','Search never mutates the input');
  assert.equal(run("searchNames(names,'нет совпадений').length",{names}),0);
  const go=['Автомобиль','Агрегат горелки','Ремонт горелки','Гофра','Горелка','Головка блока'];
  assert.deepEqual(Array.from(run("searchNames(go,'го')",{go})),['Головка блока','Горелка','Гофра','Агрегат горелки','Ремонт горелки']);
});

test('long queries can match related group names while short queries match the displayed name',()=>{
  const entries=[{name:'Замена узла',group:'Датчики'},{name:'Датчик Б',group:''},{name:'Датчик А',group:''}];
  assert.deepEqual(Array.from(run("searchNames(entries,'дат',x=>x.name,x=>[x.group]).map(x=>x.name)",{entries})),['Датчик А','Датчик Б','Замена узла']);
  assert.deepEqual(Array.from(run("searchNames(entries,'да',x=>x.name,x=>[x.group]).map(x=>x.name)",{entries})),['Датчик А','Датчик Б']);
});
const nodes=root=>[root,...root.children.flatMap(nodes)];

test('daily dates, leap days and missing day diagnostics use one-day steps',()=>{
  assert.equal(run("periodEnd('2024-02-28','day')"),'2024-02-28');
  assert.equal(run("shiftPeriod('day','2024-02-28',1)"),'2024-02-29');
  assert.equal(run("shiftPeriod('day','2024-03-01',-1)"),'2024-02-29');
  assert.equal(run("displayPeriod({type:'day',start:'2026-11-16',end:'2026-11-16'})"),'16.11.2026');
  assert.equal(run("plotPeriodLabel({type:'day',start:'2026-11-16',end:'2026-11-16'})"),'16.11');
  assert.deepEqual(Array.from(run("rangePeriods('day','2024-02-28','2024-03-01').map(p=>p.start)")),['2024-02-28','2024-02-29','2024-03-01']);
  const result=run(`(()=>{
    const organizations=['СМУ16'],report=start=>({id:start,type:'day',start,end:start,organizations,rows:[{organization:'СМУ16',work:'Работа',count:0.5,amount:10}],totals:[],warnings:[]});
    const reports=[report('2026-11-01'),report('2026-11-03')],index=buildReportIndex(reports,[],{type:'day',organizations}),range=aggregateReportRange(index,{from:'2026-11-01',to:'2026-11-03',organizations});
    const gaps=collectQualityIssues(reports,organizations).filter(issue=>issue.type==='missing'&&issue.period?.type==='day');
    const duplicate=buildReportIndex([...reports,{...reports[0],id:'copy'}],[],{type:'day',organizations});
    return {range,gaps,duplicate};
  })()`);
  assert.equal(result.range.complete,false);assert.equal(result.range.total.amount,null);
  assert.ok(result.gaps.some(issue=>issue.period.start==='2026-11-02'));
  assert.ok(result.duplicate.issues.some(issue=>issue.type==='duplicate'));
});

test('daily baseline and changes ignore overlapping week and month totals',()=>{
  const result=run(`(()=>{
    const organizations=['СМУ16'],report=(start,i,type='day')=>({id:start+type,type,start,end:periodEnd(start,type),organizations,rows:[{organization:'СМУ16',work:'Работа',count:i,amount:i*i*10}],totals:[],warnings:[]});
    const days=Array.from({length:6},(_,i)=>report(addDays('2026-11-01',i),i+1));
    const reports=[...days,report('2026-11-01',1000,'week'),report('2026-11-01',2000,'month')];
    const index=buildReportIndex(reports,[],{type:'day',organizations}),total=aggregateReportRange(index,{from:'2026-11-01',to:'2026-11-06',organizations});
    const usual=analyzeUsual(index,{period:'2026-11-06',window:4,organizations});
    const regularity=analyzeRegularity(index,{from:'2026-11-01',to:'2026-11-06',organizations,longGap:4});
    const changes=analyzeWorkChanges(reports,[],{type:'day',method:'previous',from:'2026-11-06',to:'2026-11-06',organizations,percent:0,minCount:0,minAmount:0});
    const pairs=analyzeWorkChanges(reports,[],{type:'day',method:'range',from:'2026-11-01',to:'2026-11-03',organizations,percent:0,minCount:0,minAmount:0});
    return {total,usual,regularity,changes,pairs};
  })()`);
  assert.equal(result.total.total.count,21);assert.equal(result.total.total.amount,910);
  assert.equal(result.usual.used,4);assert.equal(result.usual.rows[0].count.base,3.5);assert.equal(result.usual.rows[0].amount.base,135);
  assert.equal(result.regularity.used,6);assert.equal(result.regularity.expected,6);
  assert.equal(result.changes.rows.length,1);assert.equal(result.changes.rows[0].basePeriod.start,'2026-11-05');assert.equal(result.changes.rows[0].amount.delta,110);
  assert.equal(result.pairs.rows.length,2);
});
const organizations=['СМУ16','АВТО'];
const metrics=['amount','count','average'];
const periods=[
  {type:'week',start:'2026-10-19',end:'2026-10-25'},
  {type:'week',start:'2026-10-26',end:'2026-11-01'}
];
const data=[
  new Map([['СМУ16',{amount:100,count:2,average:50}],['АВТО',{amount:200,count:4,average:50}]]),
  new Map([['СМУ16',{amount:60,count:3,average:20}],['АВТО',{amount:120,count:2,average:60}]])
];

test('two departments and three metrics produce six distinct series',()=>{
  const series=run('departmentMultiSeries(organizations,metrics,data)',{organizations,metrics,data});
  assert.equal(series.length,6);
  assert.equal(new Set(series.map(s=>s.label)).size,6);
  assert.deepEqual(Array.from(series.filter(s=>s.metric==='average'),s=>s.values[1]),[20,60]);
  const maxima=run('departmentScaleMax(series)',{series});
  assert.equal(maxima.get('amount'),200);
  assert.equal(maxima.get('count'),4);
  assert.equal(maxima.get('average'),60);
});

test('line and bar modes render six series with correct labels and source-value tooltips',()=>{
  for(const [mode,shape,expected] of [['line','polyline',6],['bar','rect',12]]){
    const root=new MockNode('div');
    run('state.chart=mode;drawDepartmentMultiChart(periods,organizations,metrics,data,root)',{
      root,mode,periods,organizations,metrics,data
    });
    const all=nodes(root);
    const plot=all.find(node=>node.tag==='svg'&&node.attributes.role==='img');
    assert.ok(plot,'График SVG существует');
    assert.equal(nodes(plot).filter(node=>node.tag===shape&&(mode==='line'||node.dataset.chartTooltip)).length,expected);
    assert.equal(all.filter(node=>node.attributes.role==='listitem').length,6);
    const marks=all.filter(node=>node.dataset.chartTooltip);
    assert.equal(marks.length,12);
    assert.ok(marks.some(node=>node.dataset.chartTooltip.includes('СМУ16 · Сумма')));
    assert.ok(marks.some(node=>node.dataset.chartTooltip.includes('АВТО · Средняя')));
  }
});

test('missing values are gaps, while real zeros are plotted',()=>{
  const missing=[
    data[0],
    new Map([['СМУ16',{amount:0,count:0,average:null}],['АВТО',{amount:null,count:null,average:null}]])
  ];
  const series=run('departmentMultiSeries(organizations,metrics,missing)',{organizations,metrics,missing});
  assert.equal(series.find(s=>s.organization==='АВТО'&&s.metric==='count').values[1],null);
  assert.equal(series.find(s=>s.organization==='СМУ16'&&s.metric==='count').values[1],0);
  const root=new MockNode('div');
  run('state.chart="line";drawDepartmentMultiChart(periods,organizations,metrics,missing,root)',{
    root,periods,organizations,metrics,missing
  });
  assert.equal(nodes(root).filter(node=>node.dataset.chartTooltip).length,8);
  assert.equal(nodes(root).filter(node=>node.tag==='polyline').length,2);
});

test('negative values use absolute maxima for normalized scale',()=>{
  const negative=run("departmentScaleMax(departmentMultiSeries(['A'],['amount'],[new Map([['A',{amount:-350}]])]))");
  assert.equal(negative.get('amount'),350);
});

test('average is calculated per period; incomplete department remains null',()=>{
  const row=(organization,count,amount)=>({organization,work:'Работа',count,amount});
  const reports=[
    {id:'w1',type:'week',start:'2026-10-19',end:'2026-10-25',
      rows:[row('СМУ16',2,100),row('АВТО',4,200)],
      organizations:['СМУ16','АВТО'],totals:[],warnings:[]},
    {id:'w2',type:'week',start:'2026-10-26',end:'2026-11-01',
      rows:[row('СМУ16',0,0)],
      organizations:['СМУ16'],totals:[],warnings:[]}
  ];
  const index=run("buildReportIndex(reports,[],{type:'week',organizations})",{reports,organizations});
  const trend=run("departmentTrendData(index,'2026-10-19','2026-10-26',organizations)",{index,organizations});
  assert.equal(trend.periods.length,2);
  assert.equal(trend.data[0].get('СМУ16').average,50);
  assert.equal(trend.data[0].get('АВТО').average,50);
  assert.equal(trend.data[1].get('СМУ16').count,0);
  assert.equal(trend.data[1].get('СМУ16').average,null);
  assert.equal(trend.data[1].get('АВТО').average,null);
});

test('solid/dashed/dotted line styles are tied to metrics, not selection order',()=>{
  assert.equal(run("departmentMetricStyle('amount').dash"),null);
  assert.equal(run("departmentMetricStyle('count').dash"),'8 4');
  assert.equal(run("departmentMetricStyle('average').dash"),'2 4');
  const root=new MockNode('div'),selected=['average','count'];
  run('state.chart="line";drawDepartmentMultiChart(periods,organizations,selected,data,root)',{
    root,periods,organizations,selected,data
  });
  const all=nodes(root);
  const legendItems=all.filter(node=>node.attributes.role==='listitem');
  assert.equal(legendItems.length,4);
  // Для каждого подразделения первая линия относится к средней, вторая — к количеству.
  for(let i=0;i<legendItems.length;i+=2){
    const dotted=legendItems[i].children[0].children[0];
    const dashed=legendItems[i+1].children[0].children[0];
    assert.equal(dotted.attributes['stroke-dasharray'],'2 4');
    assert.equal(dashed.attributes['stroke-dasharray'],'8 4');
    assert.equal(dotted.attributes.stroke,dashed.attributes.stroke,'Цвет одного подразделения одинаков');
  }
  const linePaths=all.filter(node=>node.tag==='polyline');
  assert.ok(linePaths.some(node=>node.attributes['stroke-dasharray']==='2 4'));
  assert.ok(linePaths.some(node=>node.attributes['stroke-dasharray']==='8 4'));
});

test('all twelve department and metric swatches match actual marks in either orientation',()=>{
  const orgs=['СМУ16','АВТО','A','B'],values=periods.map(()=>new Map(orgs.map(org=>[org,{amount:30,count:3,average:10}])));
  for(const orientation of ['horizontal','vertical']){
    const root=new MockNode('div');
    run("state.chart='bar';drawDepartmentMultiChart(periods,orgs,metrics,values,root,{orientation})",{periods,orgs,metrics,values,root,orientation});
    const all=nodes(root),items=all.filter(node=>node.attributes.role==='listitem'),marks=all.filter(node=>node.dataset.chartTooltip);
    assert.equal(marks.length,24);assert.equal(items.length,12);
    items.forEach((item,i)=>{
      const swatch=item.children[0].children[0],mark=marks[i*2];assert.equal(mark.attributes.fill,swatch.attributes.fill);assert.equal(mark.attributes.stroke,swatch.attributes.stroke);
      if(i%3===0)assert.equal(mark.attributes.stroke,mark.attributes.fill);
      else{const pattern=all.find(node=>'url(#'+node.attributes.id+')'===mark.attributes.fill);assert.equal(pattern.children[1].tag,i%3===1?'path':'circle');}
    });
  }
});

test('raw work names and internal work keys keep the same chart color',()=>{
  assert.equal(run("workSeriesColor('Кран')"),run("workSeriesColor('work:Кран')"));
  assert.equal(run("workSeriesColor('Ремонт')"),run("workSeriesColor('work:Ремонт')"));
  run("state.settings.groups=[{id:'g-1',name:'Ремонтная группа',works:['Кран']}]");
  assert.equal(run("workSeriesColor('Ремонтная группа')"),run("workSeriesColor('group:g-1')"));
  // Переименование не меняет цвет группы, если её идентификатор остался прежним.
  run("state.settings.groups[0].name='Новое название'");
  assert.equal(run("workSeriesColor('Новое название')"),run("workSeriesColor('group:g-1')"));
  run("state.settings.groups=[]");
});

test('chart keeps lines across consecutive weeks and breaks across an absent week',()=>{
  const first=periods[0],second=periods[1];
  const late={type:'week',start:'2026-11-09',end:'2026-11-15'};
  const later={type:'week',start:'2026-11-16',end:'2026-11-22'};
  const seriesData=[100,150,200,250].map(amount=>new Map([['Кран',{amount}]]));
  const draw=(chosen,chosenData)=>{
    const root=new MockNode('div');
    run("state.chart='line';drawChart(chosen,new Set(['СМУ16']),'amount',root,{categories:['Кран'],data:chosenData,chart:'line'})",{
      chosen,chosenData,root
    });
    return {root,items:nodes(root)};
  };
  const adjacent=draw([first,second],seriesData.slice(0,2));
  assert.equal(adjacent.items.filter(node=>node.tag==='polyline').length,1);
  assert.equal(adjacent.items.filter(node=>node.tag==='circle').length,2);
  const separated=draw([first,late],seriesData.slice(0,2));
  assert.equal(separated.items.filter(node=>node.tag==='polyline').length,0);
  assert.equal(separated.items.filter(node=>node.tag==='circle').length,2);
  assert.ok(separated.items.some(node=>node.textContent?.includes('Пропуск')));
  assert.ok(separated.items.some(node=>node.textContent?.includes('Линии через пропуски не соединяются')));
  const doubleSegment=draw([first,second,late,later],seriesData);
  assert.equal(doubleSegment.items.filter(node=>node.tag==='polyline').length,2);
  assert.equal(doubleSegment.items.filter(node=>node.tag==='circle').length,4);
});

test('hidden zero reports break a line and only genuinely absent days get a missing-report warning',()=>{
  const day=n=>({type:'day',start:'2026-01-0'+n,end:'2026-01-0'+n});
  function render(last,hidden){
    const root=new MockNode('div'),chosen=[day(1),day(last)];
    const data=[10,20].map(amount=>new Map([['Кран',{amount}]]));
    run("drawChart(chosen,new Set(['СМУ16']),'amount',root,{categories:['Кран'],data,chart:'line',hiddenPeriods})",
      {chosen,data,root,hiddenPeriods:hidden.map(day)});
    const items=nodes(root);
    assert.equal(items.filter(node=>node.tag==='circle').length,2);
    assert.equal(items.filter(node=>node.tag==='polyline').length,0);
    return items.map(node=>node.textContent||'').join(' ');
  }
  const zero=render(3,[2]);
  assert.match(zero,/Скрыт ноль/);
  assert.doesNotMatch(zero,/Пропуск|нет отчётов за/i);
  const mixed=render(5,[2,4]);
  assert.match(mixed,/03\.01\.2026 — 03\.01\.2026/);
  assert.doesNotMatch(mixed,/нет отчётов за: 02/i);
});

test('missing monthly period is identified without replacing it with zero',()=>{
  const periodsWithGap=[
    {type:'month',start:'2026-12-01',end:'2026-12-31'},
    {type:'month',start:'2027-02-01',end:'2027-02-28'}
  ];
  const gaps=run('chartTimelineGaps(periodsWithGap)',{periodsWithGap});
  assert.equal(gaps.length,1);
  assert.equal(gaps[0].first,'2027-01-01');
  assert.equal(gaps[0].last,'2027-01-01');
});

test('chart axis uses zero and rounded ticks for nonnegative metrics, and retains real negatives',()=>{
  const positive=run('chartNiceScale([0,7.525,27.475])');
  assert.equal(positive.min,0);
  assert.equal(positive.max,30);
  assert.deepEqual(Array.from(positive.ticks),[0,10,20,30]);
  assert.deepEqual(Array.from(run('chartNiceScale([-3,27.475]).ticks')),[-10,0,10,20,30]);
  const fractional=run('chartNiceScale([0.02,0.067])');
  assert.equal(fractional.min,0);
  assert.equal(fractional.max,0.08);
  assert.deepEqual(Array.from(fractional.ticks),[0,.02,.04,.06,.08]);
  assert.equal(run("chartTickLabel(0.025,0.025)"),'0,025');
  assert.equal(run("chartTickLabel(20,10)"),'20');
  assert.equal(run('chartNiceScale([0,0]).max'),1);
});

test('two-period SVG axis never invents negative ticks for nonnegative values',()=>{
  const root=new MockNode('div');
  const input=[new Map([['Кран',{amount:7.525}]]),new Map([['Кран',{amount:27.475}]])];
  run("state.chart='line';drawChart(periods,new Set(['СМУ16']),'amount',root,{categories:['Кран'],data:input,chart:'line'})",{
    root,input,periods
  });
  const plot=nodes(root).find(node=>node.tag==='svg');
  assert.ok(plot);
  const ticks=nodes(plot).filter(node=>node.tag==='text'&&node.attributes['text-anchor']==='end');
  assert.deepEqual(ticks.map(node=>node.textContent),['0','10','20','30']);
  assert.equal(nodes(plot).filter(node=>node.tag==='polyline').length,1);
});

test('one period shows an accessible, descending horizontal ranking instead of an empty line',()=>{
  const root=new MockNode('div'),one=[periods[0]];
  const input=[new Map([['Шлифовка',{amount:7.525}],['Расточка',{amount:27.475}],['Сборка',{amount:0}]])];
  run("state.chart='line';drawChart(one,new Set(['СМУ16']),'amount',root,{categories:['Шлифовка','Расточка','Сборка'],data:input,chart:'line'})",{
    root,one,input
  });
  const all=nodes(root),rows=all.filter(node=>node.attributes.role==='listitem');
  assert.equal(all.filter(node=>node.tag==='svg').length,0);
  assert.equal(rows.length,3);
  assert.deepEqual(rows.map(row=>row.children[0].textContent),['Расточка','Шлифовка','Сборка']);
  assert.equal(rows[0].children[1].children[0].style['--rank-share'],'100%');
  assert.equal(rows[2].children[1].children[0].style['--rank-share'],'0%');
  assert.ok(all.some(node=>node.textContent?.includes('Для динамики выберите несколько периодов')));
  assert.match(rows[0].attributes['aria-label'],/Расточка.*Сумма: 27,48/);
});

test('ranking flags actual negative values and never turns incomplete reports into zero',()=>{
  const one=[periods[0]],root=new MockNode('div');
  const input=[new Map([['Плюс',{count:3}],['Минус',{count:-2}]])];
  run("drawChart(one,new Set(['СМУ16']),'count',root,{categories:['Минус','Плюс'],data:input,chart:'line'})",{
    one,root,input
  });
  const list=nodes(root);
  assert.ok(list.some(node=>node.textContent?.includes('модуль значения')));
  assert.ok(list.some(node=>node.attributes.role==='listitem'&&(node.attributes['aria-label']?.includes('−2')||node.attributes['aria-label']?.includes('-2'))));
  const missing=new MockNode('div');
  run("drawChart(one,new Set(['СМУ16']),'amount',missing,{categories:['Кран'],data:[null]})",{
    one,missing
  });
  assert.equal(nodes(missing).filter(node=>node.attributes.role==='listitem').length,0);
  assert.ok(nodes(missing).some(node=>node.textContent?.includes('Отсутствующие данные не считаются нулём')));
});

test('one date exposes every coincident department and metric with separate focusable markers',()=>{
  const root=new MockNode('div'),one=[periods[0]],oneData=[data[0]];
  run("state.chart='line';drawDepartmentMultiChart(one,organizations,metrics,oneData,root)",{root,one,oneData,organizations,metrics});
  const marks=nodes(root).filter(n=>n.dataset.chartTooltip);assert.equal(marks.length,6);
  assert.deepEqual(marks.map(n=>n.tag),['circle','polygon','polygon','circle','polygon','polygon']);
  assert.equal(new Set(marks.map(n=>n.attributes.cx||n.attributes.points.split(',')[0])).size,6);
  assert.ok(marks.every(n=>n.attributes.tabindex==='0'));
  run("state.chart='bar';drawDepartmentMultiChart(one,organizations,metrics,oneData,root)",{
    root,one,oneData,organizations,metrics
  });
  assert.ok(nodes(root).some(node=>node.tag==='svg'),'Столбцы за один период остаются доступны');
});

test('overview differences use directional arrows without redundant growth labels',()=>{
  const up=run("overviewDifference(105,100,'amount')"),down=run("overviewDifference(95,100,'amount')");
  assert.match(up,/^▲ \+5,00 \(\+5%\)$/);
  assert.match(down,/^▼ -5,00 \(-5%\)$/);
  assert.equal(run("overviewDifference(100,100,'amount')"),'Без изменений');
  assert.equal(run("overviewDifference(null,100,'amount')"),'Нет сопоставимой базы');
  assert.match(run("overviewDifference(10,0,'count')"),/процент не рассчитан/);
});

test('numeric movement colors distinguish increase, decrease and no change without assigning quality',()=>{
  assert.equal(run('numericChangeClass(20)'),'numeric-rise');
  assert.equal(run('numericChangeClass(-5)'),'numeric-fall');
  assert.equal(run('numericChangeClass(0)'),'');
  assert.equal(run('numericChangeClass(null)'),'');
  assert.equal(run('numericChangeClass(NaN)'),'');
  assert.equal(run('overviewTrendClass(120,100)'),'numeric-rise');
  assert.equal(run('overviewTrendClass(80,100)'),'numeric-fall');
  assert.equal(run('overviewTrendClass(100,100)'),'');
  assert.equal(run('overviewTrendClass(null,100)'),'');
});

test('unusual high and low levels are distinct, neither marked as positive or negative quality',()=>{
  assert.equal(run("usualStatusClass('high')"),'numeric-rise');
  assert.equal(run("usualStatusClass('low')"),'numeric-fall');
  assert.equal(run("usualStatusClass('normal')"),'');
  assert.equal(run("usualStatusClass('insufficient')"),'muted');
});

test('both themes provide directional colors and good/bad colors remain semantically separate',()=>{
  assert.match(html,/\.numeric-rise\{color:var\(--change-rise\)/);
  assert.match(html,/\.numeric-fall\{color:var\(--change-fall\)/);
  assert.match(html,/:root\[data-theme="dark"\]\{--change-rise:[^}]+--change-fall:/);
  assert.match(html,/\.quality-good\{color:var\(--positive\)!important/);
  assert.match(html,/\.quality-bad\{color:var\(--negative\)!important/);
  assert.match(html,/qualitySummary\.replaceChildren\(/);
  assert.match(html,/\.calendar-complete small\{color:var\(--positive\)/);
  assert.match(html,/\.calendar-overlap small,\.calendar-partial small\{color:var\(--negative\)/);
});

test('comparison KPI cards display blue and purple numeric directions',()=>{
  const root=new MockNode('div');
  context.document.getElementById=id=>id==='kpis'?root:null;
  const before={complete:true,periods:[periods[0]],total:{count:2,amount:100}};
  const after={complete:true,periods:[periods[1]],total:{count:5,amount:70}};
  run('renderKpis(after,before,new Set(organizations),["count","amount"])',{before,after,organizations});
  assert.equal(root.children.length,4);
  assert.equal(root.children[1].children[1].className,'numeric-rise');
  assert.equal(root.children[3].children[1].className,'numeric-fall');
  context.document.getElementById=undefined;
});


test('visible work colors are deterministic and distinct even for a pair with the same preferred color',()=>{
 const pair=['Ремонт','Покраска'];assert.equal(run('workSeriesColor(pair[0])===workSeriesColor(pair[1])',{pair}),true);
 const assigned=names=>Array.from(run('pair.map(visibleWorkColors(names))',{names,pair}));
 assert.equal(new Set(assigned(pair)).size,2);assert.deepEqual(assigned(pair),assigned([...pair].reverse()));
});
test('ranking includes actual day and multi-month endpoints and metric',()=>{
 for(const [end,expected] of [['2025-01-01','01.01.2025'],['2025-01-03','01.01.2025 — 03.01.2025'],['2025-03-31','01.01.2025 — 31.03.2025']]){
  const one=[{type:'month',start:'2025-01-01',end}],root=new MockNode('div'),input=[new Map([['A',{amount:1}]])];
  run("drawChart(one,new Set(['A']),'amount',root,{categories:['A'],data:input,chart:'line'})",{one,root,input});
  assert.ok(nodes(root).some(n=>n.textContent?.includes('Рейтинг за '+expected+' (Сумма).')));
 }
});

test('all coincident works have one accessible tooltip at their true value',()=>{
  for(const count of [2,8]){
    const names=Array.from({length:count},(_,i)=>'Работа '+i),root=new MockNode('div');
    const values=periods.map(()=>new Map(names.map(name=>[name,{amount:2.5}])));
    const labelCalls=[];
    run("drawChart(periods,new Set(['A']),'amount',root,{categories:names,data:values,chart:'line',label:name=>{labelCalls.push(name);return name;}})",{periods,root,names,values,labelCalls});
    const marks=nodes(root).filter(n=>n.dataset.chartTooltip);
    assert.equal(marks.length,count*periods.length);
    assert.equal(labelCalls.length,count*(periods.length+1));
    for(const mark of marks){
      assert.ok(mark.dataset.chartTooltip.startsWith(names.join(', ')+' · '),mark.dataset.chartTooltip);
      assert.equal(mark.attributes['aria-label'],mark.dataset.chartTooltip);
      assert.match(mark.dataset.chartTooltip,/2,50/);
    }
  }
});

test('coincident chart labels include observed zero and absent work but exclude unknown values',()=>{
  const names=['Без строки','Ноль','Неизвестно','Работа'],root=new MockNode('div');
  const values=[new Map([['Ноль',{amount:0}],['Неизвестно',{amount:null}],['Работа',{amount:15}]]),null];
  run("drawChart(periods,new Set(['A']),'amount',root,{categories:names,data:values,chart:'line'})",{periods,root,names,values});
  const tooltips=nodes(root).filter(n=>n.tag==='circle').map(n=>n.dataset.chartTooltip);
  assert.equal(tooltips.length,3);
  assert.equal(tooltips[0],tooltips[1]);
  assert.match(tooltips[0],/^Без строки, Ноль · /);
  assert.match(tooltips[2],/^Работа · /);
});

test('department symbols distinguish colliding catalog positions and identify overflow in the plot and legend',()=>{
  const configured=Array.from({length:9},(_,i)=>'Отдел '+(i+1));
  const old=run('state.settings.orgNames');run('state.settings.orgNames=configured',{configured});
  try{
    for(const mode of ['line','bar']){
      for(const orgs of [[configured[0],configured[8]],configured]){
        const root=new MockNode('div'),values=periods.map(()=>new Map(orgs.map(name=>[name,{amount:3}])));
        run("state.chart=mode;drawDepartmentMultiChart(periods,orgs,['amount'],values,root)",{root,mode,periods,orgs,values});
        const marks=nodes(root).filter(n=>n.dataset.chartTooltip),tags=nodes(root).filter(n=>n.attributes.role==='listitem');
        const colors=tags.map(n=>{const mark=n.children[0].children[0];return mark.attributes.stroke;});
        assert.equal(new Set(colors).size,Math.min(8,orgs.length));
        for(let i=0;i<orgs.length;i++)assert.equal(marks[i*2].attributes.fill,colors[i]);
        if(orgs.length>8){
          const chart=nodes(root).find(n=>n.attributes.role==='img');
          assert.ok(nodes(chart).some(n=>n.tag==='text'&&n.textContent==='9'));
          assert.ok(nodes(tags[8]).some(n=>n.tag==='text'&&n.textContent==='9'));
        }
      }
    }
  }finally{run('state.settings.orgNames=old',{old});}
});

test('paged department charts keep the ninth department number on its marks and in the legend',()=>{
 const orgs=Array.from({length:9},(_,i)=>'Отдел '+(i+1));
 const values=periods.map(()=>new Map(orgs.map(org=>[org,{amount:3}])));
 for(const mode of ['line','bar']){
  const root=new MockNode('div');
  run("drawChart(periods,new Set(orgs),'amount',root,{chart:mode,seriesType:'organizations',seriesPage:1,categories:orgs,data:values})",{periods,root,mode,orgs,values});
  const chart=nodes(root).find(n=>n.attributes.role==='img'),legend=nodes(root).find(n=>n.className==='chart-legend');
  assert.ok(nodes(chart).some(n=>n.tag==='text'&&n.textContent==='9'));
  assert.equal(legend.children[0].textContent,'9 · Отдел 9');
 }
});

test('one-period ranking separately explains unavailable, zero and mixed values',()=>{
 const names=['A','B'];
 for(const [amounts,expected,forbidden] of [
  [[null,null],/нет доступных значений/i,/нулевые строки/i],
  [[0,0],/нулевые строки/i,/недоступны/i],
  [[0,null],/недоступны/i,null]
 ]){
  const root=new MockNode('div'),values=[new Map(names.map((name,i)=>[name,{amount:amounts[i]}]))];
  run("drawChart([periods[0]],new Set(names),'amount',root,{categories:names,data:values,chart:'line',hideZeroRankingRows:true})",{root,names,values,periods});
  const text=nodes(root).map(n=>n.textContent||'').join(' ');
  assert.match(text,expected);if(forbidden)assert.doesNotMatch(text,forbidden);
  if(amounts.includes(0))assert.match(text,/нулевые строки/i);
 }
});

test('average charts describe nonpositive quantities separately from missing reports',()=>{
 const root=new MockNode('div'),dates=periods.slice(0,2);
 const days=[new Map([['А',{count:-2,amount:-30,average:null}]]),new Map([['А',{count:null,amount:null,average:null}]])];
 const display=()=>nodes(root).map(n=>n.textContent||'').join(' ');
 run("drawChart(dates,new Set(['А']),'average',root,{chart:'line',categories:['А'],data:days,pointNotice:i=>i===1?'Нет полного отчёта: А.':''})",{root,days,dates});
 assert.match(display(),/отрицательное количество/);assert.match(display(),/Нет полного отчёта: А/);
 const zero=new Map([['А',{count:0,amount:30,average:null}]]);
 run("drawChart(dates.slice(0,1),new Set(['А']),'average',root,{chart:'bar',categories:['А'],data:[zero]})",{zero});
 assert.match(display(),/количество равно нулю/);assert.doesNotMatch(display(),/отчёт.*непол|пропуск/i);
});
