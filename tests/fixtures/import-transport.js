/* Mock transport for the form controls. Native validation has its own Rust
   tests. These small examples are only used by the browser and Node fixtures. */
(function(){
 'use strict';
 const col=s=>s?[...s.toUpperCase()].reduce((n,c)=>n*26+c.charCodeAt(0)-64,0):null;
 function nativeImportForm({kind,date,organizations,layout}){
  const start=!date?null:kind==='month'?date+'-01':date;
  const {form}=layout;
  if(layout.kind==='legacy'){
   if(!start)throw Error('Укажите первую дату отчётного периода.');
   if(!form.sheet)throw Error('Выберите лист для проверки.');
   const used=new Set();
   const mappings=form.mappings?.map(({header,work,count,amount})=>{
    if(!header)throw Error('Укажите номер строки заголовка.');
    const cols=[work,count,amount].map(col);
    if(new Set(cols).size!==3)throw Error('Работа, количество и сумма должны находиться в разных столбцах.');
    for(const name of [work,count,amount]){
     if(used.has(name))throw Error('Столбец '+name+' указан в нескольких наборах.');
     used.add(name);
    }
    return {header_row:Number(header),work_col:cols[0],count_col:cols[1],amount_col:cols[2]};
   })??null;
   return {kind:'legacy',options:{kind,start,organizations,sheet:form.sheet,mappings,periodDates:form.periodDates}};
  }
  const year=Number(form.year)||null,sheets=form.selected?.map(row=>row.name)??[];
  if(form.selected&&!sheets.length)throw Error('Отметьте хотя бы один лист.');
  const sequential_periods=Object.create(null),mappings=Object.create(null);
  for(const {name,period} of form.selected||[])if(period!=='dates'){
   if(!year)throw Error('Подтвердите год для последовательных дневных колонок.');
   sequential_periods[name]={year,quarter:Number(period.slice(1))||null};
  }
  for(const line of form.mapping.split('\n').filter(line=>line.trim())){
   const label=name=>/[\r\n]/.test(name)||name.startsWith('"')?JSON.stringify(name):name;
   const name=[...form.sheets].sort((a,b)=>b.length-a.length).find(name=>
    line.startsWith(label(name)+';')&&Number.isInteger(Number(line.slice(label(name).length+1).split(';')[0])));
   if(!name)throw Error('Проверьте имя листа и столбцы в ручной настройке.');
   const [header,work,day,count,amount]=line.slice(label(name).length+1).split(';').map(v=>v.trim());
   if(mappings[name])throw Error('Лист «'+name+'» указан в ручной настройке дважды.');
   if(form.selected&&!sheets.includes(name))throw Error('Отметьте лист «'+name+'».');
   if(amount&&!count)throw Error('Укажите столбец итогового количества вместе с итоговой суммой.');
   mappings[name]={header_row:Number(header),work_col:col(work),first_day_col:col(day),total_count_col:col(count),total_amount_col:col(amount)};
  }
  return {kind:'wide',options:{kind,start,year,sheets,mappings,organizations,sequential_periods}};
 }
 function nativeImportPeriods(kind,start,count){
  return Array.from({length:count},(_,i)=>{
   const d=new Date(start+'T12:00:00Z');
   if(kind==='month')d.setUTCMonth(d.getUTCMonth()+i);
   else d.setUTCDate(d.getUTCDate()+i*(kind==='week'?7:1));
   return d.toISOString().slice(0,10);
  });
 }
 const fixture={nativeImportForm,nativeImportPeriods};
 if(typeof module!=='undefined')module.exports=fixture;else window.importFixture=fixture;
})();
