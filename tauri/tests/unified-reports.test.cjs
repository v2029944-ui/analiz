'use strict';
const reportCalendar=require('../../tests/fixtures/report-calendar.js');
function calendarPoint(count,amount=count){
 const totals={count,amount,average:count>0?amount/count:null};
 return {available_reports:1,complete:true,missing:0,total:totals,available_total:totals};
}
const test=require('node:test'),assert=require('node:assert/strict');
const mount=require('./reports-fixture.cjs');
const sourceRadios=group=>group.children.map(label=>label.children[0]);
const selectedPart=group=>sourceRadios(group).find(input=>input.checked)?.value||'';
const partNames=group=>group.children.map(label=>label.children[1].textContent);
async function choosePart(group,id){
 const inputs=sourceRadios(group),input=inputs.find(node=>node.value===id);
 assert.equal(input.type,'radio');
 assert.equal(input.disabled,false);
 for(const radio of inputs)radio.checked=radio===input;
 await input.fire('change');
}
const text=e=>[e.textContent||'',...e.children.map(x=>typeof x==='object'?text(x):'')].join(' ');
const flush=()=>new Promise(r=>setImmediate(r));
async function answerReportDeletion(ui,label,content){
 await flush();
 const dialog=ui.nodes.reportDeletionDialog;
 assert.equal(dialog?.open,true);
 if(content)assert.match(text(dialog),content);
 const action=dialog.querySelectorAll('button').find(node=>node.textContent===label);
 assert.ok(action,label);
 await action.click();
}
test('shared import confirmation states every omitted row and keeps cancellation read-only',async()=>{
 const preview=async()=>({reviewToken:'a'.repeat(64),reportCount:1,rowCount:3,conflicts:{new_reports:1},
  quality:{issues:5,invalid:1,skipped:0,omitted_rows:1,relevant_source_issues:0,mismatch_reports:1},
  sampleReportIssues:[{sheet:'Выполнение',count_cell:'B6',reason:'Некорректное число'}]});
 const ui=mount({chooseWideXlsx:async()=>'/tmp/partial.xlsx',nativeLegacyImportPreview:preview,
  nativeLegacyImportApply:async()=>assert.fail('cancel must not apply')});
 ui.window.sharedWorkspace={state:{mode:'shared',available:true,pending:false,workspace_token:'fixture'}};
 await ui.nodes.excelFile.click();ui.nodes.importFormat.value='legacy';await ui.nodes.importFormat.fire('change');
 await ui.nodes.inspectFile.click();
 assert.match(text(ui.nodes.importPreview),/Выполнение.*B6/);
 let prompt;ui.window.confirm=message=>{prompt=message;return false;};
 await ui.nodes.saveImport.click();
 assert.match(prompt,/в общую базу с замечаниями к Excel/);
 assert.match(prompt,/Замечаний в отчётах: 5\nПропущено строк работ: 1/);
 assert.match(prompt,/Отчётов с расхождениями: 1/);
 assert.match(prompt,/Принято строк работ: 3/);
 assert.match(ui.nodes.unifiedImportStatus.textContent,/отменено/);
});
test('both Excel previews show workbook cells independently of imported rows', async () => {
 for (const format of ['legacy', 'daily-wide']) {
  const preview = async () => ({
   reviewToken: 'a'.repeat(64), reportCount: 1, rowCount: 2, processedCellCount: 12345
  });
  const ui = mount({
   chooseWideXlsx: async () => '/tmp/cells.xlsx',
   nativeLegacyImportPreview: preview, nativeWideImportPreview: preview
  });
  await ui.nodes.excelFile.click();
  ui.nodes.importFormat.value = format;
  await ui.nodes.importFormat.fire('change');
  await ui.nodes.inspectFile.click();
  const cards = ui.nodes.importPreview.querySelectorAll('*').filter(el => el.className === 'kpi');
  const values = Object.fromEntries(cards.map(el => [el.children[1].textContent, el.children[0].textContent]));
  assert.equal(values['Строк работ'], '2', format);
  assert.equal(values['Обработано ячеек в книге'], (12345).toLocaleString('ru-RU'), format);
 }
});
test('a diagnostic personal week or month uses manual preview without enabling report or folder writes',async()=>{
 for(const [kind,format,start,end,reportCount,conflicts] of [
  ['week','legacy','2024-01-08','2024-01-14',1,{new_reports:0,replacements:1,cross_type_overlaps:0}],
  ['month','daily-wide','2024-02-01','2024-02-29',1,{new_reports:0,replacements:1,cross_type_overlaps:0}],
  ['week','legacy','2024-01-08','2024-01-14',3,{new_reports:2,replacements:1,cross_type_overlaps:0}]
 ]){
  const calls=[];
  const preview=layout=>async(_source,options)=>{
   calls.push(layout);
   assert.equal(options.kind,kind);
   assert.equal(options.start,start);
   return {reviewToken:'a'.repeat(64),reportCount,rowCount:reportCount,conflicts,periodReplacementBlocked:true,
    sampleReports:[{kind,start,end,rows:1,issues:1}],sampleReportIssues:[{reason:'Замечание из XLSX'}]};
  };
  const unexpected=()=>assert.fail('Preview dispatched an unrelated action');
  const ui=mount({chooseWideXlsx:async()=>'/tmp/period.xlsx',nativeLegacyImportPreview:preview('legacy'),
   nativeWideImportPreview:preview('daily-wide'),nativeLegacyImportApply:unexpected,
   nativeWideImportApply:unexpected,nativeSetRuleChecked:unexpected,nativePartsImportSources:unexpected});
  ui.window.sharedWorkspace={state:{mode:'personal',available:true,pending:false,workspace_token:'fixture',
   diagnostic_personal_excel:true}};
  ui.window.confirm=unexpected;
  ui.nodes.importType.value=kind;
  await ui.nodes.excelFile.click();
  ui.nodes.importFormat.value=format;
  await ui.nodes.importFormat.fire('change');
  ui.nodes.importWeek.value=start;
  ui.nodes.importMonth.value=start.slice(0,7);
  await ui.nodes.inspectFile.click();
  assert.deepEqual(calls,[format]);
  assert.ok(text(ui.nodes.importPreview).includes(end.split('-').reverse().join('.')));
  assert.match(text(ui.nodes.importPreview),/Замечание из XLSX/);
  assert.match(ui.nodes.unifiedImportStatus.textContent,/Отчёты не изменены/);
  assert.match(ui.nodes.unifiedImportStatus.textContent,/неизвестный или неподходящий источник/);
  assert.equal(ui.nodes.saveImport.textContent,'Только предпросмотр');
  assert.equal(ui.nodes.saveImport.disabled,true);
  assert.equal(ui.nodes.replaceExisting.parentElement.hidden,true);
  assert.equal(ui.nodes.saveDailyFolderRule.hidden,true);
  assert.equal(ui.nodes.saveDailyFolderRule.disabled,true);
  for(const id of ['saveImport','saveDailyFolderRule']){
   await ui.nodes[id].events.click[0]();
  }
 }
});
test('a validated personal period requires confirmation and uses cancellable manual Apply',async()=>{
 for(const [kind,format,start,reportCount,crossType,replacements] of [
  ['week','legacy','2024-03-04',1,1,0],['month','daily-wide','2024-04-01',1,1,0],
  ['week','legacy','2024-03-04',3,1,1],['month','legacy','2024-04-01',3,0,0]
 ]){
  const calls=[];
  const preview=async(_source,options)=>{
   assert.equal(options.kind,kind);
   return {reviewToken:'a'.repeat(64),reportCount,rowCount:reportCount,
    conflicts:{new_reports:reportCount-replacements,replacements,cross_type_overlaps:crossType},quality:{issues:1},sampleReports:[]};
  };
  const apply=async(_source,options,token,flags,_onProgress,signal)=>{
   calls.push([options.kind,token,flags,signal]);
   return {reports:reportCount,rows:reportCount,revision:2};
  };
  const ui=mount({chooseWideXlsx:async()=>'/tmp/new-period.xlsx',nativeLegacyImportPreview:preview,
   nativeWideImportPreview:preview,nativeLegacyImportApply:apply,nativeWideImportApply:apply});
  ui.window.sharedWorkspace={state:{mode:'personal',available:true,pending:false,workspace_token:'fixture',
   personal_excel:true}};
  ui.nodes.importType.value=kind;
  await ui.nodes.excelFile.click();
  ui.nodes.importFormat.value=format;
  await ui.nodes.importFormat.fire('change');
  ui.nodes.importWeek.value=start;
  ui.nodes.importMonth.value=start.slice(0,7);
  await ui.nodes.inspectFile.click();
  assert.equal(ui.nodes.saveImport.disabled,false);
  const prompts=[];
  ui.window.confirm=prompt=>{prompts.push(prompt);return false;};
  if(replacements){
   await ui.nodes.saveImport.click();
   assert.match(ui.nodes.unifiedImportStatus.textContent,/Подтвердите найденные замены/);
   ui.nodes.replaceExisting.checked=true;
  }
  if(crossType){
   await ui.nodes.saveImport.click();
   assert.match(ui.nodes.unifiedImportStatus.textContent,/Подтвердите сохранение отчётов обоих типов/);
   ui.nodes.personalPeriodKeepBoth.checked=true;
  }
  assert.equal(prompts.length,0);
  await ui.nodes.saveImport.click();
  assert.equal(calls.length,0);
  assert.match(prompts[0],new RegExp('сохранить '+reportCount+' '));
  assert.match(prompts[0],/с замечаниями к Excel/);
  ui.window.confirm=()=>true;
  await ui.nodes.saveImport.click();
  assert.equal(calls.length,1);
  const [actualKind,token,flags,signal]=calls[0];
  assert.equal(actualKind,kind);
  assert.equal(token,'a'.repeat(64));
  assert.deepEqual({...flags},{replaceExact:replacements>0,acceptCrossType:crossType>0,acceptQuality:true});
  assert.equal(signal.aborted,false);
 }
});
test('wide import selects multiple named sheets and keeps legacy component identifiers',async()=>{
 const previews=[];const ui=mount({chooseWideXlsx:async()=>'/tmp/quarters.xlsx',nativeImportSheets:async()=>[
  {name:'Первый квартал',component:'xl/worksheets/sheet1.xml'},
  {name:'Второй; квартал',component:'xl/custom/sheet2.xml'}
 ],nativeWideImportPreview:async(_source,options)=>{previews.push(options);return {reviewToken:'a'.repeat(64),reportCount:182,rowCount:10,conflicts:{},quality:{},sampleReports:[]};}});
 await ui.nodes.excelFile.click();
 assert.equal(ui.nodes.sheetSelect.children[1].textContent,'Второй; квартал');
 assert.equal(ui.nodes.sheetSelect.children[1].value,'xl/custom/sheet2.xml');
 ui.nodes.importFormat.value='daily-wide';await ui.nodes.importFormat.fire('change');
 for(const i of [0,1]){ui.nodes['unifiedWideSheet'+i].checked=true;await ui.nodes['unifiedWideSheet'+i].fire('change');}
 const summary=ui.nodes.unifiedWideSheets;
 assert.equal(summary.tag,'textarea');
 assert.equal(summary.className,'wide-sheet-summary');
 assert.equal(summary.readOnly,true);
 assert.equal(summary.hidden,false);
 assert.equal(summary.value,'Первый квартал; Второй; квартал');
 await ui.nodes.inspectFile.click();
 assert.deepEqual(Array.from(previews[0].sheets),['Первый квартал','Второй; квартал']);
 assert.equal(ui.nodes.saveImport.disabled,false);
 ui.nodes.unifiedWideSheet1.checked=false;await ui.nodes.unifiedWideSheet1.fire('change');
 assert.equal(ui.nodes.saveImport.disabled,true);
});
test('undated quarter requires a confirmed year and invalidates review when changed',async()=>{
 const previews=[];const ui=mount({chooseWideXlsx:async()=>'/tmp/quarters.xlsx',nativeWideImportPreview:async(_source,options)=>{previews.push(options);return {reviewToken:'a'.repeat(64),reportCount:91,rowCount:10,conflicts:{},quality:{},sampleReports:[]};}});
 await ui.nodes.excelFile.click();ui.nodes.importFormat.value='daily-wide';await ui.nodes.importFormat.fire('change');
 ui.nodes.unifiedWidePeriod0.value='q2';await ui.nodes.unifiedWidePeriod0.fire('change');
 await ui.nodes.inspectFile.click();assert.equal(previews.length,0);assert.match(ui.nodes.unifiedImportStatus.textContent,/год/);
 ui.nodes.dailyYear.value='2024';await ui.nodes.inspectFile.click();
 assert.deepEqual(JSON.parse(JSON.stringify(previews[0].sequential_periods)),{'Дни':{year:2024,quarter:2}});
 assert.equal(ui.nodes.saveImport.disabled,false);assert.equal(ui.nodes.saveDailyFolderRule.hidden,true);
 ui.nodes.unifiedWidePeriod0.value='q3';await ui.nodes.unifiedWidePeriod0.fire('change');assert.equal(ui.nodes.saveImport.disabled,true);
});
test('empty explicit sheet selection cannot silently become automatic import',async()=>{
 let reads=0;const ui=mount({chooseWideXlsx:async()=>'/tmp/quarters.xlsx',nativeWideImportPreview:async()=>{reads++;}});
 await ui.nodes.excelFile.click();ui.nodes.importFormat.value='daily-wide';await ui.nodes.importFormat.fire('change');
 ui.nodes.unifiedWideSheetMode.value='selected';await ui.nodes.unifiedWideSheetMode.fire('change');
 await ui.nodes.inspectFile.click();assert.equal(reads,0);assert.match(ui.nodes.unifiedImportStatus.textContent,/лист/);
});
test('twelve canonical calendar months, leap days, close day/month restores focus',async()=>{
 const ui=mount();await ui.refresh();assert.equal(ui.nodes.reportCalendar.children.length,12);const feb=ui.nodes.reportCalendar.children[1];await feb.click();const buttons=ui.nodes.calendarDetails.querySelectorAll('button');assert.equal(buttons.length,30);const day=buttons.at(-1);await day.click();await flush();let all=ui.nodes.calendarDetails.querySelectorAll('button');const closeDay=all.find(b=>b.textContent==='Закрыть подробности дня');assert.equal(day.attrs['aria-expanded'],'true');assert.equal(day.attrs['aria-controls'],'calendarDayDetails');assert.equal(closeDay.parentElement.children[0].focused,true);assert.match(closeDay.parentElement.children[0].textContent,/^29\.02\.\d{4}$/);assert.ok(day.attrs['aria-label'].startsWith(closeDay.parentElement.children[0].textContent+':'));await closeDay.click();assert.equal(day.attrs['aria-expanded'],'false');assert.equal(day.focused,true);await buttons[0].click();assert.equal(feb.focused,true);assert.equal(ui.nodes.calendarDetails.children.length,0);
});
test('day details distinguish known amounts from the complete source total',async()=>{
 const ui=mount({
  nativeReportYear:async({year})=>reportCalendar(year,{
   months:{'01':{status:'warn',loaded:1,reports:1,warnings:5,sources:['day'],warned:true}},
   days:{'01-05':{status:'warn',warned:true,point:{available_reports:4,complete:true,missing:0,
    total:{count:4,amount:null,average:null},available_total:{count:4,amount:355.5,average:118.5},
    amount_missing_rows:true,quantity_missing_rows:false}}}
  })
 });
 await ui.window.unifiedReports.openView('calendar');
 await ui.nodes.reportCalendar.children[0].click();
 const day=ui.nodes.calendarDetails.querySelectorAll('button').find(n=>n.attrs['aria-label']?.startsWith('05.01.'));
 assert.match(text(day),/Изв. сум.: 355.5/);
 await day.click();
 assert.match(text(ui.nodes.calendarDetails),/Количество: 4 · Известная сумма: 355.5/);
});

test('daily calendar keeps absent reports, unusable reports and confirmed zero totals distinct',async()=>{
 const ui=mount({
  nativeReportYear:async({year})=>reportCalendar(year,{
   months:{'01':{status:'error',reports:5,loaded:4,warnings:1,sources:['day','week']}},
   days:{
    '01-03':{status:'error'},
    '01-04':{status:'complete',zero:true,point:calendarPoint(0)},
    '01-05':{status:'warn',point:{...calendarPoint(2),complete:false,missing:3}},
    '01-06':{status:'complete',point:calendarPoint(5)}
   }
  })
 });
 await ui.window.unifiedReports.openView('calendar');
 await ui.nodes.reportCalendar.children[0].click();
 const root=ui.nodes.calendarDetails;
 const dayButtons=root.querySelectorAll('button').slice(1,7);
 assert.deepEqual(dayButtons.map(b=>b.className),[
  'calendar-day calendar-missing','calendar-day calendar-missing','calendar-day calendar-error',
  'calendar-day calendar-complete','calendar-day calendar-warn','calendar-day calendar-complete'
 ]);
 assert.match(dayButtons[1].attrs['aria-label'],/Нет дневного отчёта/);
 assert.match(dayButtons[2].attrs['aria-label'],/Ошибка/);
 assert.match(dayButtons[3].attrs['aria-label'],/Нулевые итоги/);
 assert.equal(dayButtons[3].children[1].textContent,'Ноль');
 const legend=root.querySelectorAll('*').find(el=>el.attrs['aria-label']==='Обозначения дней календаря');
 assert.ok(legend);
 assert.match(text(legend),/Нет дневного отчёта.*Ошибка.*нулевые итоги/i);
 await dayButtons[2].click();
 assert.match(text(root),/Дневной отчёт сохранён\. Пригодных данных нет/);
 await dayButtons[3].click();
 assert.match(text(root),/Количество: 0 · Сумма: 0/);
});
test('calendar shows source discrepancies as warnings and opens the day with its organizations',async()=>{
 const orgReads=[];
 const ui=mount({
  nativeReportYear:async({year})=>{
   const point={available_reports:2,complete:false,missing:2,available_total:{count:8,amount:16,average:2}};
   const month={point,reports:1,loaded:1,warned:true,sources:['day']};
   return reportCalendar(year,{
    months:{'01':{...month,status:'warn'},'02':{...month,status:'error',reports:2,warnings:1}},
    days:{'01-05':{status:'warn',warned:true,point},'02-05':{status:'error',warned:true,point}}
   });
  },
  managementReportWindow:async(_rev,filter)=>({total_rows:1,rows:[{id:'jan',report_type:'day',start:filter.from,end:filter.to,source_name:'source.xlsx',rows:2,amount:16,saved_amount:20,warnings:0,organizations:2,shared_source_artifact:false}]}),
  managementReportOrgWindow:async(...args)=>{orgReads.push(args);return {rows:[[0,'ЦЕНТР'],[1,'АВТО']],total_rows:2};}
 });
 await ui.window.unifiedReports.openView('calendar');
 const [jan,feb,mar]=ui.nodes.reportCalendar.children;
 assert.match(jan.className,/calendar-warn/);
 assert.match(feb.className,/calendar-error/);
 assert.match(mar.className,/calendar-missing/);
 await jan.click();
 const calendar=ui.nodes.calendarDetails;
 assert.equal(orgReads.length,0);
 const day=calendar.querySelectorAll('button').find(item=>item.attrs['aria-label']?.startsWith('05.01.'));
 assert.match(day.className,/calendar-warn/);
 await day.click();await flush();
 const detail=calendar.querySelectorAll('*').find(item=>item.className==='calendar-day-details');
 assert.match(text(detail),/Количество: 8 · Сумма: 16.*Источники.*Подразделения.*ЦЕНТР.*АВТО/);
 assert.ok(detail.querySelectorAll('*').some(item=>item.tag==='h6'&&item.textContent==='Подразделения'));
 assert.ok(detail.querySelectorAll('*').every(item=>item.tag!=='summary'));
 assert.ok(detail.querySelectorAll('*').every(item=>!item.scrollWindow));
 assert.deepEqual(orgReads,[[1,'jan',0,50]]);
 await feb.click();
 const invalid=calendar.querySelectorAll('button').find(item=>item.attrs['aria-label']?.startsWith('05.02.'));
 assert.match(invalid.className,/calendar-error/);
});
test('F-32 calendar distinguishes combined, source, and unavailable quality',async()=>{
 const reads=[];
 const ui=mount({
  nativeReportYear:async({revision,year,data,organizations})=>{
   reads.push([revision,year,data.source_id,organizations.join()]);
   if(data.source_id==='b')return reportCalendar(year);
   const zero={point:calendarPoint(0),status:'complete',loaded:1,reports:1,sources:['day']};
   const warned={point:calendarPoint(5),status:'warn',warned:true,loaded:1,reports:1,sources:['day']};
   const unknown={status:'warn',unknown_quality:true,reports:1,sources:['day']};
   const shared={'03':zero,'06':unknown};
   const values={'03-11':{point:calendarPoint(0),status:'complete',zero:true}};
   return data.source_id==='a'?reportCalendar(year,{
    known_quality:true,annual:calendarPoint(0),months:{...shared,'07':warned},
    days:{...values,'06-05':{...unknown,point:calendarPoint(5)},'07-05':warned}
   }):reportCalendar(year,{
    annual:calendarPoint(5),
    months:{...shared,'01':warned,'02':{status:'error',reports:1},'04':{status:'warn',reports:1}},
    days:{...values,'01-05':warned,'02-05':{status:'error',outside_selection:true},'04-05':{status:'warn',outside_selection:true}}
   });
  }
 });
 const {window,nodes}=ui;
 window.sharedWorkspace={state:{daily_source_filters:true,workspace_token:'test'}};
 const select=id=>window.unifiedReports.refreshCalendarScope({
  revision:1,workspaceToken:'test',data:{source_id:id},dataLabel:id||'Общий итог',organizations:['A']
 });
 select(null);
 await window.unifiedReports.openView('calendar');
 const year=Number(nodes.reportCalendar.children[0].dataset.month.slice(0,4));
 assert.deepEqual(reads,[[1,year,null,'A']]);
 const [jan,feb,mar,apr,may]=nodes.reportCalendar.children;
 assert.match(jan.className,/calendar-warn/);
 assert.match(text(jan),/Есть замечания по базе/);
 assert.match(feb.className,/calendar-error/);
 assert.match(text(feb),/Дней с отчётами: 0.*Ошибки в дневных отчётах по базе/);
 assert.match(mar.className,/calendar-complete/);
 assert.match(text(apr),/Нет данных по выбранным подразделениям/);
 assert.match(may.className,/calendar-missing/);
 assert.match(text(nodes.reportCalendar.children[5]),/Качество не подтверждено/);
 assert.doesNotMatch(text(may),/Замечания|Ошибки/);
 assert.match(text(nodes.calendarRange.parentElement),/Дневные итоги: 5.*Качество — по всем подразделениям базы/);
 await feb.click();
 const bad=nodes.calendarDetails.querySelectorAll('button').find(b=>b.attrs['aria-label']?.startsWith('05.02.'));
 assert.match(bad.attrs['aria-label'],/Ошибка в дневных данных по базе/);
 await bad.click();
 assert.match(text(nodes.calendarDetails),/Дневной отчёт сохранён по базе.*Пригодных данных по выбранным подразделениям нет/);
 await apr.click();
 const outside=nodes.calendarDetails.querySelectorAll('button').find(b=>b.attrs['aria-label']?.startsWith('05.04.'));
 assert.match(outside.attrs['aria-label'],/Нет данных по выбранным подразделениям/);
 assert.doesNotMatch(outside.className,/calendar-error/);
 select('a');await flush();
 const [aj,af,am]=nodes.reportCalendar.children;
 assert.match(aj.className,/calendar-missing/);
 assert.match(af.className,/calendar-missing/);
 assert.match(text(nodes.calendarRange.parentElement),/Дневные итоги: 0.*Качество — по выбранному источнику/);
 await am.click();
 const zero=nodes.calendarDetails.querySelectorAll('button').find(b=>b.attrs['aria-label']?.startsWith('11.03.'));
 assert.match(zero.attrs['aria-label'],/Нулевые итоги/);
 const june=nodes.reportCalendar.children[5],july=nodes.reportCalendar.children[6];
 assert.match(text(june),/Качество не подтверждено/);
 assert.match(text(july),/Есть замечания по источнику/);
 assert.doesNotMatch(text(july),/по базе/);
 await july.click();
 const warned=nodes.calendarDetails.querySelectorAll('button').find(b=>b.attrs['aria-label']?.startsWith('05.07.'));
 assert.match(warned.attrs['aria-label'],/Есть замечания по источнику/);
 select('b');await flush();
 assert.ok(nodes.reportCalendar.children.every(m=>m.className.includes('calendar-missing')));
 assert.match(text(nodes.calendarRange.parentElement),/Нет дневных отчётов.*Качество по источнику недоступно/);
 assert.deepEqual(reads,[[1,year,null,'A'],[1,year,'a','A'],[1,year,'b','A']]);
});
test('a late combined quality response cannot replace the selected source calendar',async()=>{
 let finish,firstSignal;
 const ui=mount({
  nativeReportYear:({year,data},signal)=>{
   if(data.source_id)return Promise.resolve(reportCalendar(year));
   firstSignal=signal;
   return new Promise(resolve=>{
    finish=()=>resolve(reportCalendar(year,{months:{'01':{status:'warn',warned:true,reports:1}}}));
   });
  }
 });
 const {window,nodes}=ui;
 window.sharedWorkspace={state:{daily_source_filters:true,workspace_token:'test'}};
 const scope={revision:1,workspaceToken:'test',data:{source_id:null},dataLabel:'Общий итог',organizations:['A']};
 window.unifiedReports.refreshCalendarScope(scope);
 const old=window.unifiedReports.openView('calendar');
 await flush();
 assert.equal(typeof finish,'function');
 assert.equal(nodes.reportCalendar.attrs['aria-busy'],'true');
 window.unifiedReports.refreshCalendarScope({...scope,data:{source_id:'b'},dataLabel:'Источник Б'});
 await flush();
 assert.equal(firstSignal.aborted,true);
 const cards=nodes.reportCalendar.children.slice();
 assert.equal(cards.length,12);
 assert.equal(nodes.reportCalendar.attrs['aria-busy'],'false');
 finish();await old;
 assert.deepEqual(nodes.reportCalendar.children,cards);
 assert.match(text(nodes.calendarRange.parentElement),/Данные: Источник Б/);
 assert.doesNotMatch(text(nodes.reportCalendar),/замечания по базе/i);
});
test('old deferred calendar replies cannot replace a newer snapshot',async()=>{
 let resolve;
 const ui=mount({nativeReportYear:({revision,year})=>revision===1?
  new Promise(r=>resolve=()=>r(reportCalendar(year,{months:{'02':{status:'warn',warnings:999}}}))):
  Promise.resolve(reportCalendar(year))});
 const pending=ui.refresh();await flush();ui.UI.revision=2;await ui.refresh();resolve();await pending;
 assert.equal(ui.nodes.reportCalendar.children.length,12);assert.doesNotMatch(text(ui.nodes.reportCalendar),/999/);
});
test('canonical XLSX chooser cancellation never previews or saves',async()=>{let previews=0,applies=0;const ui=mount({nativeLegacyImportPreview:async()=>{previews++;},nativeLegacyImportApply:async()=>{applies++;}});await ui.nodes.excelFile.click();assert.match(ui.nodes.unifiedImportStatus.textContent,/отменён|Настройки/);assert.equal(ui.nodes.inspectFile.disabled,true);assert.equal(previews,0);assert.equal(applies,0);});
test('reviewed replacements in both formats still require the replacement checkbox and final confirmation',async()=>{
 for(const format of ['legacy','daily-wide']){
  const writes=[],token='a'.repeat(64);
  const preview=async()=>({reviewToken:token,reportCount:2,rowCount:3,conflicts:{replacements:1,cross_type_overlaps:2},quality:{issues:1},sampleReports:[]});
  const apply=async(_source,_options,reviewToken,flags)=>{writes.push({reviewToken,flags});return {reports:2,rows:3,revision:2};};
  const ui=mount({chooseWideXlsx:async()=>'/tmp/book.xlsx',nativeLegacyImportPreview:preview,nativeWideImportPreview:preview,nativeLegacyImportApply:apply,nativeWideImportApply:apply,chooseSqliteBackupPath:undefined});
  let confirmations=0;ui.window.confirm=()=>{confirmations++;return true;};
  await ui.nodes.excelFile.click();
  ui.nodes.importFormat.value=format;await ui.nodes.importFormat.fire('change');
  if(format==='daily-wide')ui.nodes.dailyYear.value='2024';
  await ui.nodes.inspectFile.click();
  assert.equal(ui.nodes.saveImport.disabled,false);
  await ui.nodes.saveImport.click();
  assert.equal(writes.length,0);assert.equal(confirmations,0);
  assert.match(ui.nodes.unifiedImportStatus.textContent,/Подтвердите найденные замены отчётов/);
  ui.nodes.replaceExisting.checked=true;
  await ui.nodes.saveImport.click();
  assert.equal(confirmations,1);
  assert.deepEqual(JSON.parse(JSON.stringify(writes)),[{reviewToken:token,flags:{replaceExact:true,acceptCrossType:true,acceptQuality:true}}]);
  assert.match(ui.nodes.unifiedImportStatus.textContent,/Сохранено отчётов: 2/);
 }
});
test('final confirmation accepts only reported overlaps and actionable quality notices without separate checkboxes',async()=>{
 for(const [conflicts,quality,stat,acceptCrossType,acceptQuality] of [
  [{},{},null,false,false],
  [{cross_type_overlaps:3},{},'3 Пересечений',true,false],
  [{},{issues:2},'2 Ошибок',false,true],
  [{},{mismatch_reports:4},'4 Отчётов с расхождениями',false,true],
  [{},{relevant_source_issues:5},'5 Замечаний источника',false,true],
  [{},{source_issues:7,deferred_source_issues:7},null,false,false]
 ]){
  const token='a'.repeat(64),writes=[];
  const ui=mount({chooseWideXlsx:async()=>'/tmp/review.xlsx',
   nativeLegacyImportPreview:async()=>({reviewToken:token,reportCount:1,rowCount:2,conflicts,quality,sampleReports:[]}),
   nativeLegacyImportApply:async(_source,_options,reviewToken,flags)=>{writes.push({reviewToken,flags});return {reports:1,rows:2,revision:2};}});
  const prompts=[];ui.window.confirm=message=>{prompts.push(message);return true;};
  await ui.nodes.excelFile.click();await ui.nodes.inspectFile.click();
  assert.equal(ui.nodes.replaceExisting.parentElement.hidden,true);
  assert.equal(ui.nodes.unifiedAcceptOverlap,undefined);assert.equal(ui.nodes.unifiedAcceptQuality,undefined);
  if(stat)assert.ok(text(ui.nodes.importPreview).includes(stat),stat);
  await ui.nodes.saveImport.click();
  assert.equal(prompts.length,1);assert.match(prompts[0],/Повторно проверить Excel/);
  assert.deepEqual(JSON.parse(JSON.stringify(writes)),[{reviewToken:token,flags:{replaceExact:false,acceptCrossType,acceptQuality}}]);
 }
});
test('final confirmation can be cancelled and parameter or source changes still invalidate the preview',async()=>{
 let source='/tmp/A.xlsx',applies=0,prompts=0;
 const ui=mount({chooseWideXlsx:async()=>source,nativeLegacyImportPreview:async()=>({reviewToken:'a'.repeat(64),reportCount:1,rowCount:2,conflicts:{cross_type_overlaps:1},quality:{issues:2},sampleReports:[]}),nativeLegacyImportApply:async()=>{applies++;}});
 await ui.nodes.excelFile.click();await ui.nodes.inspectFile.click();
 ui.window.confirm=async()=>{prompts++;return false;};
 await ui.nodes.saveImport.click();assert.equal(applies,0);assert.equal(ui.UI.revision,1);
 assert.match(ui.nodes.unifiedImportStatus.textContent,/отменено/);
 ui.nodes.importWeek.value='2024-02-01';await ui.nodes.importWeek.fire('change');
 assert.equal(ui.nodes.saveImport.disabled,true);await ui.nodes.saveImport.click();
 await ui.nodes.inspectFile.click();assert.equal(ui.nodes.saveImport.disabled,false);
 source='/tmp/B.xlsx';await ui.nodes.excelFile.click();
 assert.equal(ui.nodes.saveImport.disabled,true);await ui.nodes.saveImport.click();
 assert.equal(prompts,1);assert.equal(applies,0);
});
test('quality date fields, individual saved periods and all-period reset match the native query',async()=>{
 const calls=[],report={id:'saved',report_type:'week',start:'2024-02-26',end:'2024-03-03'};
 const ui=mount({managementReportWindow:async()=>({rows:[report],total_rows:1}),unifiedQualityPage:async(_revision,query)=>{calls.push(query);return {issues:[],next_offset:null,total:0,counts:{}};}});
 await ui.refresh();
 const {qualityPeriod:period,qualityFrom:from,qualityTo:to}=ui.nodes;
 await ui.nodes.reports.querySelectorAll('button').find(b=>b.textContent==='Контроль качества').click();await flush();
 assert.equal(ui.nodes.qualitySummary.textContent,'Замечаний по выбранным условиям нет.');
 assert.match(text(ui.nodes.qualityCoverage),/Отсутствие замечаний само по себе не подтверждает полноту/);
 assert.deepEqual([from.value,to.value,calls.at(-1).from,calls.at(-1).to],Array(4).fill('2024-02-26'));
 from.value='2024-02-01';await from.fire('change');await flush();
 assert.equal(calls.at(-1).from,'2024-02-01');assert.equal(period.children[0].textContent,'Диапазон по датам');
 period.value='week:2024-02-26';await period.fire('change');await flush();
 assert.deepEqual([from.value,to.value,calls.at(-1).from,calls.at(-1).report_type],['','','2024-02-26','week']);
 to.value='2024-02-29';await to.fire('change');await flush();
 assert.deepEqual([period.value,calls.at(-1).from,calls.at(-1).to],['all',null,'2024-02-29']);
 await period.fire('change');await flush();
 assert.deepEqual([from.value,to.value,calls.at(-1).from,calls.at(-1).to],['','',null,null]);
});
test('quality filters and offset go to native global query, old responses clear on failure',async()=>{
 const calls=[];const ui=mount({unifiedQualityPage:async(...args)=>{calls.push(args);return {issues:[],next_offset:50,total:80,counts:{missing:80}};}});await ui.refresh();ui.nodes.qualitySearch.value='needle';await ui.nodes.qualitySearch.fire('input');await ui.nodes.qualitySearch.fire('keydown',{key:'Enter'});await flush();assert.equal(calls.at(-1)[1].search,'needle');await ui.nodes.qualityTable.scrollWindow.go(1);await flush();assert.equal(calls.at(-1)[2],50);assert.match(ui.nodes.qualitySummary.textContent,/80/);
});

test('quality shows the workbook and sheet, with Russian labels for stored diagnostic codes',async()=>{
 const ui=mount({unifiedQualityPage:async()=>({total:7,next_offset:null,counts:{invalid:2,mismatch:1,other:4},issues:[
  {kind:'invalid',reason:'invalid_rows',source_name:'Проверка.xlsx',sheet:'Q1',source_anchor:'native-opaque-id',diagnostic_scope:'source'},
  {kind:'invalid',reason:'invalid_bounds',source_name:'Другой.xlsx'},
  {kind:'custom-diagnostic',reason:'Проверьте формулу Excel',source_name:'Другой.xlsx'},
  {kind:'missing-day',reason:'Day is absent from source header',source_name:'Другой.xlsx'},
  {kind:'missing-day',reason:'Daily columns are blank; no zero report invented',source_name:'Другой.xlsx'},
  {kind:'missing-period',reason:'В столбцах периода нет значений',source_name:'Другой.xlsx'},
  {kind:'mismatch',reason:'Daily values do not match source-period controls',source_name:'Другой.xlsx'},
 ]})});
 await ui.window.unifiedReports.openView('quality');
 const result=text(ui.nodes.qualityTable);
 assert.match(result,/Проверка\.xlsx · Q1/);
 assert.match(result,/Замечание по всему файлу/);
 assert.match(result,/Некорректная структура строк отчёта/);
 assert.match(result,/Некорректные границы отчётного периода/);
 assert.match(result,/Другое замечание/);
 assert.match(result,/Проверьте формулу Excel/);
 assert.match(result,/Пропущен день в Excel/);
 assert.match(result,/Пропущен период в Excel/);
 assert.match(result,/Дата отсутствует в заголовках исходного листа Excel/);
 assert.match(result,/Столбцы дня пусты/);
 assert.match(result,/Значения по дням не совпадают с контрольными итогами Excel/);
 assert.doesNotMatch(result,/native-opaque-id|invalid_rows|invalid_bounds|custom-diagnostic|missing-day|Daily |Day is absent/);
});

test('quality explains how to recover quantities omitted by previous Excel imports',async()=>{
 const legacy={kind:'invalid',reason:'Пропущена строка: нет количества или суммы',sheet:'Q1',amount_cell:'C7'};
 const ui=mount({unifiedQualityPage:async()=>({total:2,next_offset:null,counts:{invalid:2},issues:[legacy,{...legacy,count_cell:'B7'}]})});
 await ui.window.unifiedReports.openView('quality');
 const reasons=ui.nodes.qualityTable.querySelectorAll('*').filter(el=>el.className==='quality-advice');
 assert.match(text(reasons[0]),/подтвердите замену сохранённых отчётов/);
 assert.doesNotMatch(text(reasons[1]),/подтвердите замену сохранённых отчётов/);
});

test('snapshot invalidation accepts null and clears stale reports and quality',async()=>{const ui=mount();await ui.refresh();assert.equal(ui.nodes.reportCalendar.children.length,12);ui.snapshot(null);assert.equal(ui.nodes.reportCalendar.children.length,0);assert.equal(ui.nodes.reports.children.length,0);assert.equal(ui.nodes.qualityTable.children.length,0);assert.equal(ui.nodes.saveImport.disabled,true);});

test('changing XLSX A to B clears dates year and manual mappings before B review',async()=>{
 const choices=['/tmp/A.xlsx','/tmp/B.xlsx'];let previews=0;
 const ui=mount({chooseWideXlsx:async()=>choices.shift(),nativeLegacyImportPreview:async()=>{previews++;throw Error('should require new date');}});
 await ui.nodes.excelFile.click();ui.nodes.importWeek.value='2020-01-01';ui.nodes.importMonth.value='2020-01';ui.nodes.dailyYear.value='2020';ui.nodes.importMappingMode.value='manual';await ui.nodes.addImportMapping.click();ui.nodes.replaceExisting.checked=true;
 await ui.nodes.excelFile.click();assert.equal(ui.nodes.excelFileStatus.textContent,'B.xlsx');assert.equal(ui.nodes.importWeek.value,'');assert.equal(ui.nodes.importMonth.value,'');assert.equal(ui.nodes.dailyYear.value,'');assert.equal(ui.nodes.importMappingMode.value,'auto');assert.equal(ui.nodes.importColumnMappings.children.length,0);assert.equal(ui.nodes.replaceExisting.checked,false);
 await ui.nodes.inspectFile.click();assert.equal(previews,0);assert.match(ui.nodes.unifiedImportStatus.textContent,/первую дату/);
});

test('canceling the replacement chooser retains the reviewed workbook and its parameters',async()=>{const choices=['/tmp/A.xlsx',null];const ui=mount({chooseWideXlsx:async()=>choices.shift()});await ui.nodes.excelFile.click();ui.nodes.importWeek.value='2024-03-01';await ui.nodes.inspectFile.click();assert.equal(ui.nodes.saveImport.disabled,false);await ui.nodes.excelFile.click();assert.equal(ui.nodes.excelFileStatus.textContent,'A.xlsx');assert.equal(ui.nodes.importWeek.value,'2024-03-01');assert.equal(ui.nodes.inspectFile.disabled,false);assert.equal(ui.nodes.saveImport.disabled,false);assert.match(ui.nodes.unifiedImportStatus.textContent,/отменён/);});

test('a selected Windows source receives only its checked folder rule',async()=>{const ui=mount({chooseWideXlsx:async()=>String.raw`C:\Excel\B.xlsx`,nativeImportFolderContext:async()=>({folder:String.raw`\\?\C:\Excel`,name:'B.xlsx',revision:1,nativeSignature:'sig',rule:{format:'daily-wide',type:'day',start:'',year:2025,sheets:['Дни'],mappings:{'Дни':{workCol:0,headerRow:1,firstDayCol:1}}}})});await ui.nodes.excelFile.click();assert.equal(ui.nodes.excelFileStatus.textContent,'B.xlsx');assert.equal(ui.nodes.importFormat.value,'daily-wide');assert.equal(ui.nodes.dailyYear.value,'2025');assert.equal(ui.nodes.unifiedWideSheets.value,'Дни');assert.match(ui.nodes.unifiedWideMapping.value,/Дни; 2; A; B/);});

test('deferred preview locks dynamic fields and rejects parameter events before exposing review',async()=>{
 let resolve;const ui=mount({chooseWideXlsx:async()=>'/tmp/A.xlsx',nativeLegacyImportPreview:()=>new Promise(r=>resolve=r)});await ui.nodes.excelFile.click();const pending=ui.nodes.inspectFile.click();await flush();assert.equal(ui.nodes.addImportMapping.disabled,true);assert.equal(ui.nodes.unifiedWideSheets.disabled,true);assert.equal(ui.nodes.unifiedWideMapping.disabled,true);
 ui.nodes.unifiedWideMapping.value='Data; 2; A; B;;';await ui.nodes.unifiedWideMapping.fire('input');resolve({reviewToken:'a'.repeat(64),reportCount:1,rowCount:1,conflicts:{},quality:{},sampleReports:[]});await pending;assert.equal(ui.nodes.saveImport.disabled,true);assert.match(ui.nodes.unifiedImportStatus.textContent,/изменились/);assert.equal(ui.nodes.addImportMapping.disabled,false);
});

test('reports and their organizations request an arbitrary page directly and keep the active revision',async()=>{
 const calls=[],orgReads=[],report=i=>({id:'r'+i,start:'2024-01-01',end:'2024-01-01',report_type:'day',rows:1,amount:2,warnings:0,organizations:103});
 const ui=mount({managementReportWindow:async(rev,filter,index,limit)=>{
  calls.push([rev,filter,index,limit]);return {rows:Array.from({length:Math.min(limit,151-index*limit)},(_,i)=>report(index*limit+i)),total_rows:151};
 },managementReportSummary:async()=>({reports:151,rows:151,amount:302,latest:'2024-01-01'}),
 managementReportOrgWindow:async(rev,id,index,limit)=>{orgReads.push([rev,id,index,limit]);return {rows:Array.from({length:Math.min(limit,103-index*limit)},(_,i)=>[index*limit+i,'Орг '+(index*limit+i)]),total_rows:103};}});
 await ui.refresh();
 const root=ui.nodes.reports;
 assert.equal(root.scrollWindow.controlsOnly,true);
 assert.equal(root.children[0].className,'table-scroll');
 assert.equal(root.children[0].children[0].tag,'table');
 assert.equal(root.querySelectorAll('*').find(n=>n.tag==='th'&&n.textContent==='Сумма').title,undefined);
 assert.match(text(ui.nodes.reportCount.parentElement),/Единица суммы не указана/);
 await root.scrollWindow.go(3);assert.equal(root.children.length,1);assert.equal(root.scrollWindow.total,151);assert.equal(root.scrollWindow.index,3);
 const details=root.children[0].querySelectorAll('*').find(n=>n.tag==='details'&&n.children[0].textContent?.startsWith('Подразделения'));details.open=true;await details.fire('toggle');await flush();
 const list=details.children[1];await list.scrollWindow.go(2);assert.equal(list.children.length,3);assert.deepEqual(orgReads,[[1,'r150',0,50],[1,'r150',2,50]]);
 await root.scrollWindow.go(0);assert.deepEqual(calls.map(c=>c[2]),[0,3,0]);assert.ok(calls.every(c=>c[3]===50));
});

test('pagination reuses the list summary and refreshes it for a new snapshot',async()=>{
 const pages=[],summaries=[];
 const total=501;
 const ui=mount({
  managementReportWindow:async(revision,filter,index,limit)=>{
   pages.push({revision,filter,index,limit});
   const first=index*limit;
   const rows=Array.from({length:Math.min(limit,total-first)},(_,i)=>({
    id:'report-'+(first+i),start:'2024-01-01',end:'2024-01-01',
    report_type:'day',rows:1,amount:2,warnings:0,organizations:1
   }));
   return {rows,total_rows:total};
  },
  managementReportSummary:async(revision,filter)=>{
   summaries.push({revision,filter,token:ui.window.sharedWorkspace.state.workspace_token});
   return {reports:total,rows:total,amount:total*summaries.length,latest:'2024-01-01'};
  }
 });
 ui.window.sharedWorkspace={state:{mode:'personal',available:true,workspace_token:'personal'}};
 await ui.window.unifiedReports.openView('list');
 const root=ui.nodes.reports;
 for(let index=1;index<=10;index++){
  await root.scrollWindow.go(index);
  assert.equal(root.scrollWindow.index,index);
 }
 assert.deepEqual(pages.map(page=>page.index),[0,1,2,3,4,5,6,7,8,9,10]);
 assert.ok(pages.every(page=>page.revision===1&&page.limit===50));
 assert.deepEqual(summaries.map(summary=>summary.token),['personal']);
 assert.deepEqual(summaries[0].filter,pages[10].filter);
 assert.match(ui.nodes.reportCount.textContent,/501/);

 await ui.window.unifiedReports.refresh();
 assert.equal(summaries.length,2,'an explicit refresh fetches a fresh summary even at the same revision');

 const oldPage=root.scrollWindow.go;
 ui.window.sharedWorkspace.state={mode:'shared',available:true,workspace_token:'shared'};
 assert.equal(oldPage(0),false,'a pager from the previous workspace cannot reuse its summary');
 await ui.window.unifiedReports.openView('list');
 ui.UI.revision=2;
 ui.snapshot();
 await flush();
 assert.deepEqual(summaries.map(summary=>[summary.revision,summary.token]),[[1,'personal'],[1,'personal'],[1,'shared'],[2,'shared']]);
});

test('connected-file picker preserves Windows verbatim separators and Unix paths',async()=>{
 for(const [folder,expected] of [[String.raw`\\?\C:\Excel`,String.raw`\\?\C:\Excel\B.xlsx`],['/tmp/excel','/tmp/excel/B.xlsx']]){
  let selected=null;const ui=mount({list:async()=>({folder,files:[{name:'B.xlsx'}],rules:{}}),chooseFolder:async()=>null,nativeImportSheets:async source=>{selected=source;return [{name:'Дни',component:'xl/worksheets/sheet1.xml'}];}});
  await ui.window.unifiedReports.openSource(expected);assert.equal(selected,expected);
 }
});

const deferred=()=>{let resolve,reject;const promise=new Promise((yes,no)=>{resolve=yes;reject=no;});return {promise,resolve,reject};};
async function reviewedReplacement(){
 const calls={prompts:0,pickers:0,applies:0},answer=deferred();
 const ui=mount({chooseWideXlsx:async()=>'/tmp/book.xlsx',nativeLegacyImportPreview:async()=>({reviewToken:'a'.repeat(64),reportCount:1,rowCount:1,conflicts:{replacements:1},quality:{},sampleReports:[]}),chooseSqliteBackupPath:async()=>{calls.pickers++;return '/tmp/backup.sqlite3';},nativeLegacyImportApply:async()=>{calls.applies++;return {reports:1,rows:1,revision:2};}});
 await ui.nodes.excelFile.click();await ui.nodes.inspectFile.click();ui.nodes.replaceExisting.checked=true;ui.window.confirm=()=>{calls.prompts++;return answer.promise;};return {ui,calls,answer};
}
test('native Promise import confirmation denies without picker/write and blocks duplicate prompts',async()=>{
 const {ui,calls,answer}=await reviewedReplacement();const pending=ui.nodes.saveImport.click();await flush();await ui.nodes.saveImport.click();assert.equal(calls.prompts,1);assert.equal(calls.pickers,0);assert.equal(calls.applies,0);assert.equal(ui.nodes.unifiedWideMapping.disabled,true);answer.resolve(false);await pending;assert.equal(calls.pickers,0);assert.equal(calls.applies,0);assert.equal(ui.nodes.saveImport.disabled,false);assert.match(ui.nodes.unifiedImportStatus.textContent,/отменено/);
 assert.equal(ui.nodes.importReviewHeading.focused,true);
});
test('native Promise import confirmation accepts exactly once after answering',async()=>{
 const {ui,calls,answer}=await reviewedReplacement();const pending=ui.nodes.saveImport.click();await flush();assert.equal(calls.pickers,0);assert.equal(calls.applies,0);answer.resolve(true);await pending;assert.equal(calls.prompts,1);assert.equal(calls.pickers,0);assert.equal(calls.applies,1);
});
test('rejected native import confirmation is caught without picker or write',async()=>{
 const {ui,calls,answer}=await reviewedReplacement();const pending=ui.nodes.saveImport.click();await flush();answer.reject(Error('dialog unavailable'));await pending;assert.equal(calls.pickers,0);assert.equal(calls.applies,0);assert.match(ui.nodes.unifiedImportStatus.textContent,/dialog unavailable/);assert.equal(ui.nodes.excelFile.disabled,false);
});
test('confirmed import is invalidated by changed revision or background snapshot while dialog waits',async()=>{
 for(const invalidate of [ui=>{ui.UI.revision=2;},ui=>ui.snapshot(null)]){const {ui,calls,answer}=await reviewedReplacement();const pending=ui.nodes.saveImport.click();await flush();invalidate(ui);answer.resolve(true);await pending;assert.equal(calls.pickers,0);assert.equal(calls.applies,0);assert.match(ui.nodes.unifiedImportStatus.textContent,/изменились/);}
});
async function deletableReport(){
 const calls={prompts:0,pickers:0,deletes:0},answer=deferred(),notices=[];
 const ui=mount({managementReportWindow:async()=>({rows:[{id:'r',start:'2024-01-01',end:'2024-01-01',report_type:'day',rows:1,amount:2,warnings:0,organizations:1}],total_rows:1}),managementReportSummary:async()=>({reports:1,rows:1,amount:2,latest:'2024-01-01'}),chooseSqliteBackupPath:async()=>{calls.pickers++;return '/tmp/backup.sqlite3';},nativeDeleteReport:async()=>{calls.deletes++;}});ui.UI.notice=(message)=>notices.push(message);ui.window.confirm=()=>{calls.prompts++;return answer.promise;};await ui.window.unifiedReports.openView('list');const action=ui.nodes.reports.querySelectorAll('button').find(b=>b.textContent==='Удалить отчёт');return {ui,calls,answer,notices,action};
}
test('native delete confirmation awaits deny/accept and prevents duplicate prompts',async()=>{
 for(const accepted of [false,true]){
  const {calls,answer,action}=await deletableReport();
  const pending=action.click();await flush();await action.click();
  assert.equal(calls.prompts,1);assert.equal(calls.pickers,0);assert.equal(calls.deletes,0);
  answer.resolve(accepted);await pending;
  assert.equal(calls.pickers,0);assert.equal(calls.deletes,accepted?1:0);
  if(!accepted)assert.equal(action.focused,true);
 }
});
test('native delete confirmation rejects safely and rechecks revision before deletion',async()=>{
 for(const stale of [false,true]){const {ui,calls,answer,notices,action}=await deletableReport();const pending=action.click();await flush();if(stale){ui.UI.revision=2;answer.resolve(true);}else answer.reject(Error('dialog unavailable'));await pending;assert.equal(calls.pickers,0);assert.equal(calls.deletes,0);assert.equal(action.disabled,false);assert.match(notices.at(-1),stale?/изменились/:/dialog unavailable/);}
});
test('confirmed import rejects parameter edits while the confirmation waits',async()=>{
 const {ui,calls,answer}=await reviewedReplacement();const pending=ui.nodes.saveImport.click();await flush();ui.nodes.unifiedWideMapping.value='Data; 2; A; B';await ui.nodes.unifiedWideMapping.fire('input');answer.resolve(true);await pending;assert.equal(calls.pickers,0);assert.equal(calls.applies,0);
});
test('confirmed report delete uses only its revision and id even when no backup picker is available',async()=>{const {ui,calls,answer,action}=await deletableReport();delete ui.UI.api.chooseSqliteBackupPath;const args=[];ui.UI.api.nativeDeleteReport=async(...values)=>args.push(values);const pending=action.click();answer.resolve(true);await pending;assert.equal(calls.pickers,0);assert.deepEqual(JSON.parse(JSON.stringify(args)),[[1,'r']]);});

test('a delayed refresh after deleting one report preserves focus on a newer action',async()=>{
 const row={id:'r1',start:'2024-01-01',end:'2024-01-01',report_type:'day',rows:1,amount:2,warnings:0,organizations:1};
 const reading=deferred(),response=deferred();
 const ui=mount({
  managementReportWindow:async revision=>{
   if(revision===1)return {rows:[row,{...row,id:'r2'}],total_rows:2};
   reading.resolve();return response.promise;
  },
  managementReportSummary:async()=>({reports:2,rows:2,amount:4,latest:row.start}),
  nativeDeleteReport:async()=>{},
 });
 ui.UI.refresh=async()=>{ui.UI.revision=2;ui.UI.snapshot.reports=1;};
 await ui.window.unifiedReports.openView('list');
 const action=ui.nodes.reports.querySelectorAll('button').find(node=>node.textContent==='Удалить отчёт');
 const deletion=action.click();
 await reading.promise;
 const nextAction=ui.nodes.unifiedUploadList;
 ui.document.activeElement=nextAction;
 response.resolve({rows:[{...row,id:'r2'}],total_rows:1});
 await deletion;
 const remaining=ui.nodes.reports.querySelector('.report-record');
 assert.ok(remaining);
 assert.equal(remaining.querySelector('summary').focused,undefined);
});

test('bulk report selection survives scrolling and passes only confirmed report IDs',async()=>{
 const calls=[],reports=Array.from({length:51},(_,i)=>({id:String(i),start:'2024-01-01',end:'2024-01-01',report_type:'day',rows:1,amount:2,warnings:0,organizations:1}));
 const ui=mount({
  managementReportWindow:async(_rev,_filter,index)=>({rows:reports.slice(index*50,index*50+50),total_rows:51}),
  managementReportSummary:async()=>({reports:51,rows:51,amount:102,latest:'2024-01-01'}),
  unifiedReportDeletionCount:async(rev,scope)=>{calls.push(['preview',rev,scope]);return scope.ids.length;},
  unifiedDeleteReports:async(...args)=>{calls.push(['delete',...args]);return {deleted:2};},
 });
 await ui.window.unifiedReports.openView('list');
 const checked=ui.nodes.reports.querySelectorAll('*').find(x=>x.type==='checkbox'&&!x.title);
 checked.checked=true;await checked.fire('change');
 const header=ui.nodes.reports.querySelectorAll('*').find(x=>x.tag==='thead');
 assert.ok(header);
 assert.equal(header.querySelectorAll('*').some(x=>x.type==='checkbox'),false);
 await ui.nodes.reports.scrollWindow.go(1);
 const second=ui.nodes.reports.querySelectorAll('*').find(x=>x.type==='checkbox');
 second.checked=true;await second.fire('change');
 assert.equal(second.checked,true);
 const selected=ui.nodes.unifiedDeleteSelectedReports;
 const focus=selected.focus.bind(selected);
 selected.focus=(...args)=>{
  assert.equal(selected.attrs['aria-disabled'],'false');
  focus(...args);
 };
 const cancelling=selected.click();
 await answerReportDeletion(ui,'Отмена',/2 отчёта/);
 await cancelling;
 assert.equal(selected.focused,true);
 assert.equal(calls.length,1);
 const removing=ui.nodes.unifiedDeleteSelectedReports.click();
 await answerReportDeletion(ui,'Удалить 2 отчёта');
 await answerReportDeletion(ui,'Готово',/удалено 2 отчёта/);
 await removing;
 assert.deepEqual(JSON.parse(JSON.stringify(calls)),[
  ['preview',1,{kind:'selected',ids:['0','50']}],['preview',1,{kind:'selected',ids:['0','50']}],
  ['delete',1,{kind:'selected',ids:['0','50']},2],
 ]);
 assert.equal(ui.nodes.unifiedDeleteSelectedReports.disabled,true);
});

test('databases shows the deletion scope and report-list deletion stays tied to the inspected workspace',async()=>{
 let pageReads=0,summaryReads=0;
 const commands=[],row={id:'a',start:'2024-01-01',end:'2024-01-01',report_type:'day',rows:1,amount:5,warnings:0,organizations:1};
 const ui=mount({
  managementReportWindow:async()=>{pageReads++;return {rows:[row],total_rows:1};},
  managementReportSummary:async()=>{summaryReads++;return {reports:1,rows:1,latest:row.start};},
  unifiedReportDeletionCount:async()=>1,
  unifiedDeleteReports:async(...args)=>{commands.push(args);return {deleted:1};},
  unifiedClearReports:async()=>({deleted:1})
 });
 ui.window.sharedWorkspace={state:{mode:'shared',workspace_token:'team-1',folder:'C:/Team',available:true,pending:false}};
 ui.UI.snapshot.reports=1;
 await ui.view('databases');
 assert.equal(ui.nodes.unifiedSavedReports.parentElement.id,'upload');
 assert.equal(ui.nodes.unifiedSavedReports.hidden,true);
 assert.equal(pageReads,0);
 assert.equal(summaryReads,0);
 assert.equal(ui.nodes.databaseDeleteScope.textContent,'Общая база · C:/Team · Будет удалён 1 отчёт');
 await ui.view('upload');
 await ui.window.unifiedReports.openView('list');
 const selected=ui.nodes.unifiedDeleteSelectedReports;
 const select=async()=>{
  const checkbox=ui.nodes.reports.querySelectorAll('*').find(node=>node.type==='checkbox');
  checkbox.checked=true;await checkbox.fire('change');
 };
 await select();
 const cancelling=selected.click();
 await answerReportDeletion(ui,'Отмена',/общей базы.*C:\/Team.*1 отчёт/s);
 await cancelling;
 assert.equal(commands.length,0);
 const pending=selected.click();await flush();
 ui.window.sharedWorkspace.state={mode:'personal',workspace_token:'local-1',available:true,pending:false};
 ui.snapshot();await answerReportDeletion(ui,'Удалить 1 отчёт');await pending;await flush();
 assert.equal(commands.length,0);
 assert.equal(selected.disabled,true);
 await select();
 const removing=selected.click();
 await answerReportDeletion(ui,'Удалить 1 отчёт',/личной базы.*1 отчёт/s);
 await answerReportDeletion(ui,'Готово',/удалено 1 отчёт/);
 await removing;
 assert.deepEqual(JSON.parse(JSON.stringify(commands)),[[1,{kind:'selected',ids:['a']},1]]);
 await ui.view('databases');
 assert.equal(ui.nodes.databaseDeleteScope.textContent,'Личная база · Будет удалён 1 отчёт');
});

test('report list refuses unavailable shared workspace writes and preserves data on access denial',async()=>{
 const commands=[],notices=[],row={id:'a',start:'2024-01-01',end:'2024-01-01',report_type:'day',rows:1,amount:5,warnings:0,organizations:1};
 const ui=mount({
  managementReportWindow:async()=>({rows:[row],total_rows:1}),
  managementReportSummary:async()=>({reports:1,rows:1,latest:row.start}),
  unifiedReportDeletionCount:async()=>1,
  unifiedDeleteReports:async()=>{commands.push('delete');throw Error('Нет прав записи');}
 });
 ui.UI.notice=message=>notices.push(message);
 ui.window.sharedWorkspace={state:{mode:'shared',workspace_token:'team',folder:'C:/Team',available:false,pending:false}};
 await ui.window.unifiedReports.openView('list');
 const clear=ui.nodes.unifiedDeleteSelectedReports;
 assert.equal(clear.disabled,true);
 await clear.click();
 assert.deepEqual(commands,[]);
 ui.window.sharedWorkspace.state={...ui.window.sharedWorkspace.state,available:true};
 await ui.window.unifiedReports.openView('list');
 const check=ui.nodes.reports.querySelectorAll('*').find(node=>node.type==='checkbox');
 check.checked=true;await check.fire('change');
 const removing=clear.click();
 await answerReportDeletion(ui,'Удалить 1 отчёт',/общей базы.*1 отчёт/s);
 await removing;
 assert.deepEqual(commands,['delete']);
 assert.match(notices.at(-1),/Нет прав записи/);
 assert.match(text(ui.nodes.reports),/1 января 2024/);
 assert.equal(ui.UI.revision,1);
});

test('database deletion scope follows the active snapshot and workspace availability',async()=>{
 const ui=mount();
 ui.window.sharedWorkspace={state:{mode:'shared',workspace_token:'team',folder:'C:/Team',available:true,pending:false}};
 await ui.view('databases');
 assert.equal(ui.nodes.databaseDeleteScope.textContent,'Число отчётов уточняется…');
 ui.UI.snapshot.reports=6;
 ui.snapshot();
 assert.equal(ui.nodes.databaseDeleteScope.textContent,'Общая база · C:/Team · Будут удалены все 6 отчётов');
 ui.window.sharedWorkspace.state={...ui.window.sharedWorkspace.state,available:false};
 ui.snapshot();
 assert.equal(ui.nodes.databaseDeleteScope.textContent,'Активная база недоступна');
 ui.window.sharedWorkspace.state={mode:'personal',workspace_token:'local',available:true,pending:false};
 ui.UI.snapshot.reports=0;
 ui.snapshot();
 assert.equal(ui.nodes.databaseDeleteScope.textContent,'Личная база · Нет отчётов для удаления');
});

test('bulk deletion keeps its actions unavailable until a partially published refresh settles',async()=>{
 const row={id:'a',start:'2024-01-01',end:'2024-01-01',report_type:'day',rows:1,amount:5,warnings:0,organizations:1};
 let completeRefresh,opened=0;
 const ui=mount({
  managementReportWindow:async()=>({rows:[row],total_rows:1}),
  managementReportSummary:async()=>({reports:1,rows:1,latest:row.start}),
  unifiedReportDeletionCount:async()=>1,
  unifiedDeleteReports:async()=>({revision:2,deleted:1}),
  unifiedClearReports:async()=>({revision:2,deleted:1}),
 });
 ui.window.referenceCalendar={valid:()=>true,syncField(){},open:()=>{opened++;}};
 ui.UI.refresh=()=>{
  ui.UI.revision=2;
  ui.snapshot();
  return new Promise(resolve=>{completeRefresh=resolve;});
 };
 await ui.window.unifiedReports.openView('list');
 const check=ui.nodes.reports.querySelectorAll('*').find(node=>node.type==='checkbox');
 check.checked=true;await check.fire('change');
 const removing=ui.nodes.unifiedDeleteSelectedReports.click();
 await answerReportDeletion(ui,'Удалить 1 отчёт');
 await flush();
 assert.ok(completeRefresh,'the updated list is visible while refresh listeners are still running');
 const period=ui.nodes.unifiedChooseDeletionPeriod;
 assert.equal(period.disabled,false,'the browser must keep focus during the operation');
 assert.equal(period.attrs['aria-disabled'],'true','another operation cannot start during refresh');
 await period.click();
 assert.equal(opened,0);
 completeRefresh();await answerReportDeletion(ui,'Готово');await removing;
 assert.equal(period.attrs['aria-disabled'],'false');
 await period.click();
 assert.equal(opened,1,'the calendar opens on the first available click');
});

test('period deletion uses the chosen calendar range and blocks stale confirmation',async()=>{
 const calls=[];let calendar;
 const ui=mount({
  managementReportWindow:async()=>({rows:[],total_rows:73}),
  managementReportSummary:async()=>({reports:73,rows:73,amount:146,latest:'2024-02-15'}),
  unifiedReportDeletionCount:async(rev,scope)=>{calls.push(['preview',rev,scope]);return 12;},
  unifiedDeleteReports:async(...args)=>{calls.push(['delete',...args]);return {deleted:12};},
  unifiedClearReports:async(...args)=>{calls.push(['clear',...args]);return {deleted:73};},
 });
 ui.window.referenceCalendar={open:options=>{calendar=options;},syncField(){},valid:date=>Boolean(date),period:(day,unit)=>{
  assert.equal(day,'2024-02-11');assert.equal(unit,'month');return ['2024-02-01','2024-02-29'];
 }};
 ui.UI.notice=()=>{};
 await ui.window.unifiedReports.openView('list');
 const pick=ui.nodes.unifiedChooseDeletionPeriod,remove=ui.nodes.unifiedDeletePeriodReports;
 const scope={kind:'period',from:'2024-02-01',to:'2024-02-29'};
 assert.equal(remove.disabled,true);
 await pick.click();
 assert.deepEqual([...calendar.variants.keys()],['week','month','year']);
 await calendar.apply('2024-02-11','month');
 assert.deepEqual(JSON.parse(JSON.stringify(calls)),[['preview',1,scope]]);
 assert.equal(pick.textContent,'Выбрать другой период');
 assert.equal(remove.disabled,false);
 const pending=remove.click();await flush();
 ui.UI.revision=2;await answerReportDeletion(ui,'Удалить 12 отчётов',/1–29 февраля 2024.*12 отчётов/);await pending;
 assert.deepEqual(JSON.parse(JSON.stringify(calls)),[['preview',1,scope],['preview',1,scope]]);
 assert.equal(remove.disabled,true);
 await ui.window.unifiedReports.openView('list');
 await pick.click();
 await calendar.apply('2024-02-11','month');
 const removing=remove.click();
 await answerReportDeletion(ui,'Удалить 12 отчётов');
 await answerReportDeletion(ui,'Готово');
 await removing;
 assert.deepEqual(JSON.parse(JSON.stringify(calls.at(-1))),['delete',2,scope,12]);
});
test('successful XLSX commit remains successful when view refresh fails',async()=>{
 let applies=0;
 const ui=mount({chooseWideXlsx:async()=>'/tmp/book.xlsx',nativeLegacyImportApply:async()=>{applies++;return {reports:1,rows:2,revision:2};}});
 await ui.nodes.excelFile.click();await ui.nodes.inspectFile.click();
 ui.UI.refresh=async()=>{throw Error('refresh unavailable');};
 await ui.nodes.saveImport.click();
 assert.equal(applies,1);
 assert.match(ui.nodes.unifiedImportStatus.textContent,/Сохранено отчётов: 1/);
 assert.match(ui.nodes.unifiedImportStatus.textContent,/Не удалось обновить отображение/);
 assert.doesNotMatch(ui.nodes.unifiedImportStatus.textContent,/Не сохранено/);
 await ui.nodes.saveImport.click();assert.equal(applies,1,'review must be invalidated after commit');
});
test('successful report deletion is not called a failure when view refresh fails',async()=>{
 const {ui,calls,answer,notices,action}=await deletableReport();
 ui.UI.refresh=async()=>{throw Error('refresh unavailable');};
 const pending=action.click();answer.resolve(true);await pending;
 assert.equal(calls.deletes,1);
 assert.match(notices.at(-1),/Отчёт удалён из SQLite/);
 assert.match(notices.at(-1),/не удалось обновить отображение/i);
 assert.doesNotMatch(notices.at(-1),/Не удалось удалить отчёт/);
});
test('saved daily-folder rule stays saved when view refresh fails',async()=>{
 let writes=0;
 const ui=mount({
  chooseWideXlsx:async()=>'/tmp/book.xlsx',
  nativeWideImportPreview:async()=>({reviewToken:'a'.repeat(64),reportCount:1,rowCount:1,conflicts:{},quality:{},sampleReports:[]}),
  nativeImportFolderContext:async()=>({folder:'/tmp',name:'book.xlsx',nativeSignature:'sig',rule:null,revision:5}),
  nativeSetRuleChecked:async()=>{writes++;return {revision:6};}
 });
 await ui.nodes.excelFile.click();
 ui.nodes.importFormat.value='daily-wide';await ui.nodes.importFormat.fire('change');
 ui.nodes.dailyYear.value='2024';await ui.nodes.inspectFile.click();
 ui.UI.refresh=async()=>{throw Error('refresh unavailable');};
 await ui.nodes.saveDailyFolderRule.click();
 assert.equal(writes,1);
 assert.match(ui.nodes.unifiedImportStatus.textContent,/Правило файла сохранено в SQLite/);
 assert.doesNotMatch(ui.nodes.unifiedImportStatus.textContent,/Правило не сохранено/);
});

test('choosing a report calendar year loads the confirmed year and keeps the same focus target',async()=>{
 const years=[],ui=mount({nativeReportYear:async({year})=>{years.push(year);return reportCalendar(year);}});
 let open;
 ui.window.referenceCalendar={open:options=>{open=options;}};
 await ui.refresh();
 const first=years.at(-1),button=ui.nodes.referenceReportYear;
 await button.click();assert.equal(open.anchor,button);assert.equal(open.unit,'year');
 assert.equal(open.initial,String(first)+'-01-01');assert.equal(years.length,1);
 assert.equal(open.allowed.has('9999-01-01'),false);assert.equal(open.allowed.has('0001-01-01'),true);
 open.apply('2020-01-01');await flush();
 assert.deepEqual(years,[first,2020]);assert.equal(ui.nodes.referenceReportYear,button);
 assert.equal(ui.nodes.calendarRange.children[0],button);assert.match(button.textContent,/2020/);
 await ui.nodes.calendarNext.click();await flush();assert.equal(years.at(-1),2021);
});

test('saved and staged quality export the full native query, invalidate stale destinations and keep advice and Excel addresses',async()=>{
 const saved=[],staged=[],reads=[];
 const page={issues:[{date:'2024-01-01',kind:'invalid',reason:'Координата',source_row:11,sheet:'Лист A',cells:['D11']}],total:64,next_offset:50,counts:{invalid:64}};
 const ui=mount({chooseWideXlsx:async()=>'/tmp/reviewed.xlsx',unifiedQualityPage:async()=>page,nativePreviewQualityPage:async(...args)=>{reads.push(args);return page;},chooseCsvPath:async()=>'/tmp/selected.csv',unifiedQualityCsv:async(...args)=>saved.push(args),nativePreviewQualityCsv:async(...args)=>staged.push(args)});
 await ui.refresh();
 assert.match(text(ui.nodes.qualityTable),/Как проверить и исправить/);
 assert.match(text(ui.nodes.qualityTable),/'Лист A'!D11/);
 assert.deepEqual(Array.from(ui.nodes.qualityTable.children[0].headerHints),['Ячейка Excel']);
 await ui.nodes.qualityExportCsv.click();assert.equal(saved.length,1);
 await ui.nodes.excelFile.click();ui.nodes.importWeek.value='2024-01-01';await ui.nodes.inspectFile.click();
 ui.nodes.qualitySource.value='pending';await ui.nodes.qualitySource.fire('change');await flush();
 ui.nodes.qualitySearch.value='Координата';await ui.nodes.qualitySearch.fire('input');await ui.nodes.qualitySearch.fire('keydown',{key:'Enter'});await flush();
 await ui.nodes.qualityTable.scrollWindow.go(1);await flush();
 assert.equal(reads.at(-1)[1],50);
 assert.deepEqual(Array.from(ui.nodes.qualityTable.children[0].headerHints),['Ячейка Excel']);
 await ui.nodes.qualityExportCsv.click();
 assert.equal(staged[0][0].source,'/tmp/reviewed.xlsx');assert.equal(staged[0][0].selection.format,'legacy');assert.equal(staged[0][0].reviewToken,'a'.repeat(64));assert.equal(staged[0][0].filter.search,'Координата');
 let finish;ui.UI.api.chooseCsvPath=()=>new Promise(r=>finish=r);
 const opened=ui.nodes.qualityExportCsv.click();await flush();
 ui.nodes.importWeek.value='2024-01-02';await ui.nodes.importWeek.fire('change');
 finish('/tmp/wrong-source.csv');await opened;
 assert.equal(staged.length,1);assert.match(ui.nodes.qualitySummary.textContent,/Сначала проверьте/);
});

test('a failed native picker keeps the reviewed workbook and source together',async()=>{
 let first=true;const ui=mount({chooseWideXlsx:async()=>{if(first){first=false;return '/tmp/first.xlsx';}throw Error('picker failed');}});
 await ui.nodes.excelFile.click();ui.nodes.importWeek.value='2024-01-01';await ui.nodes.inspectFile.click();
 await ui.nodes.excelFile.click();assert.equal(ui.nodes.saveImport.disabled,false);assert.equal(ui.nodes.inspectFile.disabled,false);
 assert.equal(ui.nodes.excelFileStatus.textContent,'first.xlsx');assert.match(ui.nodes.unifiedImportStatus.textContent,/picker failed/);
});

test('quality calendar uses only observed staged period starts, including dates beyond preview samples',async()=>{
 const ui=mount({
  managementReportWindow:async()=>({rows:[{id:'saved',report_type:'week',start:'2023-08-07',end:'2023-08-13'}],total_rows:1}),
  unifiedQualityPage:async()=>({issues:[],total:0,counts:{},periods:{'week:2023-08':1<<6}}),
  chooseWideXlsx:async()=>'/tmp/periods.xlsx',
  nativeLegacyImportPreview:async()=>({reviewToken:'a'.repeat(64),reportCount:83,rowCount:84,conflicts:{},quality:{},sampleReports:[],qualityPeriodMonths:{'day:2024-02':(1<<28)|1,'day:2024-03':2},qualityPeriodsPartial:false}),
  nativePreviewQualityPage:async()=>({issues:[],total:0,counts:{},next_offset:null})
 });
 const values=()=>ui.nodes.qualityPeriod.children.map(o=>o.value);
 await ui.refresh();assert.deepEqual(values(),['all','week:2023-08-07']);
 await ui.nodes.excelFile.click();ui.nodes.importWeek.value='2024-01-01';await ui.nodes.inspectFile.click();
 ui.nodes.qualityPeriod.value='week:2023-08-07';ui.nodes.qualitySource.value='pending';await ui.nodes.qualitySource.fire('change');await flush();
 assert.deepEqual(values(),['all','day:2024-02-01','day:2024-02-29','day:2024-03-02']);assert.equal(ui.nodes.qualityPeriod.value,'all');
 assert.equal(ui.nodes.qualityPeriodHint.textContent,'');
 ui.nodes.importWeek.value='2024-01-03';await ui.nodes.importWeek.fire('change');assert.deepEqual(values(),['all']);
 ui.nodes.qualitySource.value='saved';await ui.nodes.qualitySource.fire('change');assert.deepEqual(values(),['all','week:2023-08-07']);
});
test('partial older staged metadata lists only confirmed dates and explains manual date range',async()=>{
 const ui=mount({chooseWideXlsx:async()=>'/tmp/review.xlsx',nativeLegacyImportPreview:async()=>({reviewToken:'a'.repeat(64),reportCount:15,rowCount:46,conflicts:{},quality:{},sampleReports:[{kind:'day',start:'2024-02-03',rows:1}]}),nativePreviewQualityPage:async()=>({issues:[],total:0,counts:{},next_offset:null})});
 await ui.nodes.excelFile.click();ui.nodes.importWeek.value='2024-02-01';await ui.nodes.inspectFile.click();
 ui.nodes.qualitySource.value='pending';await ui.nodes.qualitySource.fire('change');await flush();
 assert.deepEqual(ui.nodes.qualityPeriod.children.map(o=>o.value),['all','day:2024-02-03']);assert.match(ui.nodes.qualityPeriodHint.textContent,/в полях «С» и «По»/);
});


test('import opening makes no calendar/list/quality reads; each history view loads only its own bounded query',async()=>{
 const calls=[];const ui=mount({managementReportWindow:async()=>{calls.push('reports');return {rows:[],total_rows:0};},managementReportSummary:async()=>{calls.push('summary');return {reports:0,rows:0,amount:null};},nativeReportYear:async({year})=>{calls.push('calendar');return reportCalendar(year);},unifiedQualityPage:async()=>{calls.push('quality');return {issues:[],total:0,counts:{}};}});
 await ui.view();ui.snapshot();await flush();assert.deepEqual(calls,[]);
 await ui.window.unifiedReports.openView('list');assert.deepEqual(calls,['reports','summary']);calls.length=0;
 await ui.window.unifiedReports.openView('calendar');assert.deepEqual(calls,['calendar']);calls.length=0;
 await ui.window.unifiedReports.openView('quality');assert.deepEqual(calls,['quality']);
});
test('a legacy folder rule resolves the same logical second sheet as native folder import',async()=>{
 let received;const ui=mount({chooseWideXlsx:async()=>'/excel/two.xlsx',nativeImportSheets:async()=>[{name:'Первый',component:'xl/first.xml'},{name:'Второй',component:'xl/second.xml'}],nativeImportFolderContext:async()=>({folder:'/excel',name:'two.xlsx',revision:1,nativeSignature:'sig',rule:{format:'legacy',type:'week',start:'2024-02-05',sheet:'Второй'}}),nativeLegacyImportPreview:async(_,options)=>{received=options;return {reviewToken:'a'.repeat(64),reportCount:1,conflicts:{},quality:{}};}});
 await ui.nodes.excelFile.click();assert.equal(ui.nodes.sheetSelect.value,'xl/second.xml');await ui.nodes.inspectFile.click();assert.equal(received.sheet,'xl/second.xml');assert.equal(received.kind,'week');assert.equal(received.start,'2024-02-05');
});
test('changing parameters clears displayed old numbers immediately, including while preview is pending',async()=>{
 const ui=mount({chooseWideXlsx:async()=>'/tmp/A.xlsx'});await ui.nodes.excelFile.click();await ui.nodes.inspectFile.click();assert.ok(ui.nodes.importPreview.children.length);
 await ui.nodes.importWeek.fire('change');assert.equal(ui.nodes.importPreview.children.length,0);assert.equal(ui.nodes.saveImport.disabled,true);
 let finish;ui.UI.api.nativeLegacyImportPreview=()=>new Promise(r=>finish=r);const pending=ui.nodes.inspectFile.click();await flush();await ui.nodes.importMonth.fire('change');finish({reviewToken:'b'.repeat(64),reportCount:99,quality:{},conflicts:{}});await pending;assert.equal(ui.nodes.importPreview.children.length,0);assert.equal(ui.nodes.saveImport.disabled,true);
});
test('daily rule action exists only for a checked file in connected folder',async()=>{
 for(const path of ['/outside/day.xlsx','/excel/day.xlsx']){const ui=mount({chooseWideXlsx:async()=>path,nativeImportFolderContext:async source=>source=== '/excel/day.xlsx'?{folder:'/excel',name:'day.xlsx',revision:1,nativeSignature:'sig',rule:null}:null,nativeSetRuleChecked:async()=>{},nativeWideImportPreview:async()=>({reviewToken:'a'.repeat(64),reportCount:1,quality:{},conflicts:{}})});await ui.nodes.excelFile.click();ui.nodes.importFormat.value='daily-wide';await ui.nodes.importFormat.fire('change');await ui.nodes.inspectFile.click();assert.equal(ui.nodes.saveDailyFolderRule.hidden,path.startsWith('/outside'));assert.equal(ui.nodes.sheetSelect.parentElement.hidden,true);assert.equal(ui.nodes.unifiedYearDetails,undefined);assert.equal(ui.nodes.dailyWideOptions.hidden,false);}
});
test('saved weekly and monthly imports open the report list and daily imports open analytics',async()=>{
 for(const kind of ['day','week','month']){
  const range={kind,from:'2024-02-05',to:'2024-03-03'},opened=[];
  const ui=mount({chooseWideXlsx:async()=>'/tmp/report.xlsx',
   nativeLegacyImportPreview:async()=>({reviewToken:'a'.repeat(64),reportCount:4,rowCount:4,quality:{},conflicts:{},periodRange:range})});
  ui.window.referenceFilters={openImportedPeriod:r=>opened.push(r)};
  ui.window.referenceDesktop={navigate:id=>opened.push(id)};
  await ui.nodes.excelFile.click();await ui.nodes.inspectFile.click();
  assert.match(text(ui.nodes.importPreview),/05\.02\.2024 — 03\.03\.2024/);
  await ui.nodes.saveImport.click();
  const buttons=ui.nodes.importPreview.querySelectorAll('button');
  const action=buttons.find(b=>b.textContent===(kind==='day'?'Открыть загруженный период':'Открыть список отчётов'));
  assert.ok(action,kind);
  await action.click();
  assert.deepEqual(opened,kind==='day'?[range,'s1']:[]);
  if(kind!=='day')assert.equal(ui.nodes.upload.querySelectorAll('button').find(b=>b.id==='unifiedUploadList').attrs['aria-pressed'],'true');
 }
});

test('saved report count wording remains grammatical for 1,2,5,11,21',async()=>{
 for(const reports of [1,2,5,11,21]){const ui=mount({chooseWideXlsx:async()=>'/tmp/count.xlsx',nativeLegacyImportApply:async()=>({reports,rows:reports,revision:2})});await ui.nodes.excelFile.click();await ui.nodes.inspectFile.click();await ui.nodes.saveImport.click();assert.match(ui.nodes.unifiedImportStatus.textContent,new RegExp('Сохранено отчётов: '+reports+' ·'));}
});

test('saved auto rule uses native format for daily and ordinary books through chooser and folder entry',async()=>{
 for(const dailyWide of [true,false])for(const entry of ['chooser','folder']){
  const calls=[],rule={format:'auto',type:'week',start:'2024-02-05',sheet:'Second'};
  const ui=mount({chooseFolder:async()=>null,chooseWideXlsx:async()=>'/excel/two.xlsx',list:async()=>({folder:'/excel',files:[],rules:{}}),nativeImportFolderContext:async()=>({folder:'/excel',name:'two.xlsx',revision:1,nativeSignature:'sig',rule}),nativeImportSheets:async(source,received)=>{calls.push({source,rule:received});return [{name:'First',component:'xl/first.xml',dailyWide:false},{name:'Second',component:'xl/second.xml',dailyWide}];},nativeLegacyImportPreview:async(_,options)=>{calls.push({format:'legacy',options});return {reviewToken:'a'.repeat(64),reportCount:1,quality:{},conflicts:{}};},nativeWideImportPreview:async(_,options)=>{calls.push({format:'daily-wide',options});return {reviewToken:'a'.repeat(64),reportCount:1,quality:{},conflicts:{}};}});
  if(entry==='chooser')await ui.nodes.excelFile.click();else await ui.window.unifiedReports.openSource('/excel/two.xlsx');
  assert.equal(calls[0].rule,rule);assert.equal(ui.nodes.importFormat.value,dailyWide?'daily-wide':'legacy');
  await ui.nodes.inspectFile.click();assert.equal(calls[1].format,dailyWide?'daily-wide':'legacy');
  if(dailyWide){assert.deepEqual(Array.from(calls[1].options.sheets),['Second']);assert.equal(calls[1].options.kind,'week');assert.equal(calls[1].options.year,null);}else{assert.equal(calls[1].options.sheet,'xl/second.xml');assert.equal(calls[1].options.kind,'week');assert.equal(calls[1].options.start,'2024-02-05');}
 }
});
test('auto-rule detection failure cannot silently choose legacy or retain an older review',async()=>{
 const ui=mount({chooseWideXlsx:async()=>'/excel/a.xlsx',nativeImportFolderContext:async()=>({folder:'/excel',name:'a.xlsx',revision:1,nativeSignature:'sig',rule:{format:'auto',type:'week',start:'2024-01-01',sheet:'Дни'}})});await ui.nodes.excelFile.click();assert.match(ui.nodes.unifiedImportStatus.textContent,/однозначно определить структуру/);assert.equal(ui.nodes.inspectFile.disabled,true);assert.equal(ui.nodes.saveImport.disabled,true);assert.equal(ui.nodes.importPreview.children.length,0);
});

test('a local workbook can be reviewed and saved when enumeration of the connected folder is unavailable',async()=>{
 const calls=[];
 const ui=mount({chooseWideXlsx:async()=>'/local/month.xlsx',
  list:async()=>{calls.push('folder list');throw Error('offline share');},
  nativeImportFolderContext:async path=>{assert.equal(path,'/local/month.xlsx');return null;},
  nativeLegacyImportApply:async()=>{calls.push('apply');return {reports:1,rows:1,revision:2};}});
 await ui.nodes.excelFile.click();await ui.nodes.inspectFile.click();
 assert.equal(ui.nodes.saveDailyFolderRule.hidden,true);
 assert.equal(ui.nodes.saveImport.disabled,false);
 await ui.nodes.saveImport.click();
 assert.deepEqual(calls,['apply']);
});

test('unresolved folder sheet stays open and requires an explicit choice before preview',async()=>{
 const sheets=[{name:'Current',component:'first.xml'},{name:'Other',component:'second.xml'}];
 for(const stale of ['', 'Old name']){
  const calls=[],ui=mount({chooseWideXlsx:async()=>'/folder/book.xlsx',
   nativeImportSheets:async()=>sheets,nativeImportFolderContext:async()=>({name:'book.xlsx',folder:'/folder',revision:1,
    nativeSignature:'sig',rule:{format:'legacy',type:'week',start:'2024-02-05',sheet:stale}}),
   nativeLegacyImportPreview:async(_path,opts)=>{calls.push(opts.sheet);return {reviewToken:'a'.repeat(64),reportCount:1,quality:{},conflicts:{}};}});
  await ui.nodes.excelFile.click();
  assert.equal(ui.nodes.excelFileStatus.textContent,'book.xlsx');
  assert.equal(ui.nodes.sheetSelect.value,'');assert.equal(ui.nodes.sheetSelect.disabled,false);
  await ui.nodes.inspectFile.click();assert.deepEqual(calls,[]);
  assert.equal(ui.nodes.saveImport.disabled,true);
  ui.nodes.sheetSelect.value='second.xml';await ui.nodes.sheetSelect.fire('change');await ui.nodes.inspectFile.click();
  assert.deepEqual(calls,['second.xml']);assert.equal(ui.nodes.saveImport.disabled,false);
 }
});

test('a renamed daily sheet can be reselected and its verified folder rule repaired',async()=>{
 const file={folder:String.raw`\\?\C:\Excel`,name:'quarter.xlsx',revision:8,nativeSignature:'reviewed',
  rule:{format:'daily-wide',type:'day',year:2024,sheets:['Old'],mappings:{Old:{workCol:0,headerRow:1,firstDayCol:2}}}};
 const previews=[],writes=[],ui=mount({chooseWideXlsx:async()=>String.raw`C:\Excel\quarter.xlsx`,
  nativeImportFolderContext:async()=>file,nativeImportSheets:async()=>[{name:'New',component:'new.xml'}],
  nativeWideImportPreview:async(_,opts)=>{previews.push(Array.from(opts.sheets));return {reviewToken:'a'.repeat(64),reportCount:1,quality:{},conflicts:{}};},
  nativeSetRuleChecked:async(...args)=>{writes.push(args);}});
 await ui.nodes.excelFile.click();
 assert.equal(ui.nodes.unifiedWideSheetMode.value,'selected');assert.equal(ui.nodes.unifiedWideSheet0.checked,false);
 assert.equal(ui.nodes.unifiedWideMapping.value,'');
 await ui.nodes.inspectFile.click();await ui.nodes.saveDailyFolderRule.click();
 assert.deepEqual(previews,[]);assert.deepEqual(writes,[]);
 ui.nodes.unifiedWideSheet0.checked=true;await ui.nodes.unifiedWideSheet0.fire('change');
 await ui.nodes.inspectFile.click();await ui.nodes.saveDailyFolderRule.click();
 assert.deepEqual(previews,[['New']]);assert.equal(writes.length,1);
 const [name,rule,revision,folder,signature]=writes[0];
 assert.deepEqual([name,revision,folder,signature],[file.name,file.revision,file.folder,file.nativeSignature]);
 assert.deepEqual(Array.from(rule.sheets),['New']);assert.equal(rule.mappings,undefined);
});

test('saving a rule after importing the same book uses the receipt revision and original signature',async()=>{
 const writes=[],file={folder:'/excel',name:'book.xlsx',revision:1,nativeSignature:'first-signature',rule:null};
 const ui=mount({chooseWideXlsx:async()=>'/excel/book.xlsx',nativeImportFolderContext:async()=>file,
  nativeWideImportPreview:async()=>({reviewToken:'a'.repeat(64),reportCount:1,quality:{},conflicts:{}}),
  nativeWideImportApply:async()=>({reports:1,rows:1,revision:2}),
  nativeSetRuleChecked:async(...args)=>{writes.push(args);}});
 await ui.nodes.excelFile.click();ui.nodes.importFormat.value='daily-wide';await ui.nodes.importFormat.fire('change');
 await ui.nodes.inspectFile.click();await ui.nodes.saveImport.click();
 await ui.nodes.inspectFile.click();await ui.nodes.saveDailyFolderRule.click();
 assert.equal(writes.length,1);assert.deepEqual(writes[0].slice(2),[2,'/excel','first-signature']);
});

const importReview={reviewToken:'b'.repeat(64),reportCount:2,rowCount:2,conflicts:{},quality:{}};
const changeImportField=async(ui,id,value)=>{
 ui.nodes[id].value=value;
 await ui.nodes[id].fire('change');
};

for(const context of ['sheet','first week','first month','type','format','column sets']){
 test('per-set dates are scoped to the reviewed layout when changing '+context,async()=>{
  const previews=[],writes=[];
  const ui=mount({chooseWideXlsx:async()=>'/tmp/book.xlsx',
   nativeImportSheets:async()=>[{name:'A',component:'a.xml'},{name:'B',component:'b.xml'}],
   nativeLegacyImportPreview:async(path,options)=>{previews.push(options);return importReview;},
   nativeLegacyImportApply:async(...args)=>{writes.push(args);return {revision:2,reports:2,rows:2};}});
  await ui.nodes.excelFile.click();
  await changeImportField(ui,'importType',context==='first month'?'month':'week');
  if(context==='first month')await changeImportField(ui,'importMonth','2024-01');
  const dates=()=>ui.nodes.importPeriodDates.querySelectorAll('input[data-ordinal]');
  await ui.nodes.inspectFile.click();
  dates()[1].value=context==='first month'?'2024-04-01':'2024-01-22';
  await dates()[1].fire('change');await ui.nodes.inspectFile.click();
  assert.deepEqual(Array.from(previews.at(-1).periodDates),['2024-01-01',dates()[1].value]);
  if(context==='sheet')await changeImportField(ui,'sheetSelect','b.xml');
  if(context==='first week')await changeImportField(ui,'importWeek','2024-02-05');
  if(context==='first month')await changeImportField(ui,'importMonth','2024-06');
  if(context==='type')await changeImportField(ui,'importType','day');
  if(context==='format'){
   await changeImportField(ui,'importFormat','daily-wide');
   await changeImportField(ui,'importFormat','legacy');
  }
  if(context==='column sets'){
   await changeImportField(ui,'importMappingMode','manual');
   const row=ui.nodes.importColumnMappings.children[0];
   for(const [key,value] of Object.entries({header_row:'1',work_col:'A',count_col:'B',amount_col:'C'})){
    const input=row.querySelector('[data-field="'+key+'"]');input.value=value;await input.fire('input');
   }
  }
  await ui.nodes.saveImport.click();assert.equal(writes.length,0);
  await ui.nodes.inspectFile.click();
  const reviewed=previews.at(-1);
  assert.equal(reviewed.periodDates,null);
  if(context==='sheet')assert.equal(reviewed.sheet,'b.xml');
  if(context==='first week')assert.deepEqual(dates().map(d=>d.value),['2024-02-05','2024-02-12']);
  if(context==='first month')assert.deepEqual(dates().map(d=>d.value),['2024-06-01','2024-07-01']);
  await ui.nodes.saveImport.click();assert.equal(writes.length,1);
  assert.deepEqual(writes[0].slice(0,3),['/tmp/book.xlsx',reviewed,importReview.reviewToken]);
 });
}

test('two daily rule saves update their row and use consecutive checked receipts with the original signature',async()=>{
 const file={name:'book.xlsx',nativeSignature:'sig',size:10,tooLarge:false};
 const preceding=Array.from({length:100},(_,i)=>({...file,name:i+'.xlsx'}));
 let revision=8,rule=null;const writes=[];
 const ui=mount({chooseWideXlsx:async()=>'/excel/book.xlsx',chooseFolder:async()=>null,
  list:async()=>({folder:'/excel',revision,files:[...preceding,file],rules:rule?{[file.name]:rule}:{}}),
  nativeImportFolderContext:async()=>({folder:'/excel',name:file.name,nativeSignature:file.nativeSignature,revision,rule}),
  nativeWideImportPreview:async()=>importReview,
  nativeSetRuleChecked:async(name,next,expected,folder,signature)=>{
   writes.push({name,year:next.year,expected,folder,signature});
   if(expected!==revision||signature!==file.nativeSignature)throw Error('stale selection');
   rule=next;return ++revision;
  }});
 ui.UI.revision=revision;
 await ui.startFolder();
 const rows=ui.nodes.sourceFolderRows;
 await rows.scrollWindow.go(2);
 assert.match(text(rows),/book\.xlsx.*Правило не задано/);
 await ui.nodes.excelFile.click();await changeImportField(ui,'importFormat','daily-wide');
 for(const year of [2024,2025]){
  await changeImportField(ui,'dailyYear',String(year));
  await ui.nodes.inspectFile.click();await ui.nodes.saveDailyFolderRule.click();
 }
 assert.deepEqual(writes.map(w=>[w.expected,w.year,w.folder,w.signature]),[[8,2024,'/excel','sig'],[9,2025,'/excel','sig']]);
 assert.equal(rule.year,2025);
 assert.match(text(rows),/book\.xlsx.*Есть правило/);
 ++revision;
 await changeImportField(ui,'dailyYear','2026');await ui.nodes.inspectFile.click();await ui.nodes.saveDailyFolderRule.click();
 assert.match(ui.nodes.unifiedImportStatus.textContent,/Правило не сохранено/);
 assert.equal(rule.year,2025);
});

test('advanced daily mappings round-trip a sheet name containing semicolons through inspection and rule save',async()=>{
 const name='I; 2; квартал';
 const mapping={headerRow:1,workCol:0,firstDayCol:1,totalCountCol:3,totalAmountCol:4};
 const rule={format:'daily-wide',type:'day',sheets:['I',name],mappings:{I:mapping,[name]:mapping}};
 const previews=[],writes=[];
 const ui=mount({chooseWideXlsx:async()=>'/excel/book.xlsx',
  nativeImportSheets:async()=>[{name:'I',component:'a.xml'},{name,component:'b.xml'},{name:'I; 2; A',component:'c.xml'}],
  nativeImportFolderContext:async()=>({name:'book.xlsx',folder:'/excel',revision:1,nativeSignature:'sig',rule}),
  nativeWideImportPreview:async(_path,options)=>{previews.push(options);return importReview;},
  nativeSetRuleChecked:async(_name,updated)=>{writes.push(updated);return 2;}});
 await ui.nodes.excelFile.click();await ui.nodes.inspectFile.click();
 assert.equal(previews.length,1,ui.nodes.unifiedImportStatus.textContent);
 assert.deepEqual(Object.keys(previews[0].mappings),['I',name]);
 assert.deepEqual(JSON.parse(JSON.stringify(previews[0].mappings[name])),{
  header_row:2,work_col:1,first_day_col:2,total_count_col:4,total_amount_col:5});
 await ui.nodes.saveDailyFolderRule.click();
 assert.deepEqual(JSON.parse(JSON.stringify(writes[0].mappings)),rule.mappings);
});

test('explicitly reopening a workbook reapplies its saved folder rule after an unsaved manual mapping',async()=>{
 for(const entry of ['picker','folder']){
  const inspected=[],source='/excel/book.xlsx',rule={format:'legacy',type:'week',sheet:'B',start:'2031-01-08'};
  const ui=mount({chooseWideXlsx:async()=>source,chooseFolder:async()=>null,list:async()=>({}),
   nativeImportFolderContext:async()=>({folder:'/excel',revision:1,name:'book.xlsx',nativeSignature:'sig',rule}),
   nativeImportSheets:async()=>[{name:'A',component:'a.xml'},{name:'B',component:'b.xml'}],
   nativeLegacyImportPreview:async(_path,options)=>{inspected.push(options);return importReview;}});
  await ui.nodes.excelFile.click();
  await changeImportField(ui,'importMappingMode','manual');
  const row=ui.nodes.importColumnMappings.children[0];
  for(const [key,value] of Object.entries({header_row:'2',work_col:'D',count_col:'E',amount_col:'F'})){
   const input=row.querySelector('[data-field="'+key+'"]');input.value=value;await input.fire('input');
  }
  await ui.nodes.inspectFile.click();
  await changeImportField(ui,'importWeek','2031-02-05');await ui.nodes.inspectFile.click();
  assert.equal(inspected.at(-1).mappings[0].work_col,4);
  ui.nodes.replaceExisting.checked=true;
  if(entry==='picker')await ui.nodes.excelFile.click();
  else await ui.window.unifiedReports.openSource(source);
  await ui.nodes.inspectFile.click();
  const reopened=inspected.at(-1);
  assert.equal(reopened.mappings,null);assert.equal(reopened.sheet,'b.xml');assert.equal(reopened.start,rule.start);
  assert.equal(ui.nodes.importMappingMode.value,'auto');assert.equal(ui.nodes.importColumnMappings.children.length,0);
  assert.equal(ui.nodes.replaceExisting.checked,false);
 }
});

test('manual blocks cannot reuse any column from a preceding set',async()=>{
 const seen=[];
 const ui=mount({chooseWideXlsx:async()=>'/xls/pay.xlsx',nativeLegacyImportPreview:async(_,o)=>{seen.push(o);return importReview;}});
 await ui.nodes.excelFile.click();await changeImportField(ui,'importMappingMode','manual');
 await ui.nodes.addImportMapping.click();
 const [first,second]=ui.nodes.importColumnMappings.children;
 for(const row of [first,second])for(const [field,value] of Object.entries({header_row:'1',work_col:'A',count_col:'B',amount_col:'C'}))
  row.querySelector('[data-field="'+field+'"]').value=value;
 await ui.nodes.inspectFile.click();assert.equal(seen.length,0);assert.match(ui.nodes.unifiedImportStatus.textContent,/Столбец A.*нескольких наборах/);
 second.querySelector('[data-field="work_col"]').value='D';second.querySelector('[data-field="count_col"]').value='E';
 await ui.nodes.inspectFile.click();assert.equal(seen.length,0);assert.match(ui.nodes.unifiedImportStatus.textContent,/Столбец C/);
 second.querySelector('[data-field="amount_col"]').value='F';await ui.nodes.inspectFile.click();assert.equal(seen.length,1);
});

test('refreshing a rule after an unrelated write preserves edits and rejects changes to the same source',async()=>{
 const rule={type:'day',format:'daily-wide',sheets:['Дни'],year:2025};
 const context={folder:'/excel',name:'book.xlsx',nativeSignature:'sig',revision:1,rule};
 const writes=[];
 const ui=mount({chooseWideXlsx:async()=>'/excel/book.xlsx',nativeImportFolderContext:async()=>structuredClone(context),
  nativeWideImportPreview:async()=>importReview,nativeSetRuleChecked:async(name,next,rev)=>{
   assert.equal(rev,context.revision);context.rule=next;writes.push(next);return ++context.revision;
  }});
 await ui.nodes.excelFile.click();await changeImportField(ui,'dailyYear','2026');
 ui.UI.revision=context.revision=2;
 await ui.nodes.inspectFile.click();await ui.nodes.saveDailyFolderRule.click();
 assert.equal(writes.length,1);assert.equal(writes[0].year,2026);
 context.rule={...context.rule,year:2027};ui.UI.revision=context.revision=4;
 await ui.nodes.inspectFile.click();await ui.nodes.saveDailyFolderRule.click();assert.equal(writes.length,1);
 assert.match(ui.nodes.unifiedImportStatus.textContent,/правило изменились.*Выберите файл заново/);
});

test('a newline in a worksheet name round-trips in the ordinary text editor for wide mappings',async()=>{
 const name='Апрель\nМай', mapping={headerRow:17,workCol:0,firstDayCol:1};
 const rule={type:'day',format:'daily-wide',sheets:[name],mappings:{[name]:mapping}};
 let preview,saved;
 const ui=mount({chooseWideXlsx:async()=>'/excel/book.xlsx',nativeImportSheets:async()=>[{name,component:'sheet.xml'}],
  nativeImportFolderContext:async()=>({folder:'/excel',name:'book.xlsx',nativeSignature:'sig',revision:1,rule}),
  nativeWideImportPreview:async(_,opt)=>{preview=opt;return importReview;},nativeSetRuleChecked:async(_,next)=>{saved=next;return 2;}});
 await ui.nodes.excelFile.click();
 assert.equal(ui.nodes.unifiedWideMapping.value.split('\n').length,1);
 await ui.nodes.inspectFile.click();await ui.nodes.saveDailyFolderRule.click();
 assert.equal(preview.mappings[name].header_row,18);
 assert.deepEqual(JSON.parse(JSON.stringify(saved.mappings)),{[name]:mapping});
});

test('all eligible sheets ignores a draft sequential period and restores it in selected mode',async()=>{
 const previews=[],ui=mount({chooseWideXlsx:async()=>'/tmp/days.xlsx',nativeWideImportPreview:async(_,options)=>{previews.push(options);return importReview;}});
 await ui.nodes.excelFile.click();await changeImportField(ui,'importFormat','daily-wide');
 await changeImportField(ui,'unifiedWidePeriod0','q2');
 await changeImportField(ui,'unifiedWideSheetMode','auto');await ui.nodes.inspectFile.click();
 assert.deepEqual(previews.map(o=>[Array.from(o.sheets),Object.keys(o.sequential_periods)]),[[[],[]]]);
 assert.equal(ui.nodes.saveImport.disabled,false);
 await changeImportField(ui,'unifiedWideSheetMode','selected');await ui.nodes.inspectFile.click();
 assert.equal(previews.length,1);assert.match(ui.nodes.unifiedImportStatus.textContent,/год/);
 await changeImportField(ui,'dailyYear','2024');await ui.nodes.inspectFile.click();
 assert.equal(previews[1].sequential_periods['Дни'].quarter,2);
});

test('duplicate manual daily mappings must be resolved before preview or saving',async()=>{
 const previews=[],ui=mount({chooseWideXlsx:async()=>'/tmp/days.xlsx',nativeWideImportPreview:async(_,options)=>{previews.push(options);return importReview;}});
 await ui.nodes.excelFile.click();await changeImportField(ui,'importFormat','daily-wide');
 ui.nodes.unifiedWideMapping.value='Дни; 1; A; B\nДни; 2; D; E';await ui.nodes.unifiedWideMapping.fire('input');
 await ui.nodes.inspectFile.click();assert.equal(previews.length,0);assert.equal(ui.nodes.saveImport.disabled,true);
 assert.match(ui.nodes.unifiedImportStatus.textContent,/Дни/);
 ui.nodes.unifiedWideMapping.value='Дни; 2; D; E';await ui.nodes.unifiedWideMapping.fire('input');await ui.nodes.inspectFile.click();
 assert.equal(previews[0].mappings['Дни'].work_col,4);
});

test('daily mappings must use a selected sheet and cannot silently ignore an amount total',async()=>{
 const previews=[],ui=mount({chooseWideXlsx:async()=>'/tmp/days.xlsx',
  nativeImportSheets:async()=>[{name:'A',component:'a.xml'},{name:'B',component:'b.xml'}],
  nativeWideImportPreview:async(_,options)=>{previews.push(options);return importReview;}});
 await ui.nodes.excelFile.click();await changeImportField(ui,'importFormat','daily-wide');
 ui.nodes.unifiedWideSheet0.checked=true;await ui.nodes.unifiedWideSheet0.fire('change');
 for(const [line,error] of [['B; 1; A; B',/Отметьте лист «B»/],['A; 1; A; B; ; F',/итогового количества/]]){
  ui.nodes.unifiedWideMapping.value=line;await ui.nodes.unifiedWideMapping.fire('input');await ui.nodes.inspectFile.click();
  assert.equal(previews.length,0);assert.match(ui.nodes.unifiedImportStatus.textContent,error);
 }
 ui.nodes.unifiedWideMapping.value='A; 1; A; B; E; F';await ui.nodes.unifiedWideMapping.fire('input');await ui.nodes.inspectFile.click();
 assert.equal(previews[0].mappings.A.total_amount_col,6);
});

test('manual preview of a connected ordinary workbook rechecks a changed folder rule',async()=>{
 let revision=1,previews=0;
 const ui=mount({chooseWideXlsx:async()=>'/excel/book.xlsx',nativeImportFolderContext:async()=>({
  name:'book.xlsx',folder:'/excel',nativeSignature:'one',revision,
  rule:{format:'legacy',type:'day',start:revision===1?'2024-01-01':'2024-02-01',sheet:'Дни'}}),
  nativeLegacyImportPreview:async()=>{previews++;return importReview;}});
 await ui.nodes.excelFile.click();
 revision=ui.UI.revision=2;
 await ui.nodes.inspectFile.click();
 assert.equal(previews,0);assert.equal(ui.nodes.saveImport.disabled,true);
 assert.match(ui.nodes.unifiedImportStatus.textContent,/Выберите файл заново/);
 await ui.nodes.excelFile.click();await ui.nodes.inspectFile.click();
 assert.equal(previews,1);assert.equal(ui.nodes.importWeek.value,'2024-02-01');
});

test('replacement consent belongs to the reviewed periods and is reset after a new preview',async()=>{
 const ui=mount({chooseWideXlsx:async()=>'/tmp/book.xlsx',nativeLegacyImportPreview:async()=>({...importReview,conflicts:{replacements:1}})});
 await ui.nodes.excelFile.click();await ui.nodes.inspectFile.click();
 ui.nodes.replaceExisting.checked=true;
 await changeImportField(ui,'importWeek','2024-04-21');await ui.nodes.inspectFile.click();
 assert.equal(ui.nodes.replaceExisting.checked,false);
});

test('rejected Excel limit clears the previous selection and explains the safe next step',async()=>{
 const cases=[
  ['ZIP preflight unsupported or oversized entry',/128 МиБ/],
  ['XLSX archive byte limit',/размер файла/i],
  ['xl/worksheets/sheet1.xml: cell coordinate limit',/строки или столбца/],
 ];
 for(const [error,hint] of cases){
  let reads=0,writes=0;
  const ui=mount({chooseWideXlsx:async()=>reads?'/a/second.xlsx':'/a/first.xlsx',
   nativeImportSheets:async()=>{if(reads++)throw Error(error);return [{name:'A',component:'sheet1.xml'}];},
   nativeLegacyImportApply:async()=>{writes++;}});
  await ui.nodes.excelFile.click();
  assert.match(ui.nodes.excelFileStatus.textContent,/first\.xlsx/);
  await ui.nodes.excelFile.click();
  const text=ui.nodes.unifiedImportStatus.textContent;
  assert.match(text,hint);
  assert.match(text,/Данные не записаны/);
  assert.doesNotMatch(text,/preflight|worksheets|\.xlsx|byte limit/);
  assert.equal(ui.nodes.inspectFile.disabled,true);
  assert.equal(ui.nodes.saveImport.disabled,true);
  assert.equal(ui.nodes.sheetSelect.children.length,0);
  assert.doesNotMatch(ui.nodes.excelFileStatus.textContent,/first\.xlsx/);
  assert.equal(writes,0);
 }
});

test('switching databases forgets the workbook and pending sheet selection even at an equal revision',async()=>{
 const choose=deferred();let previews=0;
 const ui=mount({chooseWideXlsx:async()=>'/a/book.xlsx',nativeImportSheets:()=>choose.promise,
  nativeLegacyImportPreview:async()=>{previews++;return importReview;}});
 const selection=ui.nodes.excelFile.click();await flush();
 ui.window.sharedWorkspace={state:{mode:'shared',folder:'B'}};
 ui.snapshot(null);ui.snapshot();choose.resolve([{name:'Старый лист',component:'old.xml'}]);await selection;
 await ui.nodes.inspectFile.click();assert.equal(previews,0);assert.equal(ui.nodes.inspectFile.disabled,true);assert.equal(ui.nodes.excelFile.disabled,false);
 assert.doesNotMatch(ui.nodes.excelFileStatus.textContent||'',/book\.xlsx/);
});

test('a pending native review cannot repopulate the form after a same-revision refresh',async()=>{
 const preview=deferred();const ui=mount({chooseWideXlsx:async()=>'/a/book.xlsx',nativeLegacyImportPreview:()=>preview.promise});
 await ui.nodes.excelFile.click();const pending=ui.nodes.inspectFile.click();await flush();
 ui.snapshot(null);ui.snapshot();preview.resolve(importReview);await pending;
 assert.equal(ui.nodes.saveImport.disabled,true);assert.match(ui.nodes.unifiedImportStatus.textContent,/изменились/);
});

test('each report period supports both layouts and keeps the selected kind in preview',async()=>{
 for(const kind of ['day','week','month']){
  const calls=[];
  const ui=mount({chooseWideXlsx:async()=>'/tmp/paired.xlsx',
   nativeImportSheets:async()=>[{name:'Работы',component:'sheet.xml',layout:'daily-wide'}],
   nativeWideImportPreview:async(_,options)=>{calls.push(['shared',options]);return importReview;},
   nativeLegacyImportPreview:async(_,options)=>{calls.push(['blocks',options]);return importReview;}});
  await ui.nodes.excelFile.click();
  assert.equal(ui.nodes.importFormat.value,'daily-wide');
  await changeImportField(ui,'importType',kind);
  assert.equal(ui.nodes.importType.disabled,false);
  await changeImportField(ui,kind==='month'?'importMonth':'importWeek',kind==='month'?'2024-02':'2024-02-01');
  await ui.nodes.inspectFile.click();
  await changeImportField(ui,'importFormat','legacy');
  assert.equal(ui.nodes.saveImport.disabled,true);
  await ui.nodes.inspectFile.click();
  assert.deepEqual(calls.map(([layout,options])=>[layout,options.kind,options.start]),[
   ['shared',kind,'2024-02-01'],['blocks',kind,'2024-02-01']]);
 }
});

test('ambiguous or mixed Excel layouts require an explicit choice and allow manual override',async()=>{
 for(const layouts of [[null],['legacy','daily-wide']]){
  const ui=mount({chooseWideXlsx:async()=>'/tmp/ambiguous.xlsx',
   nativeImportSheets:async()=>layouts.map((layout,i)=>({name:'Лист '+i,component:'sheet'+i,layout}))});
  await ui.nodes.excelFile.click();
  assert.equal(ui.nodes.importFormat.value,'');assert.equal(ui.nodes.inspectFile.disabled,true);
  const [sharedNames,repeatedNames]=ui.nodes.importLayoutChoices.children;
  assert.equal(sharedNames.attrs['aria-pressed'],'false');
  await repeatedNames.click();
  assert.equal(repeatedNames.attrs['aria-pressed'],'true');
  assert.equal(ui.nodes.inspectFile.disabled,false);
  await ui.nodes.inspectFile.click();assert.equal(ui.nodes.saveImport.disabled,false);
  await repeatedNames.click();assert.equal(ui.nodes.saveImport.disabled,false);
  await sharedNames.click();
  assert.equal(repeatedNames.attrs['aria-pressed'],'false');
  assert.equal(sharedNames.attrs['aria-pressed'],'true');
  assert.equal(ui.nodes.saveImport.disabled,true);
 }
});

test('a classic multi-sheet daily calendar supersedes the ordinary branch of a saved auto rule',async()=>{
 const rule={format:'auto',type:'week',start:'2031-01-08',sheet:'Second'},calls=[];
 const ui=mount({chooseWideXlsx:async()=>'/tmp/quarters.xlsx',
  nativeImportFolderContext:async()=>({folder:'/tmp',name:'quarters.xlsx',revision:1,nativeSignature:'current',rule}),nativeImportSheets:async()=>['Q1','Q2','Q3','Q4'].map(name=>({name,component:name+'.xml',layout:'daily-wide',dailyWide:true,classicDaily:true})),
  nativeWideImportPreview:async(_,options)=>{calls.push(options);return importReview;}});
 await ui.nodes.excelFile.click();
 assert.equal(ui.nodes.importFormat.value,'daily-wide');assert.equal(ui.nodes.importType.value,'day');
 await ui.nodes.inspectFile.click();
 assert.equal(calls[0].kind,'day');assert.equal(calls[0].start,null);assert.deepEqual(Array.from(calls[0].sheets),[]);
});

test('upload advances from source to review, labels the reviewed destination and invalidates edited input',async()=>{
 for(const mode of ['personal','shared']){
  const ui=mount({chooseWideXlsx:async()=>'/tmp/review.xlsx',nativeImportSheets:async()=>[
   {name:'Дни',component:'sheet.xml',layout:null}
  ]});
  ui.window.sharedWorkspace={state:{mode,folder:mode==='shared'?'Shared':null,available:true,pending:false,workspace_token:mode}};
  ui.snapshot();
  assert.equal(ui.nodes.uploadStep.children[0].attrs['aria-current'],'step');
  assert.equal(ui.nodes.inspectFileHint.textContent,'Сначала выберите файл.');
  await ui.nodes.excelFile.click();
  assert.equal(ui.nodes.uploadStep.children[1].attrs['aria-current'],'step');
  ui.nodes.importFormat.value='legacy';await ui.nodes.importFormat.fire('change');
  assert.equal(ui.nodes.uploadStep.children[2].attrs['aria-current'],'step');
  ui.nodes.importWeek.value='2024-01-01';await ui.nodes.importWeek.fire('change');
  ui.snapshot();
  assert.doesNotMatch(ui.nodes.unifiedImportStatus.textContent,/заново|новую проверку/);
  await ui.nodes.inspectFile.click();
  assert.equal(ui.nodes.uploadStep.children[3].attrs['aria-current'],'step');
  assert.equal(ui.nodes.saveImport.textContent,mode==='shared'?'Сохранить в общую базу':'Сохранить в личную базу');
  await ui.nodes.importWeek.fire('change');
  assert.equal(ui.nodes.saveImport.disabled,true);
  assert.match(ui.nodes.unifiedImportStatus.textContent,/заново/);
 }
});

test('report list formats date boundaries and opens warnings for only the selected report',async()=>{
 const dates=[['2026-10-19','2026-10-25'],['2026-10-26','2026-11-01'],['2026-12-28','2027-01-03']];
 let mixedTypes=false;
 const queries=[],ui=mount({
  managementReportWindow:async()=>({rows:dates.map(([start,end],i)=>({id:'r'+i,start,end,report_type:mixedTypes&&i===1?'day':'week',warnings:i?0:4,source_name:'book.xlsx'})),total_rows:3}),
  unifiedQualityPage:async(_rev,query)=>{queries.push(query);return {issues:[],total:0,counts:{}};}
 });
 await ui.window.unifiedReports.openView('list');
 const table=ui.nodes.reports.children[0].children[0],body=table.children.at(-1),rows=body.children.filter(row=>row.className==='report-record');
 assert.deepEqual(rows.map(row=>row.querySelectorAll('*').find(n=>n.tag==='strong').textContent),[
  '19–25 октября 2026','26 октября – 1 ноября 2026','28 декабря 2026 – 3 января 2027']);
 assert.match(ui.nodes.unifiedReportsPage.textContent,/Показаны все 3 отчёта/);
 const link=rows[0].querySelectorAll('button').find(n=>n.textContent==='4 замечания');
 assert.ok(link);
 const expanded=body.children[1];
 assert.equal(expanded.className,'report-details-row');
 assert.equal(rows[0].querySelectorAll('*').find(node=>node.attrs['aria-controls']).attrs['aria-controls'],expanded.children[0].children[0].id);
 assert.match(text(expanded),/Excel: book\.xlsx/);
 const open=rows[1].querySelectorAll('button').find(n=>n.textContent==='Открыть');
 assert.ok(open);
 assert.equal(open.attrs['aria-controls'],body.children[3].children[0].children[0].id);
 assert.deepEqual(body.children[3].querySelectorAll('button').map(n=>n.textContent),['Контроль качества']);
 await link.click();await flush();
 assert.equal(queries.at(-1).report_id,'r0');assert.equal(queries.at(-1).source,'book.xlsx');
 assert.equal(ui.nodes.unifiedUploadQuality.attrs['aria-pressed'],'true');
 ui.nodes.qualitySearch.value='manual';await ui.nodes.qualitySearch.fire('input');
 await ui.nodes.qualityUnlink.click();await flush();
 const latest=queries.at(-1);
 assert.equal(latest.report_id,undefined);assert.equal(latest.source,null);
 assert.equal(latest.from,null);assert.equal(latest.to,null);assert.equal(latest.search,'manual');
 await link.click();await flush();
 ui.nodes.qualityReportSource.value='custom.xlsx';await ui.nodes.qualityReportSource.fire('input');await ui.nodes.qualityReportSource.fire('keydown',{key:'Enter'});await flush();
 assert.equal(queries.at(-1).source,'custom.xlsx');assert.equal(queries.at(-1).from,null);assert.equal(queries.at(-1).report_id,undefined);
 mixedTypes=true;
 await ui.window.unifiedReports.openView('list');
 const mixed=ui.nodes.reports.querySelectorAll('*').filter(n=>n.tag==='strong');
 assert.match(mixed[0].textContent,/^Неделя · /);
 assert.match(mixed[1].textContent,/^День · /);
});
test('quality shows single, multiple and unassigned issues immediately in one table',async()=>{
 const issue={report_id:'r1',period_start:'2026-11-23',period_end:'2026-11-23',kind:'invalid',reason:'Проверка'};
 let result={issues:[issue],total:1,counts:{invalid:1}};
 const ui=mount({unifiedQualityPage:async()=>result});
 await ui.window.unifiedReports.openView('quality');
 assert.equal(ui.nodes.qualitySummary.textContent,'Найдено 1 замечание в 1 отчёте');
 assert.equal(ui.nodes.qualityTable.children.length,1);
 assert.match(text(ui.nodes.qualityTable),/23\.11\.2026/);
 result={issues:[issue],total:51,counts:{invalid:51}};
 await ui.window.unifiedReports.openView('quality');
 assert.equal(ui.nodes.qualityTable.children.length,1);
 const another={...issue,report_id:'r2',period_start:'2026-11-24',period_end:'2026-11-24'};
 result={issues:[issue,another],total:2,counts:{invalid:2}};
 await ui.window.unifiedReports.openView('quality');
 assert.equal(ui.nodes.qualitySummary.textContent,'Найдено 2 замечания в 2 отчётах');
 assert.equal(ui.nodes.qualityTable.children.length,1);
 assert.match(text(ui.nodes.qualityTable),/23\.11\.2026.*24\.11\.2026/);
 result={issues:[issue,another,{kind:'warning',reason:'Нет связи',sheet:'Лист',source_row:14,cells:['A14']}],total:3,counts:{invalid:2,warning:1}};
 await ui.window.unifiedReports.openView('quality');
 assert.equal(ui.nodes.qualityTable.children.length,1);
 assert.match(text(ui.nodes.qualityTable),/23\.11\.2026.*24\.11\.2026.*A14.*Нет связи/);
});

test('keyboard focus moves through report cells with one table tab stop',async()=>{
 const report={id:'r1',start:'2031-02-12',end:'2031-02-12',report_type:'day',rows:2,warnings:0,organizations:1};
 const row={work:'Work',organization:'A',count:1,amount:0};
 const ui=mount({
  managementReportWindow:async()=>({rows:[report],total_rows:1}),
  managementReportSummary:async()=>({reports:1}),
  managementReportRowsWindow:async()=>({rows:[row,row],total_rows:2})
 });
 await ui.window.unifiedReports.openView('list');
 await ui.nodes.reports.querySelectorAll('button').find(node=>node.textContent==='Открыть').click();
 const body=ui.nodes.unifiedReportRows.querySelectorAll('*').find(node=>node.tag==='tbody');
 const [first,second]=body.children.map(item=>item.children);
 const tabStops=()=>[...first,...second].filter(cell=>cell.tabIndex===0);
 assert.deepEqual(tabStops(),[first[0]]);
 for(const [target,key,next] of [
  [first[0],'ArrowRight',first[1]],
  [first[1],'ArrowDown',second[1]],
  [second[1],'End',second[4]],
  [second[4],'Home',second[0]],
  [second[0],'ArrowUp',first[0]]
 ]){
  let prevented=false;
  await body.fire('keydown',{target,key,preventDefault(){prevented=true;}});
  assert.equal(prevented,true);
  assert.equal(next.focused,true);
  assert.deepEqual(tabStops(),[next]);
 }
 let prevented=false;
 await body.fire('keydown',{target:first[0],key:'Tab',preventDefault(){prevented=true;}});
 assert.equal(prevented,false);
 await body.fire('focusin',{target:second[4]});
 assert.deepEqual(tabStops(),[second[4]]);
});

test('report rows load lazily and render missing amounts separately from zero',async()=>{
 const calls=[];
 const report={id:'r1',start:'2031-02-12',end:'2031-02-12',report_type:'day',rows:2,warnings:1,organizations:1};
 const ui=mount({
  managementReportWindow:async()=>({rows:[report],total_rows:1}),
  managementReportSummary:async()=>({reports:1}),
  managementReportRowsWindow:async(...args)=>{
   calls.push(args);
   return {total_rows:2,rows:[
    {work:'Гарантийная проверка',organization:'АВТО',count:1,amount:0},
    {work:'Обслуживание',organization:'АВТО',count:6,amount:null},
   ]};
  },
 });
 await ui.window.unifiedReports.openView('list');
 assert.equal(calls.length,0);
 const open=ui.nodes.reports.querySelectorAll('button').find(node=>node.textContent==='Открыть');
 await open.click();
 assert.deepEqual(calls,[[1,'r1',0,50]]);
 assert.equal(ui.nodes.unifiedSavedReports.hidden,true);
 const workRows=ui.nodes.unifiedReportRows.querySelectorAll('*').filter(node=>node.tag==='tr').slice(1);
 assert.match(text(workRows[0]),/Гарантийная проверка.* 0 —/);
 assert.match(text(workRows[1]),/Обслуживание.* 6 —\s+Сумма отсутствует/);
 assert.equal(ui.window.unifiedReports.closeReportRows(),true);
 assert.equal(ui.nodes.unifiedSavedReports.hidden,false);
 assert.equal(ui.nodes.unifiedReportRows.hidden,true);
 assert.equal(open.focused,true);
 assert.equal(calls.length,1);
});

test('report details seek from the last or first row of the visible neighboring page',async()=>{
 const calls=[];
 const report={id:'r1',start:'2031-02-12',end:'2031-02-12',report_type:'day',rows:101,warnings:0,organizations:1};
 const ui=mount({
  managementReportWindow:async()=>({rows:[report],total_rows:1}),
  managementReportSummary:async()=>({reports:1}),
  managementReportRowsWindow:async(...args)=>{
   calls.push(JSON.parse(JSON.stringify(args)));
   const offset=args[2]*50;
   const count=Math.min(50,101-offset);
   return {total_rows:101,rows:Array.from({length:count},(_,index)=>({
    row_index:(offset+index)*2,work:'Work',organization:'A',count:1,amount:0
   }))};
  },
 });
 await ui.window.unifiedReports.openView('list');
 await ui.nodes.reports.querySelectorAll('button').find(node=>node.textContent==='Открыть').click();
 const button=label=>ui.nodes.unifiedReportRows.querySelectorAll('button').find(node=>node.textContent===label);
 await button('Следующая →').click();
 await button('Следующая →').click();
 await button('← Предыдущая').click();
 await button('← Предыдущая').click();
 assert.deepEqual(calls,[
  [1,'r1',0,50],[1,'r1',1,50,{after:98}],[1,'r1',2,50,{after:198}],
  [1,'r1',1,50,{before:200}],[1,'r1',0,50,{before:100}]
 ]);
});

test('daily replacement shows source-local reductions beyond sampled days and rejects incomplete review',async()=>{
 const calls=[];
 const result={reviewToken:'b'.repeat(128),source:{id:'a',name:'Источник А'},reportCount:15,
  replacementCount:1,changedCount:1,otherSourceCount:0,quality:{},
  sampleDays:[{day:'2024-01-01',replaces:true,previousAmount:100,sourceAmount:130,combinedAmount:190}],
  workReductions:{'2024-01-15':{'Север':{Gone:[1,0],Less:[3,1]}}}};
 const ui=mount({chooseWideXlsx:async()=>'/tmp/parts.xlsx',nativePartsImportSources:async()=>[result.source],
  nativePartsImportPreview:async()=>result,nativePartsImportApply:async()=>calls.push('apply')});
 ui.window.sharedWorkspace={state:{mode:'shared',folder:'/tmp/local',available:true,pending:false,report_parts:true,workspace_token:'parts',generation:2}};
 ui.snapshot();
 const n=ui.nodes;
 await n.excelFile.click();n.importFormat.value='legacy';await n.importFormat.fire('change');await flush();
 n.importType.value='day';await n.importType.fire('change');n.importWeek.value='2024-01-01';
 await choosePart(n.f32ImportSource,'a');
 await n.inspectFile.click();
 assert.match(text(n.importPreview),/15\.01\.2024.*Север.*Gone.*1.*0.*Less.*3.*1/);
 assert.match(text(n.importPreview),/Источник А/);
 assert.equal(n.saveImport.disabled,false);
 result.workReductions={'2024-01-15':{}};
 await n.inspectFile.click();
 assert.doesNotMatch(text(n.importPreview),/Gone/);
 assert.match(text(n.importPreview),/не уменьшится/);
 for(const invalid of [undefined,{}, {'2024-01-15':{'Север':{Gone:[1,1]}}}]){
  result.workReductions=invalid;await n.inspectFile.click();
  assert.equal(n.saveImport.disabled,true);
  assert.match(n.unifiedImportStatus.textContent,/непол|не удалось/i);
 }
 assert.equal(calls.length,0);
});

test('joint consent covers unsampled days, distinguishes matches and rejects incomplete detail',async()=>{
 const result={reviewToken:'d'.repeat(128),source:{id:'a',name:'Север'},otherSource:{id:'b',name:'Юг'},
  reportCount:15,changedCount:2,replacementCount:0,otherSourceCount:2,quality:{},workReductions:{},
  sampleDays:[{day:'2024-01-01',replaces:false,sourceAmount:20,combinedAmount:20}],
  jointDays:{'2024-01-14':{manualColumns:false,matchingFileOrData:true,replaces:false},
   '2024-01-15':{manualColumns:true,matchingFileOrData:false,replaces:false}}};
 const ui=mount({chooseWideXlsx:async()=>'/tmp/parts.xlsx',nativePartsImportSources:async()=>[result.source,result.otherSource],
  nativePartsImportPreview:async()=>result});
 ui.window.sharedWorkspace={state:{mode:'shared',available:true,pending:false,report_parts:true,workspace_token:'parts',generation:2}};
 ui.snapshot();
 const n=ui.nodes;
 await n.excelFile.click();n.importFormat.value='legacy';await n.importFormat.fire('change');await flush();
 n.importType.value='day';await n.importType.fire('change');n.importWeek.value='2024-01-01';
 await choosePart(n.f32ImportSource,'a');await n.inspectFile.click();
 assert.match(text(n.importPreview),/Север.*Юг.*совпадает файл или вклад за день.*14\.01\.2024.*вручную.*15\.01\.2024/);
 assert.equal(n.saveImport.disabled,false);
 n.f32ImportOtherSource.checked=true;
 delete result.jointDays['2024-01-15'];await n.inspectFile.click();
 assert.equal(n.saveImport.disabled,true);
 assert.equal(n.f32ImportOtherSource.checked,false);
 assert.match(n.unifiedImportStatus.textContent,/полный список дат/);
});

test('daily F-32 uses the reviewed source and ordinary weeks keep their existing command',async()=>{
 const calls=[];let conflict=false;
 const ui=mount({chooseWideXlsx:async()=>'/tmp/parts.xlsx',
  nativePartsImportSources:async()=>[{id:'a',name:'Подрядчик'},{id:'b',name:'Собственные работы'}],
  nativePartsImportPreview:async args=>{
   if(conflict)throw Error('2024-01-01: дневной отчёт без источника');
   calls.push(['preview',args]);
   return {reviewToken:'c'.repeat(128),source:{id:args.sourceId,name:'Подрядчик'},reportCount:1,
    replacementCount:1,changedCount:1,otherSourceCount:1,quality:{},
    otherSource:{id:'b',name:'Собственные работы'},
    jointDays:{'2024-01-01':{manualColumns:true,matchingFileOrData:false,replaces:true}},
    workReductions:{'2024-01-01':{}},sampleDays:[{day:'2024-01-01',replaces:true,previousAmount:100,sourceAmount:130,combinedAmount:190}]};
  },nativePartsImportApply:async args=>{calls.push(['apply',args]);return {source:{id:'a',name:'Подрядчик'},changedCount:1};},
  nativeLegacyImportPreview:async (source,options)=>{calls.push(['ordinary',options.kind]);return {reviewToken:'a'.repeat(64),reportCount:1,rowCount:2};}});
 ui.window.sharedWorkspace={state:{mode:'shared',folder:'/tmp/shared',available:true,pending:false,report_parts:true,workspace_token:'parts',generation:2}};
 ui.snapshot();
 await ui.nodes.excelFile.click();ui.nodes.importFormat.value='legacy';await ui.nodes.importFormat.fire('change');await flush();
 ui.nodes.importType.value='day';await ui.nodes.importType.fire('change');ui.nodes.importWeek.value='2024-01-01';
 const source=ui.nodes.f32ImportSource;
 assert.deepEqual(partNames(source),['Подрядчик','Собственные работы']);
 await choosePart(source,'a');
 conflict=true;await ui.nodes.inspectFile.click();
 assert.match(ui.nodes.unifiedImportStatus.textContent,/без источника/);assert.equal(ui.nodes.saveImport.disabled,true);
 conflict=false;await ui.nodes.inspectFile.click();
 assert.match(text(ui.nodes.importPreview),/100.*130.*190/);
 assert.match(text(ui.nodes.importPreview),/Собственные работы.*Замена.*столбцы выбраны вручную.*01\.01\.2024/);
 assert.doesNotMatch(text(ui.nodes.importPreview),/Тот же Excel|совпадает файл/);
 assert.equal(ui.nodes.f32ImportOtherSource.checked,false);
 ui.nodes.f32ImportOtherSource.checked=true;
 await choosePart(source,'b');assert.equal(ui.nodes.saveImport.disabled,true);
 await choosePart(source,'a');await ui.nodes.inspectFile.click();
 assert.equal(ui.nodes.f32ImportOtherSource.checked,false);
 ui.nodes.f32ImportOtherSource.checked=true;await ui.nodes.saveImport.click();
 assert.equal(calls.filter(([kind])=>kind==='apply').length,0);
 ui.nodes.f32ImportOtherSource.checked=false;
 ui.nodes.replaceExisting.checked=true;await ui.nodes.saveImport.click();assert.equal(calls.filter(([kind])=>kind==='apply').length,0);
 ui.nodes.f32ImportOtherSource.checked=true;
 const saving=ui.nodes.saveImport.click();
 await ui.nodes.excelImportDialog.querySelectorAll('button').find(b=>b.textContent==='Проверить и сохранить').click();
 await saving;
 const applied=calls.find(([kind])=>kind==='apply')[1];
 assert.equal(applied.sourceId,'a');assert.equal(applied.reviewToken,'c'.repeat(128));
 assert.equal(applied.confirmation.replacePart,true);assert.equal(applied.confirmation.acceptOtherSource,true);
 ui.nodes.importType.value='week';await ui.nodes.importType.fire('change');await ui.nodes.inspectFile.click();
 assert.deepEqual(calls.at(-1),['ordinary','week']);assert.equal(source.parentElement.hidden,true);
});

test('personal capabilities enable cancellable daily Excel and preserve the period and v4 paths',async(t)=>{
 for(const capability of ['personal_excel','diagnostic_personal_excel'])await t.test(capability,async()=>{
  const calls=[];
  const ui=mount({
   chooseWideXlsx:async()=>'/tmp/fixture.xlsx',
   nativePartsImportSources:async()=>[{id:'a',name:'Источник А'}],
   nativePartsImportPreview:(_args,signal)=>new Promise((resolve,reject)=>{
    calls.push('personal');
    signal.addEventListener('abort',()=>reject(Error('Import cancelled before commit.')),{once:true});
   }),
   nativeLegacyImportPreview:async(_source,options)=>{
    calls.push(options.kind);return {reviewToken:'a'.repeat(64),reportCount:1,rowCount:2};
   }
  });
  ui.window.sharedWorkspace={state:{mode:'personal',available:true,pending:false,report_parts:false,[capability]:true,workspace_token:'fixture',generation:null}};
  ui.snapshot();
  await ui.nodes.excelFile.click();
  ui.nodes.importFormat.value='legacy';await ui.nodes.importFormat.fire('change');await flush();
  const source=ui.nodes.f32ImportSource;
  assert.equal(source.parentElement.hidden,false);
  await choosePart(source,'a');
  const preview=ui.nodes.inspectFile.click();
  await flush();
  assert.equal(ui.nodes.cancelPersonalExcel.hidden,false);
  await ui.nodes.cancelPersonalExcel.click();
  await preview;
  assert.match(ui.nodes.unifiedImportStatus.textContent,/Проверка отменена/);
  assert.equal(ui.nodes.saveImport.disabled,true);
  assert.equal(ui.nodes.cancelPersonalExcel.hidden,true);

  ui.nodes.importType.value='week';await ui.nodes.importType.fire('change');await ui.nodes.inspectFile.click();
  assert.equal(source.parentElement.hidden,true);
  ui.nodes.importType.value='month';ui.nodes.importMonth.value='2024-01';
  await ui.nodes.importType.fire('change');await ui.nodes.inspectFile.click();
  assert.equal(source.parentElement.hidden,true);
  ui.window.sharedWorkspace.state={...ui.window.sharedWorkspace.state,[capability]:false};
  ui.nodes.importType.value='day';await ui.nodes.importType.fire('change');await ui.nodes.inspectFile.click();
  assert.equal(source.parentElement.hidden,true);
  assert.deepEqual(calls,['personal','week','month','day']);
 });
});

test('personal import refreshes names for the same ID at a new revision and drops replies from the prior workspace',async()=>{
 let sources=[{id:'a',name:'Первый'},{id:'b',name:'Второй'}], defer=false;
 const pending=[];
 const ui=mount({
  chooseWideXlsx:async()=>'/tmp/personal.xlsx',
  nativePartsImportSources:async token=>defer&&token==='personal'
   ?new Promise(resolve=>{pending.push({revision:ui.window.unifiedUI.revision,resolve});})
   :sources,
  nativePartsImportPreview:async args=>({
   reviewToken:'c'.repeat(128),source:{id:args.sourceId,name:'Первый'},reportCount:1,quality:{},sampleDays:[]
  })
 });
 const person={mode:'personal',workspace_token:'personal',available:true,pending:false,diagnostic_personal_excel:true};
 ui.window.sharedWorkspace={state:person};
 ui.nodes.importType.value='day';
 ui.snapshot();
 await ui.nodes.excelFile.click();
 ui.nodes.importFormat.value='legacy';
 await ui.nodes.importFormat.fire('change');
 ui.nodes.importWeek.value='2024-01-06';
 await flush();
 const select=ui.nodes.f32ImportSource;
 await choosePart(select,'a');
 await ui.nodes.inspectFile.click();
 assert.equal(ui.nodes.saveImport.disabled,false);

 defer=true;
 await ui.window.unifiedUI.refresh();
 await ui.window.unifiedUI.refresh();
 assert.deepEqual(pending.map(request=>request.revision),[2,3]);
 pending[1].resolve([{id:'a',name:'Новый'},{id:'b',name:'Второй'}]);
 await flush();
 assert.equal(selectedPart(select),'a');
 assert.deepEqual(partNames(select),['Новый','Второй']);
 pending[0].resolve([{id:'a',name:'Устаревшее имя'}]);
 await flush();
 assert.equal(selectedPart(select),'a');
 assert.deepEqual(partNames(select),['Новый','Второй']);
 assert.equal(ui.nodes.saveImport.disabled,true);
 assert.equal(text(ui.nodes.importPreview),'');

 await ui.window.unifiedUI.refresh();
 pending[2].resolve([{id:'b',name:'Второй'}]);
 await flush();
 assert.equal(selectedPart(select),'');
 await ui.window.unifiedUI.refresh();
 pending[3].resolve([{id:'a',name:'Вернулся'},{id:'b',name:'Второй'}]);
 await flush();
 assert.equal(selectedPart(select),'');

 await choosePart(select,'a');
 await ui.window.unifiedUI.refresh();
 assert.equal(pending[4].revision,6);
 ui.window.sharedWorkspace.state={mode:'shared',folder:'/tmp/shared',workspace_token:'shared',available:true,pending:false,report_parts:true,generation:1};
 sources=[{id:'a',name:'Общая А'},{id:'shared-b',name:'Общая Б'}];
 ui.snapshot();
 await flush();
 pending[4].resolve([{id:'a',name:'Поздний личный ответ'}]);
 await flush();
 assert.equal(selectedPart(select),'');
 assert.deepEqual(partNames(select),['Общая А','Общая Б']);
});

async function directExcel({apply,preview,confirm,personal=false,period=false,wide=false,select=true,periodPlan={}}={}){
 const a={id:'a',name:'Первый'},b={id:'b',name:'Второй'};
 const state={mode:personal?'personal':'shared',folder:personal?null:'lab',personal_excel:personal,
  available:true,pending:false,report_parts:!personal,workspace_token:'here',generation:2};
 const review={source:a,sourceName:'day.xlsx',reviewToken:'c'.repeat(128),revision:1,
  reportCount:1,changedCount:1,replacementCount:1,otherSourceCount:1,otherSource:b,quality:{},
  jointDays:{'2024-02-01':{manualColumns:true,matchingFileOrData:false,replaces:true}},
  workReductions:{'2024-02-01':{}},sampleDays:[{day:'2024-02-01',replaces:true,previousAmount:100,sourceAmount:130,combinedAmount:190}]};
 const calls={apply:0,confirm:0,sync:0,refresh:0};
 let sent;
 const send=async args=>{
  calls.apply++;
  sent=args;
  return apply?apply(review,args):{...review};
 };
 const ui=mount({chooseWideXlsx:async()=>'/fixture/day.xlsx',nativePartsImportSources:async()=>[a,b],
  nativePartsImportPreview:async()=>preview?preview(review):review,nativePartsImportApply:send,
  [wide?'nativeWideImportPreview':'nativeLegacyImportPreview']:async()=>({reviewToken:'a'.repeat(64),revision:1,reportCount:1,rowCount:2,
   conflicts:{new_reports:1,replacements:0},quality:{},sampleReports:[],...periodPlan}),
  [wide?'nativeWideImportApply':'nativeLegacyImportApply']:(_source,_options,reviewToken,confirmation)=>send({reviewToken,confirmation}),
  sharedSync:()=>{calls.sync++;}});
 ui.window.sharedWorkspace={state,sync:()=>{calls.sync++;}};
 const answer=message=>{calls.confirm++;return confirm?confirm(ui,message):true;};
 if(period)ui.window.confirm=answer;
 else {ui.UI.answerExcel=answer;ui.window.confirm=()=>assert.fail('A/B opened a native message box');}
 ui.UI.refresh=async()=>{calls.refresh++;ui.snapshot();};
 ui.snapshot();const n=ui.nodes;
 await n.excelFile.click();n.importFormat.value=wide?'daily-wide':'legacy';await n.importFormat.fire('change');await flush();
 if(wide)n.dailyYear.value='2024';
 n.importType.value=period?'week':'day';await n.importType.fire('change');n.importWeek.value='2024-02-01';
 if(select&&!period){await choosePart(n.f32ImportSource,'a');}
 const inspect=async()=>{await n.inspectFile.click();await flush();};
 const save=async()=>{n.replaceExisting.checked=n.f32ImportOtherSource.checked=true;await n.saveImport.click();await flush();
  if(!period&&calls.apply){
   assert.equal(sent.reviewToken,review.reviewToken);assert.equal(sent.sourceId,'a');
   assert.equal(sent.confirmation.replacePart,true);assert.equal(sent.confirmation.acceptOtherSource,true);
  }
 };
 await inspect();
 return {ui,n,state,calls,save,inspect,status:()=>n.unifiedImportStatus.textContent};
}
test('A/B consent is modal, closes before Apply, and never repeats the write while waiting',async()=>{
 for(const personal of [true,false]){
  const pending=deferred();
  const x=await directExcel({personal,apply:async review=>{await pending.promise;return {...review};}});
  const {ui,n,calls}=x;
  ui.UI.answerExcel=null;
  const start=()=>{
   n.replaceExisting.checked=n.f32ImportOtherSource.checked=true;
   return n.saveImport.click();
  };
  const cancelled=start();
  const dialog=n.excelImportDialog;
  assert.equal(dialog.open,true);
  assert.equal(dialog.attrs['aria-labelledby'],'excelImportDialogTitle');
  assert.equal(dialog.attrs['aria-describedby'],'excelImportDialogText');
  assert.match(n.excelImportDialogText.textContent,personal?/в личную базу/:/в общую базу/);
  const cancel=dialog.querySelectorAll('button').find(b=>b.textContent==='Отмена');
  assert.ok(cancel.focused);
  await dialog.fire('cancel');
  await cancelled;
  assert.equal(calls.apply,0);
  assert.equal(dialog.isConnected,false);
  assert.equal(n.saveImport.disabled,false);
  const saving=start();
  assert.equal(calls.apply,0);
  const accept=n.excelImportDialog.querySelectorAll('button').find(b=>b.textContent==='Проверить и сохранить');
  await accept.click();
  await flush();
  assert.equal(n.excelImportDialog.isConnected,false);
  assert.equal(n.saveImport.disabled,true);
  assert.equal(n.saveImport.textContent,'Сохраняем отчёты…');
  await accept.click();await n.saveImport.click();
  assert.equal(calls.apply,1);
  pending.resolve();await saving;
  assert.equal(calls.apply,1);
  assert.notEqual(n.saveImport.textContent,'Сохраняем отчёты…');
  assert.match(x.status(),/Изменено дней: 1/);
 }
});
function assertUnknownExcel(x){
 const message=x.status();
 assert.match(message,/результат .*неизвестен/i);
 assert.match(message,/не повторяйте запись/i);
 assert.match(message,/проверьте состояние общей базы и сверьте отчёты/i);
 assert.doesNotMatch(message,/не сохранено|не изменены|сохранены|изменено дней|повторите действие|проверьте Excel заново/i);
 assert.deepEqual(x.calls,{apply:1,confirm:1,sync:0,refresh:0});
 assert.equal(x.n.saveImport.disabled,true);assert.equal(x.n.importPreview.children.length,0);
 assert.equal(x.n.replaceExisting.checked,false);assert.equal(x.n.f32ImportOtherSource.checked,false);
}
for(const [kind,reason] of [
 ['pending','Изменения пока не подтверждены общей папкой: Отказано в доступе. (os error 5) Повторите синхронизацию; не повторяйте импорт.'],
 ['lost reply',Error('response channel closed')],['lost reply RU','Ответ потерян'],['empty rejection',null]
])test('K-039 shared Excel '+kind,async()=>{
 const x=await directExcel({apply:()=>{throw reason;}});
 await x.save();assertUnknownExcel(x);
 await x.n.saveImport.click();assert.equal(x.calls.apply,1);
});
test('K-039 malformed or unrelated results cannot acknowledge a write',async t=>{
 for(const [name,value] of Object.entries({
  empty:null,missing:undefined,partial:{source:{id:'a',name:'Первый'},changedCount:1},
  source:{source:{id:'b',name:'Второй'}},name:{sourceName:'other.xlsx'},token:{reviewToken:'b'.repeat(128)},
  day:{sampleDays:[{day:'2024-02-02',combinedAmount:190}]},otherDays:{jointDays:{}},changes:{workReductions:{}},
  revision:{revision:2},quality:{quality:null},detail:{sampleDays:null},second:{otherSource:{id:'a',name:'Первый'}},count:{changedCount:0},excess:{changedCount:2},fraction:{changedCount:0.5},
  string:{changedCount:'1'},reports:{reportCount:2},replacement:{replacementCount:0},joint:{otherSourceCount:0}
 }))await t.test(name,async()=>{
  const x=await directExcel({apply:r=>value==null||name==='partial'?value:{...r,...value}});
  await x.save();assertUnknownExcel(x);
 });
});
test('late Excel error from a previous source context cannot mark the current workbook invalid',async()=>{
 const pending=deferred();
 let defer=false;
 const x=await directExcel({preview:review=>defer?pending.promise:review});
 defer=true;
 const checking=x.inspect();
 await flush();
 x.state.workspace_token='another';
 x.ui.snapshot();
 pending.reject(Error('Old workbook failure'));
 await checking;
 assert.match(x.status(),/изменились/);
 assert.doesNotMatch(x.status(),/Old workbook failure/);
 assert.equal(x.n.saveImport.disabled,true);
 assert.equal(selectedPart(x.n.f32ImportSource),'');
 assert.equal(x.calls.apply,0);
});

test('changing the workspace after review cannot carry a matching ID or save the old book',async()=>{
 const x=await directExcel();
 assert.equal(x.n.saveImport.disabled,false);
 x.state.workspace_token='second-checkout';
 x.ui.snapshot();await flush();
 assert.equal(selectedPart(x.n.f32ImportSource),'');
 assert.equal(x.n.inspectFile.disabled,true);
 assert.equal(x.n.saveImport.disabled,true);
 await x.save();
 assert.equal(x.calls.apply,0);
 await choosePart(x.n.f32ImportSource,'b');
 assert.equal(x.n.saveImport.disabled,true);
});

test('K-039 no dispatch on missing choice, stale context, invalid preview, refusal or cancellation',async t=>{
 for(const [name,opts,expected] of [
  ['selection',{select:false},/Выберите источник/],
  ['invalid token',{preview:r=>({...r,reviewToken:'bad'})},/токен/],
  ['file',{preview:()=>{throw Error('Файл изменён');}},/Файл изменён/],
  ['cancel',{confirm:()=>false},/отменено/],
  ['dialog',{confirm:()=>{throw Error('Нет подтверждения');}},/Нет подтверждения/],
  ['revision',{confirm:ui=>{ui.UI.revision++;return true;}},/изменились/],
  ['workspace',{confirm:ui=>{ui.window.sharedWorkspace.state.workspace_token='next';return true;}},/изменились/],
  ['generation',{confirm:ui=>{ui.window.sharedWorkspace.state.generation++;return true;}},/изменились/]
 ])await t.test(name,async()=>{
  const x=await directExcel(opts);await x.save();
  if(name==='selection'){
   assert.equal(x.n.inspectFile.disabled,true);
   assert.match(x.n.f32SourceHint.textContent,expected);
   assert.match(x.n.inspectFileHint.textContent,/после выбора источника отчёта/);
   assert.doesNotMatch(x.status(),/Не удалось проверить Excel/);
  }else assert.match(x.status(),expected);
  assert.doesNotMatch(x.status(),/неизвестен/);assert.equal(x.calls.apply,0);
 });
 const x=await directExcel();await x.n.saveImport.click();assert.match(x.status(),/совместный учёт/);
 x.n.f32ImportOtherSource.checked=true;await x.n.saveImport.click();assert.match(x.status(),/замену/);
 assert.equal(x.calls.confirm+x.calls.apply,0);
});
test('K-039 lost reply survives reads, new reviews, pending and a workspace round trip',async()=>{
 const wait=deferred();
 const x=await directExcel({apply:()=>wait.promise});
 const {ui,n,state,calls}=x;
 const first=x.save();await flush();await n.saveImport.click();assert.equal(calls.apply,1);
 state.pending=true;state.available=false;ui.snapshot(null);wait.reject(Error('lost'));await first;
 assertUnknownExcel(x);assert.equal(state.pending,true);
 const notice=n.sharedImportWarning,checked=n.sharedImportChecked;
 assert.equal(notice.hidden,false);assert.equal(checked.disabled,true);
 await checked.click();assert.equal(state.pending,true);assert.equal(calls.sync,0);
 state.pending=false;state.available=true;ui.snapshot();await flush();
 assert.equal(notice.hidden,false);assert.match(text(notice),/сверьте отчёты/i);
 const shared=ui.window.sharedWorkspace;
 shared.state={mode:'personal',personal_excel:true,available:true,pending:false,workspace_token:'home'};
 ui.snapshot();await flush();assert.equal(notice.hidden,true);
 state.workspace_token='renewed';shared.state=state;ui.snapshot();await flush();
 await n.excelFile.click();n.importFormat.value='legacy';await n.importFormat.fire('change');await flush();
 n.importType.value='day';await n.importType.fire('change');n.importWeek.value='2024-02-01';
 await choosePart(n.f32ImportSource,'a');await x.inspect();
 assert.match(text(n.importPreview),/Первый/);
 assert.equal(notice.hidden,false);assert.equal(n.saveImport.disabled,true);
 await x.save();assert.equal(calls.apply,1);assert.equal(calls.confirm,1);
 // Explicit local acknowledgement is not a receipt and must discard the intervening review.
 await checked.click();assert.equal(n.saveImport.disabled,true);assert.equal(calls.apply,1);
 assert.doesNotMatch(x.status(),/сохранены|изменено дней/i);
 await x.inspect();assert.equal(n.saveImport.disabled,false);
 assert.equal(n.replaceExisting.checked,false);assert.equal(n.f32ImportOtherSource.checked,false);
 await n.saveImport.click();assert.equal(calls.apply,1);assert.equal(calls.sync,0);
});
test('K-039 valid shared receipt stays acknowledged even if refreshing fails',async()=>{
 for(const fail of [false,true,'null']){
  const x=await directExcel();
  if(fail)x.ui.UI.refresh=async()=>{x.calls.refresh++;throw fail==='null'?null:Error('refresh failed');};
  await x.save();assert.equal(x.calls.apply,1);assert.equal(x.calls.refresh,1);
  assert.match(x.status(),/Источник «Первый». Изменено дней: 1\./);
  assert.equal(x.status().includes('Не удалось обновить'),Boolean(fail));
  assert.doesNotMatch(x.status(),/неизвестен|Не сохранено/);assert.equal(x.n.saveImport.disabled,true);
 }
});
test('K-039 confirmed unchanged days, ordinary periods in shared A/B and personal rejection',async()=>{
 const zero=await directExcel({preview:r=>Object.assign(r,{changedCount:0,replacementCount:0,otherSourceCount:0,
  otherSource:undefined,jointDays:{},workReductions:{},sampleDays:[]})});
 await zero.save();assert.match(zero.status(),/Изменено дней: 0/);
 const period=await directExcel({period:true,apply:()=>null});await period.save();assertUnknownExcel(period);
 const ok=await directExcel({period:true,apply:()=>({operation_id:'a'.repeat(64),revision:2,reports:1,rows:2,replaced:0})});
 await ok.save();assert.match(ok.status(),/Сохранено отчётов: 1/);
 const same=await directExcel({period:true,periodPlan:{conflicts:{new_reports:0,replacements:1}},
  apply:()=>({operation_id:'b'.repeat(64),revision:1,reports:0,rows:0,replaced:0})});
 await same.save();assert.match(same.status(),/Сохранено отчётов: 0/);
 const stale=await directExcel({period:true,apply:()=>({operation_id:'c'.repeat(64),revision:0,reports:1,rows:2,replaced:0})});
 await stale.save();assertUnknownExcel(stale);
 const incomplete=await directExcel({period:true,apply:()=>({operation_id:'a'.repeat(64),revision:2,reports:0,rows:0,replaced:0})});
 await incomplete.save();assertUnknownExcel(incomplete);
 const personal=await directExcel({personal:true,apply:()=>{throw Error('Отказ личной базы');}});
 await personal.save();assert.match(personal.status(),/Не сохранено: Отказ личной базы/);
});

test('K-039 preview does not survive a generation change before confirmation',async()=>{
 const x=await directExcel();x.state.generation++;
 await x.save();assert.equal(x.calls.confirm,0);assert.equal(x.calls.apply,0);
 assert.match(x.status(),/изменились/);
});
test('K-039 shared warning is scoped to the original folder even if the reply is late',async()=>{
 const wait=deferred(),x=await directExcel({apply:()=>wait.promise});
 const first=x.save();await flush();
 const workspace=x.ui.window.sharedWorkspace;
 workspace.state={...x.state,folder:'other',workspace_token:'other'};
 x.ui.snapshot();wait.reject(Error('lost'));await first;
 assert.equal(x.n.sharedImportWarning.hidden,true);
 assert.doesNotMatch(x.status(),/неизвестен|Не сохранено/);
 workspace.state=x.state;x.ui.snapshot();assert.equal(x.n.sharedImportWarning.hidden,false);
 assert.equal(x.calls.apply,1);assert.equal(x.calls.sync,0);
});

test('K-039 head changes during preview, or the command is unavailable before dispatch',async()=>{
 const x=await directExcel(),wait=deferred();
 x.ui.UI.api.nativePartsImportPreview=()=>wait.promise;
 const inspect=x.inspect();await flush();x.state.generation++;
 wait.resolve({});await inspect;
 assert.match(x.status(),/изменились/);assert.equal(x.n.saveImport.disabled,true);
 const y=await directExcel();delete y.ui.UI.api.nativePartsImportApply;
 await y.save();assert.equal(y.calls.apply,0);assert.match(y.status(),/команда.*недоступна/i);
 assert.doesNotMatch(y.status(),/неизвестен/i);
});

test('review has two actions, labelled destination and local confirmation guidance, cancellation returns to review',async()=>{
 const {n,calls}=await directExcel({confirm:()=>false});
 assert.ok(!n.uploadToConfirmation);
 await n.saveImport.click();
 assert.ok(n.f32ImportOtherSource.focused);
 assert.match(n.importConsentError.textContent,/совместный/);
 n.f32ImportOtherSource.checked=true;await n.saveImport.click();
 assert.ok(n.replaceExisting.focused);
 assert.match(n.importConsentError.textContent,/замен/);
 n.replaceExisting.checked=true;await n.saveImport.click();
 assert.ok(n.importReviewHeading.focused);
 assert.equal(calls.apply,0);
});

test('preview localizes amounts and dates without altering reviewed numbers, zero or absence',async()=>{
 const x=await directExcel({preview:review=>({...review,sampleDays:[{day:'2024-01-14',replaces:true,previousAmount:0,sourceAmount:105292.8,combinedAmount:null,combinedIncompleteAmount:{knownAmount:105292.801}}]})});
 const view=text(x.n.importPreview).replace(/[\u00a0\u202f]/g,' ');
 assert.match(view,/14\.01\.2024.*0,00.*105 292,80.*— .*известная сумма: 105 292,801, данные неполные/);
});

test('direct quality entry reads every period with bounded pages, global sorting, category and reset',async()=>{
 const reads=[],pages=[],exports=[];
 const ui=mount({
  managementReportWindow:async()=>{throw Error('The quality view must not read report windows');},
  unifiedQualityPage:async(r,f,off,limit)=>{
   reads.push({f,off,limit});if(f.periods_after!==undefined)pages.push([f.periods_after,limit]);
   if(f.periods_after)return {periods:{'day:2025-12':1<<30},next_period:null};
   return {total:51,issues:[{kind:'invalid',reason:'x'}],counts:{invalid:50,warning:1},periods:{'day:2024-01':1},next_period:'day:2024-01'};
  },
  chooseCsvPath:async()=>'fixture.csv',unifiedQualityCsv:async(_r,f)=>exports.push(f)
 });
 await ui.window.unifiedReports.openView('quality');await flush();
 const n=ui.nodes;
 assert.deepEqual(pages,[['',50],['day:2024-01',50]]);
 assert.deepEqual(n.qualityPeriod.children.map(o=>o.value),['all','day:2024-01-01','day:2025-12-31']);
 n.qualitySort.value='organization-desc';await n.qualitySort.fire('change');await flush();
 await n.qualityCategories.children.find(b=>b.dataset.category==='invalid').click();await flush();
 assert.equal(reads.at(-1).f.kind,'invalid');assert.equal(reads.at(-1).f.sort,'organization-desc');
 await n.qualityExportCsv.click();assert.deepEqual(exports.at(-1),reads.at(-1).f);
 n.qualityReportSource.value='a.xlsx';n.qualitySearch.value='нет';
 await n.qualityReset.click();await flush();
 assert.equal(n.qualitySearch.value,'');assert.equal(n.qualityReportSource.value,'');
 assert.equal(reads.at(-1).f.kind,null);assert.equal(reads.at(-1).off,0);
 assert.equal(pages.length,2);
 ui.snapshot();await flush();assert.equal(pages.length,4);
});

test('K-039 reconcile a manual day by its native attempt only',async t=>{
 for(const mode of ['confirmed','rejected','wrong-id','wrong-plan','refresh','unknown','unreachable']){
  await t.test(mode,async()=>{
   let sent,plan,queries=0;
   const x=await directExcel({apply:(r,a)=>{sent=a;plan=r;throw Error('simulated reply failure: confidential');}});
   x.ui.window.crypto=require('node:crypto').webcrypto;
   x.ui.UI.api.nativePartsImportOutcome=async request=>{
    queries++;
    assert.equal(request.attemptId,sent.attemptId);
    assert.equal(request.workspaceToken,sent.workspaceToken);
    assert.equal(request.reviewToken,plan.reviewToken);
    if(mode==='unreachable')throw Error('unavailable');
    return {reviewToken:plan.reviewToken,attemptId:mode==='wrong-id'?'other':sent.attemptId,
     status:mode.startsWith('wrong')?'confirmed':mode,reason:'review',
     receipt:mode==='rejected'?null:mode==='wrong-plan'?{...plan,sourceName:'other.xlsx'}:plan};
   };
   await x.save();
   assert.equal(x.calls.apply,1);assert.equal(queries,1);
   assert.match(sent.attemptId,/^[a-f0-9]{32}$/);
   assert.doesNotMatch(x.status(),/confidential/);
   if(mode==='confirmed'){assert.match(x.status(),/Изменено дней: 1/);assert.equal(x.calls.refresh,1);}
   else if(mode==='refresh'){assert.match(x.status(),/запись подтверждена/i);assert.match(x.status(),/обнов/i);}
   else if(mode==='rejected'){assert.match(x.status(),/не записан/i);assert.match(x.status(),/проверьте Excel заново/i);}
   else assertUnknownExcel(x);
  });
 }
});

test('K-039 only known native refusal stages unlock the affected import',async t=>{
 for(const [reason,code] of [
  ['workspace','XLSX-BASE'],['snapshot','XLSX-FILE'],['stale','XLSX-STALE'],
  ['consent','XLSX-CONSENT'],['prepare','XLSX-PREPARE'],['review','XLSX-REVIEW'],
  ['backup','XLSX-BACKUP'],['publish','XLSX-PUBLISH'],['constructor'],['__proto__'],[['review']],['private']
 ]){
  await t.test(Array.isArray(reason)?'array':reason,async()=>{
   const x=await directExcel({apply:()=>{throw Error('private source');}});
   x.ui.window.crypto=require('node:crypto').webcrypto;
   x.ui.UI.api.nativePartsImportOutcome=async request=>({...request,status:'rejected',reason,receipt:null});
   await x.save();
   assert.equal(x.calls.apply,1);
   assert.doesNotMatch(x.status(),/private/);
   if(!code)return assertUnknownExcel(x);
   assert.ok(x.status().includes('['+code+']'),x.status());
   assert.match(x.status(),/не записаны/i);
   if(reason==='prepare')assert.doesNotMatch(x.status(),/проверьте Excel заново/i);
  });
 }
});

test('K-039 restart retains only a warning for the affected destination',async()=>{
 const items=new Map();
 const storage={setItem:(k,v)=>items.set(k,v),getItem:k=>items.get(k),removeItem:k=>items.delete(k)};
 const x=await directExcel({apply:()=>{throw Error('dropped');}});
 x.ui.window.localStorage=storage;
 await x.save();assertUnknownExcel(x);
 assert.equal(items.size,1);
 assert.deepEqual([...items.values()],['1']);
 assert.doesNotMatch([...items.keys()][0],/lab|day.xlsx/);
 const y=await directExcel();
 y.ui.window.localStorage=storage;
 await y.save();
 assert.equal(y.calls.apply,0);
 await y.inspect();assert.equal(y.n.saveImport.disabled,true);
 assert.equal(y.n.sharedImportWarning.hidden,false);
});

test('K-039 shared period uses its own receipt on a lost reply',async()=>{
 const x=await directExcel({period:true});
 let requestId,read=0;
 x.ui.window.crypto=require('node:crypto').webcrypto;
 x.ui.UI.api.nativeLegacyImportApply=async(...args)=>{requestId=args[6];throw Error('lost');};
 x.ui.UI.api.nativePartsImportOutcome=async request=>{
  read++;
  return {...request,status:'confirmed',receipt:{operation_id:'d'.repeat(64),revision:2,reports:1,rows:2,replaced:0}};
 };
 await x.save();
 assert.match(requestId,/^[a-f0-9]{32}$/);assert.equal(read,1);
 assert.match(x.status(),/Сохранено отчётов: 1/);
});

test('K-039 import reads its committed generation before refreshing the view',async()=>{
 const x=await directExcel();
 const sequence=[];
 x.ui.window.sharedWorkspace.afterManualImport=async token=>{sequence.push(token);x.state.generation++;};
 x.ui.UI.refresh=async()=>sequence.push(x.state.generation);
 await x.save();
 assert.deepEqual(sequence,['here',3]);
 assert.match(x.status(),/Изменено дней: 1/);
 const y=await directExcel();
 y.ui.window.sharedWorkspace.afterManualImport=async()=>{throw Error('unavailable');};
 await y.save();
 assert.equal(y.calls.refresh,1);
 assert.match(y.status(),/Изменено дней: 1.*обновить состояние/);
 assert.doesNotMatch(y.status(),/неизвестен/);
});

test('work with slashes keeps the normal shared Excel confirmation and quality checks',async()=>{
 const title='Осмотр / участок А\\Б';
 for(const wide of [false,true])for(const period of [false,true])for(const answer of [false,true]){
  const prompts=[];let sent;
  const x=await directExcel({
   wide,period,periodPlan:{catalogEntries:1,quality:{issues:1},
    conflicts:{new_reports:0,replacements:1,cross_type_overlaps:1}},
   preview:r=>Object.assign(r,{quality:{issues:1},workReductions:{'2024-02-01':{'Север':{[title]:[2,1]}}}}),
   confirm:(_,message)=>{prompts.push(message);return answer;},
   apply:(r,args)=>{sent=args;return period?{operation_id:'a'.repeat(64),revision:2,reports:1,rows:2,replaced:1}:{...r};}
  });
  if(period)assert.match(text(x.n.importPreview),/Новые названия будут добавлены вместе с отчётами/);
  else assert.ok(text(x.n.importPreview).includes(title));
  await x.save();
  assert.equal(prompts.length,1);
  assert.match(prompts[0],/^Повторно проверить Excel и сохранить .* в общую базу.*с замечаниями к Excel/);
  if(period)assert.match(prompts[0],/новые названия из справочника Excel/);
  assert.equal(x.calls.apply,answer?1:0);
  if(!answer){assert.match(x.status(),/Сохранение отменено/);continue;}
  assert.equal(sent.reviewToken,period?'a'.repeat(64):'c'.repeat(128));
  if(!period)assert.equal(sent.options.kind,wide?'wide':'legacy');
  assert.deepEqual({...sent.confirmation},period?
   {replaceExact:true,acceptCrossType:true,acceptQuality:true}:
   {replacePart:true,acceptOtherSource:true,acceptQuality:true});
  assert.match(x.status(),period?/Сохранено отчётов: 1/:/Изменено дней: 1/);
 }
});
