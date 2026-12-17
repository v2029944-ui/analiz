// Desktop plots consume pre-aggregated SQL series, with bounded paging and
// a continuous mode for dynamics. No fallback to the browser report history.
const defaultHideZeroRankingRows=true;

function renderSinglePeriodRanking(root,period,shown,data,metric,options){
  if(!data){empty(root,'Нет полного отчёта за выбранный период. Отсутствующие данные не считаются нулём.');return;}
  const available=shown.map(name=>{
    const item=data.get(name),value=item?item[metric]:0;
    return {name,label:options.label?options.label(name):name,value};
  }).filter(item=>Number.isFinite(item.value));
  const reason=chartPointNotice(data,shown,metric,options,0);
  if(!available.length){
    empty(root,'Нет доступных значений за выбранный период.'+(reason?' '+reason:''));
    return;
  }
  const hideZero=options.hideZeroRankingRows??defaultHideZeroRankingRows;
  const rows=available.filter(row=>!hideZero||row.value!==0).sort((a,b)=>b.value-a.value||a.label.localeCompare(b.label,'ru'));
  if(!rows.length){
    const missing=reason?' '+reason:available.length<shown.length?' Остальные значения недоступны.':'';
    empty(root,'Нет ненулевых значений за выбранный период. Нулевые строки рейтинга скрыты.'+missing);
    return;
  }
  const actualStart=period.actualStart||period.start;
  const interval=period.end&&period.end!==actualStart?displayDay(actualStart)+' — '+displayDay(period.end):displayDay(actualStart);
  root.append(elem('p','Рейтинг за '+interval+' ('+metricTitle(metric)+').'+(options.rankingHint===false?'':' Для динамики выберите несколько периодов.'),'muted small'));
  if(reason)root.append(elem('p',reason,'muted small'));
  if(rows.some(row=>row.value<0))
    root.append(elem('p','Длина столбца показывает модуль значения; знак указан рядом с числом.','muted small'));
  const largest=Math.max(0,...rows.map(row=>Math.abs(row.value)));
  const list=elem('div',null,'chart-ranking');list.setAttribute('role','list');
  list.setAttribute('aria-label','Рейтинг за '+interval+' ('+metricTitle(metric)+')');
  const requestedHeight=options.chartHeight?.();
  if(requestedHeight>0){list.style.maxHeight=requestedHeight+'px';list.style.overflowY='auto';}
  rows.forEach(row=>{
    const line=elem('div',null,'chart-ranking-row'),name=elem('span',row.label,'chart-ranking-name');
    name.title=row.label;
    const track=elem('div',null,'chart-ranking-track'),fill=elem('div',null,'chart-ranking-fill');
    fill.style.setProperty('--rank-color','var(--accent)');
    fill.style.setProperty('--rank-share',largest?Math.abs(row.value)/largest*100+'%':'0%');
    track.append(fill);
    const amount=elem('strong',fmtNumber(row.value,metric),'chart-ranking-value');
    line.setAttribute('role','listitem');
    line.dataset.chartTooltip=row.label+' · '+interval+' · '+metricTitle(metric)+': '+fmtNumber(row.value,metric);
    line.setAttribute('aria-label',line.dataset.chartTooltip);line.setAttribute('tabindex','0');
    line.append(name,track,amount);list.append(line);
  });
  root.append(list);
}

function drawChart(allPeriods,orgs,metric,root,options={}) {
  let periods=allPeriods;
  chartViewports.set(root,chartViewport(root));
  chartRenders.set(root,()=>drawChart(allPeriods,orgs,metric,root,options));
  root.replaceChildren();
  const groups=options.categories||[...state.selectedCategories];
  if(!periods.length||!groups.length){empty(root,!periods.length?'Нет отчётов в выбранном диапазоне':'Выберите хотя бы одну работу или группу');return;}
  const limit=options.limit||8,pages=Math.ceil(groups.length/limit);
  const page=Math.max(0,Math.min(pages-1,options.seriesPage||0)),shown=groups.slice(page*limit,(page+1)*limit),bar=(options.chart||state.chart)==='bar';
  if(pages>1){
    window.unifiedChartPager(root,'chart-series',{index:page,size:limit,count:shown.length,total:groups.length,
      label:'Серии графика',go:index=>{options.seriesPage=index;drawChart(allPeriods,orgs,metric,root,options);}});
  }
  const seriesColor=options.seriesStyle?name=>options.seriesStyle(name).color:
    options.seriesType==='organizations'?visibleDepartmentColors(shown):visibleWorkColors(shown);
  const seriesNumbers=!options.seriesStyle&&(options.continuous||options.seriesType==='organizations')&&groups.length>COLORS.length?
    new Map(shown.map((name,i)=>[name,page*limit+i+1])):null;
  let data=options.data;
  if(!Array.isArray(data)||data.length!==periods.length)throw Error('Число точек графика не совпадает с числом периодов.');
  if(bar&&options.orientation==='horizontal'){
    if(typeof window.unifiedHorizontalBars!=='function')throw Error('Не загружена горизонтальная диаграмма.');
    window.unifiedHorizontalBars(periods,shown,data,metric,root,options,seriesColor,()=>drawChart(allPeriods,orgs,metric,root,options),seriesNumbers);
    return;
  }
  const scaleData=data;
  let periodOffset=0, periodPager=null;
  const pageSize=24;
  if(!options.continuous&&!options.comparison&&periods.length>pageSize){
    const total=periods.length,index=Math.min(Math.ceil(total/pageSize)-1,options.verticalPeriodPage||0);
    periodOffset=index*pageSize;
    periods=periods.slice(periodOffset,periodOffset+pageSize);
    data=data.slice(periodOffset,periodOffset+pageSize);
    periodPager={index,size:pageSize,count:periods.length,total,axis:'x',label:'Периоды графика',
      go:page=>{options.verticalPeriodPage=page;drawChart(allPeriods,orgs,metric,root,options);}};
  }
  if(periods.length===1&&!periodPager){
    if(!options.relativeAxis){
      renderSinglePeriodRanking(root,periods[0],shown,data[0],metric,options);
      if(groups.length>shown.length)
        root.append(elem('p','Показаны серии '+(page*limit+1)+'–'+(page*limit+shown.length)+'. Все выбранные работы доступны в таблице.','muted small'));
      return;
    }
  }
  const phone=window.matchMedia?.('(max-width:740px)').matches||false;
  const requestedHeight=options.chartHeight?.();
  const left=phone?(metric==='count'?64:94):85,right=phone?14:35,top=25,bottom=80;
  const height=requestedHeight||(phone?375:420);
  const periodWidth=74;
  const spacing=options.periodSpacing?.(),barWidth=bar?options.barWidth?.():0;
  const fixedWidth=barWidth>0?Math.max(root.clientWidth,left+right+periods.length*Math.max(64,(barWidth+4)*shown.length/.8)):
    spacing>0?left+right+periods.length*Math.max(spacing,bar?shown.length*(phone?14:18):0):0;
  const width=fixedWidth||(phone?Math.max(root.clientWidth||Math.max(240,innerWidth-64),left+right+periods.length*Math.max(periodWidth,bar?shown.length*14:0)):
    Math.max(root.clientWidth||0,left+right+periods.length*Math.max(90,bar?shown.length*18:0)));
  const usableW=width-left-right,usableH=height-top-bottom;
  const overlap=!bar&&options.separateCoincident?separateCoincidentChartPoints(data,shown,metric):null;
  const inset=overlap?.inset??0;
  const svg=svgEl('svg',{viewBox:'0 0 '+width+' '+height,role:'img','aria-label':options.comparison?'Сравнение периодов':'Динамика по периодам'});
  svg.style.minWidth=width+'px';
  if(fixedWidth)svg.style.width=width+'px';
  if(requestedHeight>0)svg.style.height=height+'px';
  const hasValue=value=>options.missingWorkAsZero===false?Number.isFinite(value):value!==null;
  const values=shown.flatMap(k=>scaleData.filter(Boolean).flatMap(m=>{const value=(m.get(k)||{})[metric];return hasValue(value)?[value||0]:[];}));
  const scale=chartNiceScale(values),min=scale.min,ymax=scale.max;
  const py=v=>top+usableH-inset-(v-min)/(ymax-min)*(usableH-2*inset);
  for(const val of scale.ticks){
    const y=py(val);
    svg.append(svgEl('line',{x1:left,y1:y,x2:width-right,y2:y,stroke:'var(--grid)'}));
    svg.append(svgEl('text',{x:left-9,y:y+4,'data-fixed-axis':'left','text-anchor':'end',fill:'var(--plot-label)','font-size':11},chartTickLabel(val,scale.step)));
  }
  svg.append(svgEl('line',{x1:left,y1:py(0),x2:width-right,y2:py(0),stroke:'var(--axis)'}));
  const step=usableW/periods.length,px=i=>left+step*(i+.5);
  const barSlot=barWidth>0?barWidth+4:step*.8/shown.length;
  const barCenter=(i,index)=>px(i)+(index-(shown.length-1)/2)*barSlot;
  const breaks=options.comparison?[]:chartTimelineGaps(periods),gapStarts=new Set(breaks.map(gap=>gap.nextIndex));
  const missingRanges=[],periodNotices=[];
  breaks.forEach(({nextIndex,first,last})=>{
    const hidden=(options.hiddenPeriods||[]).filter(p=>p.start>=first&&p.start<=last);
    const current=periods[nextIndex];
    const missing=chartTimelineGaps([periods[nextIndex-1],...hidden,current]);
    const ranges=missing.map(gap=>displayDay(gap.first)+' — '+displayDay(periodEnd(gap.last,current.type)));
    missingRanges.push(...ranges);
    const x=(px(nextIndex-1)+px(nextIndex))/2;
    const label=missing.length?'Пропуск':hidden.length===1?'Скрыт ноль':'Скрыты нули';
    const notice=svgEl('text',{x,y:top+15,'text-anchor':'middle',fill:'var(--warning)','font-size':11},label);
    const details=[];
    if(ranges.length)details.push('Нет данных за '+ranges.join('; ')+'.');
    if(hidden.length)details.push('Скрыты подтверждённые нулевые периоды: '+hidden.map(p=>displayPeriod(p)).join(', ')+'.');
    notice.append(svgEl('title',{},details.join(' ')+(bar?'':' Линия разорвана.')));
    svg.append(notice);
  });
  const pointNotices=[];
  periods.forEach((p,i)=>{
    const customNotice=chartPointNotice(data[i],shown,metric,options,i+periodOffset);
    if(!data[i]||customNotice){
      const present=new Set(p.organizations||p.rows?.map(row=>row.organization)||[]);
      const available=[...orgs].filter(org=>present.has(org)).length;
      const message=customNotice||(available?'Неполные данные: '+available+' из '+orgs.size+' подразделений':'Нет отчёта');
      pointNotices[i]=message;
      const description=displayPeriod(p)+' · '+message;
      const note=svgEl('text',{x:px(i),y:height-13,'text-anchor':'middle',fill:'var(--warning)','font-size':13,
        tabindex:0,'aria-label':description,'aria-describedby':'chartTooltip'},'!');
      note.dataset.chartTooltip=description;
      note.dataset.periodNotice=String(i);
      note.append(svgEl('title',{},description));
      periodNotices.push(description);
      svg.append(note);
    }
  });
  const periodCursor=options.continuous&&typeof window.unifiedPeriodCursor==='function';
  const compactLine=!bar&&periodCursor&&options.compactLine!==false;
  // Large continuous charts can share one path per series and one focus marker.
  const compactBars=bar&&periodCursor&&periods.length*shown.length>1000;
  const cursorPoints=compactLine||compactBars?[]:null;
  const periodLabels=periods.map(displayPeriod);
  const coincidentTooltips=bar||compactLine?null:periods.map((_,i)=>{
    const points=data[i];
    if(!points)return null;
    const byValue=new Map();
    for(const name of shown){
      const point=points.get(name),value=point?point[metric]:0;
      if(value===null||value===undefined||Number.isNaN(value))continue;
      if(!byValue.has(value))byValue.set(value,[]);
      byValue.get(value).push(options.label?options.label(name):name);
    }
    for(const [value,labels] of byValue)
      byValue.set(value,labels.join(', ')+' · '+periodLabels[i]+': '+fmtNumber(value,metric));
    return byValue;
  });
  const numberMarks=[];
  shown.forEach((name,index)=>{
    let segment=[],number=seriesNumbers?.get(name);
    const subpaths=[];
    const role=options.seriesStyle?.(name).role;
    const attrs=role?{'data-period-role':role,'stroke-dasharray':role==='before'?'6 4':'none'}:{};
    const markPeriod=(x,y)=>{
      if(role==='before')svg.append(svgEl('rect',{x:x-3,y:y-3,width:6,height:6,fill:'var(--surface)',stroke:seriesColor(name),transform:'rotate(45 '+x+' '+y+')','data-period-point':role}));
      else svg.append(svgEl('circle',{cx:x,cy:y,r:3,fill:seriesColor(name),'data-period-point':role}));
    };
    const flush=()=>{
      if(role&&segment.length===1)markPeriod(...segment[0]);
      else if(compactLine&&segment.length)subpaths.push('M'+segment.join(' ')+(segment.length===1?'h0':''));
      else if(segment.length>1)svg.append(svgEl('polyline',{points:segment.map(p=>p.join(',')).join(' '),fill:'none',stroke:seriesColor(name),'stroke-width':2.5,'class':'chart-series',...attrs}));
      segment=[];
    };
    periods.forEach((_,i)=>{
      if(gapStarts.has(i))flush();
      if(!data[i]){flush();return;}
      const raw=(data[i].get(name)||{})[metric];if(!hasValue(raw)){flush();return;}const value=raw||0;
      const y=py(value)+(overlap?.offsets[i].get(name)??0);
      let mark;
      if(bar){
        const w=barWidth||Math.max(1,barSlot-2);
        const rect={x:barCenter(i,index)-w/2,y:Math.min(y,py(0)),width:w,height:Math.max(1,Math.abs(y-py(0)))};
        if(compactBars){
          subpaths.push(`M${rect.x} ${rect.y}h${rect.width}v${rect.height}h${-rect.width}Z`);
          cursorPoints.push({index:i,name,value,...rect});
        }else mark=svgEl('rect',{...rect,fill:seriesColor(name)});
      }else{
        const x=px(i);
        const partial=options.partialPoint?.(i,name);
        if(partial&&role){flush();markPeriod(x,y);}
        else segment.push([x,y]);
        if(compactLine)cursorPoints.push({index:i,x,y,name,value});
        else mark=svgEl('circle',{cx:x,cy:y,r:4,fill:seriesColor(name)});
      }
      if(number){
        const x=bar?barCenter(i,index):px(i);
        numberMarks.push(departmentNumber(number,x,Math.max(12,y-7)));number=null;
      }
      if(!mark)return;
      const label=bar?(options.label?options.label(name):name):'';
      mark.dataset.chartTooltip=options.describePoint?.(i,name)??coincidentTooltips?.[i].get(value)
        ?? (label??'')+' · '+periodLabels[i]+': '+fmtNumber(value,metric);
      mark.setAttribute('tabindex','0');mark.setAttribute('aria-label',mark.dataset.chartTooltip);mark.setAttribute('aria-describedby','chartTooltip');svg.append(mark);
    });flush();
    if(subpaths.length)svg.append(svgEl('path',compactBars?{d:subpaths.join(' '),fill:seriesColor(name),'class':'chart-bar-series'}:
      {d:subpaths.join(' '),fill:'none',stroke:seriesColor(name),'stroke-width':2.5,'stroke-linecap':'round','class':'chart-series',...attrs}));
  });
  if(periodCursor)window.unifiedPeriodCursor(svg,{
    left,step,top,bottom:height-bottom,periodCount:periods.length,points:cursorPoints,bars:compactBars,seriesColor,
    labelAt:index=>options.tooltipLabel?.(index)??periodLabels[index],
    noticeAt:index=>pointNotices[index],
    roleAt:options.seriesStyle?name=>options.seriesStyle(name).role:null,
    rowsAt:index=>options.tooltipRows?.(index,shown)??shown.map(name=>({label:options.label?options.label(name):name,
      value:fmtNumber(data[index]?.get(name)?.[metric],metric),color:seriesColor(name)})),
    describe:point=>{
      if(options.describePoint)return options.describePoint(point.index,point.name);
      if(compactBars)return (options.label?options.label(point.name):point.name)+' · '+periodLabels[point.index]+': '+fmtNumber(point.value,metric);
      const labels=shown.filter(name=>data[point.index]?.get(name)?.[metric]===point.value)
        .map(name=>options.label?options.label(name):name);
      return labels.join(', ')+' · '+periodLabels[point.index]+': '+fmtNumber(point.value,metric);
    }
  });
  svg.append(...numberMarks);window.unifiedChartPlot(root,svg,'chart-plot-scroll',left);
  if(periodPager)window.unifiedChartPager(root,'chart-vertical-periods',periodPager);
  if(periodNotices.length){
    const details=elem('details',null,'chart-period-notices'),list=elem('ul');
    details.append(elem('summary','! Замечания по периодам ('+periodNotices.length+')'),list);
    for(const description of periodNotices)list.append(elem('li',description));
    root.append(details);
  }
  drawChartPeriodLabels(svg,periods,px,step,height-49,options.periodLabels,options.relativeAxis);
  const legend=elem('div',null,'chart-legend');
  shown.forEach(name=>{
    const label=options.label?options.label(name):name;
    const tag=elem('span',seriesNumbers?seriesNumbers.get(name)+' · '+label:label);
    tag.title=label;tag.style.setProperty('--series',seriesColor(name));
    if(options.seriesStyle)tag.dataset.periodRole=options.seriesStyle(name).role;
    legend.append(tag);
  });window.unifiedChartLegend(root,legend);
  if(missingRanges.length){
    root.append(elem('p','Между показанными точками нет отчётов за: '+missingRanges.slice(0,3).join('; ')+
      (missingRanges.length>3?'; и ещё '+(missingRanges.length-3)+' промежутков':'')+
      '. Линии через пропуски не соединяются.','warn small'));
  }
  if(overlap)root.append(elem('p','Совпадающие линии разнесены для читаемости. Точные значения — в подсказке и таблице.','muted small'));
  if(groups.length>shown.length)root.append(elem('p','Показаны серии '+(page*limit+1)+'–'+(page*limit+shown.length)+'. '+(options.selectionLabel||'Все выбранные работы доступны в таблице.'),'muted small'));
}

function metricBarFill(svg,metric,color){
  if(metric==='amount')return color;
  const id='metric-pattern-'+(++metricPatternId),defs=svgEl('defs'),pattern=svgEl('pattern',{id,width:8,height:8,patternUnits:'userSpaceOnUse'});
  pattern.append(svgEl('rect',{width:8,height:8,fill:'var(--surface)'}));
  pattern.append(metric==='count'?svgEl('path',{d:'M-2 2L2 -2M0 8L8 0M6 10L10 6',stroke:color,'stroke-width':2.4}):svgEl('circle',{cx:4,cy:4,r:2.2,fill:color}));
  defs.append(pattern);svg.append(defs);return 'url(#'+id+')';
}

function drawDepartmentMultiChart(periods,organizations,metrics,data,root,options={}){
  chartViewports.set(root,chartViewport(root));
  chartRenders.set(root,()=>drawDepartmentMultiChart(periods,organizations,metrics,data,root,options));
  root.replaceChildren();
  const series=departmentMultiSeries(organizations,metrics,data);
  if(!periods.length||!series.length){empty(root,'Нет выбранных показателей или отчётных периодов');return;}
  const scales=departmentScaleMax(series),bar=state.chart==='bar'||periods.length===1,horizontal=bar&&options.orientation==='horizontal';
  const pageSize=options.continuous?periods.length:horizontal?12:24,page=Math.min(Math.floor((periods.length-1)/pageSize),options.page||0);
  const start=page*pageSize,shown=periods.slice(start,start+pageSize);
  if(periods.length>pageSize&&window.unifiedChartPager)window.unifiedChartPager(root,'chart-periods',{
    index:page,size:pageSize,count:shown.length,total:periods.length,axis:'x',label:'Периоды диаграммы подразделений',
    go:index=>{options.page=index;drawDepartmentMultiChart(periods,organizations,metrics,data,root,options);}
  });
  const phone=window.matchMedia?.('(max-width:740px)').matches||false;
  const requestedHeight=options.chartHeight?.();
  const left=horizontal?155:phone?55:76,right=phone?15:28,top=horizontal?40.5:27,bottom=horizontal?30:80;
  const barWidth=bar?options.barWidth?.():0,barHeight=barWidth||14,barRowHeight=Math.max(27,barHeight+4);
  const rowHeight=series.length*barRowHeight+33;
  const height=horizontal?top+shown.length*rowHeight+bottom:requestedHeight||(phone?390:450);
  const spacing=options.periodSpacing?.();
  const fixedWidth=!horizontal&&barWidth>0?Math.max(root.clientWidth,left+right+shown.length*Math.max(64,(barWidth+4)*series.length/.84)):
    !horizontal&&spacing>0?left+right+shown.length*Math.max(spacing,bar?series.length*(phone?16:19):0):0;
  const width=fixedWidth||(horizontal?Math.max(root.clientWidth||740,640):phone?Math.max(root.clientWidth||Math.max(240,innerWidth-64),left+right+shown.length*Math.max(84,bar?series.length*16:0)):
    Math.max(root.clientWidth||0,left+right+shown.length*Math.max(90,bar?series.length*19:0)));
  const usableW=width-left-right,usableH=height-top-bottom;
  const negative=series.some(entry=>entry.values.some(value=>Number.isFinite(value)&&value<0));
  const min=negative?-100:0,max=100,py=value=>top+usableH-(value-min)/(max-min)*usableH;
  const step=usableW/shown.length,px=i=>left+step*(i+.5);
  const svg=svgEl('svg',{viewBox:'0 0 '+width+' '+height,role:'img',
    'aria-label':'Сравнение подразделений и показателей. Шкала в процентах от максимума по каждому показателю'});
  svg.style.minWidth=width+'px';
  if(fixedWidth)svg.style.width=width+'px';
  if(!horizontal&&requestedHeight>0)svg.style.height=height+'px';
  const hx=value=>left+(value-min)/(max-min)*usableW;
  for(let i=0;i<=4;i++){
    const value=min+(max-min)*i/4,y=py(value),x=hx(value);
    svg.append(svgEl('line',{x1:horizontal?x:left,y1:horizontal?top:y,x2:horizontal?x:width-right,y2:horizontal?height-bottom:y,stroke:value===0?'var(--axis)':'var(--grid)'}));
    svg.append(svgEl('text',{x:horizontal?x:left-8,y:horizontal?16:y+4,'data-fixed-axis':horizontal?'top':'left','text-anchor':horizontal?'middle':'end',fill:'var(--plot-label)','font-size':11},fmtNumber(value,'count')+'%'));
  }
  const barSlot=barWidth>0?barWidth+4:step*.84/series.length;
  const barCenter=(i,index)=>px(i)+(index-(series.length-1)/2)*barSlot;
  shown.forEach((period,i)=>{
    if(horizontal){
      const label=svgEl('text',{x:8,y:top+i*rowHeight+14,'data-fixed-axis':'left',fill:'var(--plot-label)','font-size':11},displayPeriod(period));
      label.append(svgEl('title',{},displayPeriod(period)));svg.append(label);
    }
    if(series.every(entry=>entry.values[start+i]===null))
      svg.append(svgEl('text',{x:horizontal?left+5:px(i),y:horizontal?top+i*rowHeight+14:top+18,fill:'var(--warning)','font-size':11},'Нет данных'));
  });
  const seriesColor=visibleDepartmentColors(organizations),numbered=organizations.length>COLORS.length;
  const numbers=[],fills=[],gaps=new Set(chartTimelineGaps(periods).map(gap=>gap.nextIndex));
  const compactBars=bar&&options.continuous&&series.length*shown.length>1000&&
    typeof window.unifiedRoundedBarSegment==='function'&&typeof window.unifiedCompactHorizontalBars==='function';
  const cursorPoints=compactBars?[]:null;
  const radius=compactBars&&!horizontal?parseFloat(getComputedStyle(root).getPropertyValue('--radius-control'))||0:0;
  const periodLabels=shown.map(displayPeriod);
  const describe=({series:seriesIndex,index,value,normalized})=>{
    const entry=series[seriesIndex];
    return entry.label+' · '+periodLabels[index]+': '+fmtNumber(value,entry.metric)+
      ' (шкала: '+fmtNumber(normalized,'count')+'% от максимума показателя)';
  };
  series.forEach((entry,index)=>{
    const color=seriesColor(entry.organization),maximum=scales.get(entry.metric)||0;
    const style=departmentMetricStyle(entry.metric),dash=style.dash;
    const fill=bar?metricBarFill(svg,entry.metric,color):color;fills.push(fill);
    const paint={fill,stroke:color,'stroke-width':1},barSegments=[];
    let segment=[],needsNumber=numbered;
    const flush=()=>{
      if(segment.length>1){
        const attrs={points:segment.map(point=>point.join(',')).join(' '),fill:'none',stroke:color,'stroke-width':2.5,'class':'chart-series'};
        if(dash)attrs['stroke-dasharray']=dash;
        svg.append(svgEl('polyline',attrs));
      }
      segment=[];
    };
    shown.forEach((_,i)=>{
      const value=entry.values[start+i];if(gaps.has(start+i))flush();
      if(!Number.isFinite(value)){flush();return;}
      const normalized=maximum?value/maximum*100:0,y=py(normalized);
      let mark;
      if(bar){
        const w=barWidth||Math.max(1,barSlot-2);
        const rect=horizontal?{x:Math.min(hx(0),hx(normalized)),y:top+i*rowHeight+index*barRowHeight+3,
          width:Math.max(1,Math.abs(hx(normalized)-hx(0))),height:barHeight}:
          {x:barCenter(i,index)-w/2,y:Math.min(y,py(0)),width:w,height:Math.max(1,Math.abs(y-py(0)))};
        if(compactBars){
          cursorPoints.push({...rect,index:i,series:index,name:index,value,normalized,paint});
          if(!horizontal)barSegments.push(window.unifiedRoundedBarSegment(rect,radius));
        }else mark=svgEl('rect',{...rect,...paint});
      }else{
        // A small, consistent offset within the date keeps coincident values inspectable.
        const x=px(i)+(index-(series.length-1)/2)*Math.min(10,step*.7/series.length);
        segment.push([x,y]);mark=metricMarker(entry.metric,x,y,color);
      }
      if(needsNumber){
        // Match each series to the numbered legend on its first available mark.
        const x=bar?(horizontal?hx(normalized):barCenter(i,index)):segment.at(-1)[0];
        const tagY=horizontal?top+i*rowHeight+index*barRowHeight+barHeight:Math.max(12,y-7);
        numbers.push(departmentNumber(entry.orgIndex+1,x,tagY));needsNumber=false;
      }
      if(!mark)return;
      mark.dataset.chartTooltip=describe({series:index,index:i,value,normalized});
      mark.setAttribute('tabindex','0');mark.setAttribute('aria-label',mark.dataset.chartTooltip);
      mark.setAttribute('aria-describedby','chartTooltip');svg.append(mark);
    });
    flush();
    if(barSegments.length)svg.append(svgEl('path',{...paint,d:barSegments.join(' '),class:'chart-bar-series'}));
  });
  if(compactBars&&horizontal)window.unifiedCompactHorizontalBars(root,svg,cursorPoints,{left,top,groupHeight:rowHeight,describe});
  if(!horizontal&&options.continuous&&typeof window.unifiedPeriodCursor==='function')window.unifiedPeriodCursor(svg,{
    left,step,top,bottom:height-bottom,periodCount:shown.length,
    points:cursorPoints,bars:compactBars,seriesColor:index=>fills[index],describe,
    labelAt:index=>periodLabels[index],
    rowsAt:index=>series.map(entry=>({label:entry.label,value:fmtNumber(entry.values[start+index],entry.metric),
      color:seriesColor(entry.organization)}))
  });
  svg.append(...numbers);
    window.unifiedChartPlot(root,svg,horizontal?'horizontal-bar-scroll':'chart-plot-scroll',left,horizontal?top:0,horizontal?requestedHeight:0);
  const periodPager=root.querySelector('[data-sql-scroll-host="chart-periods"]');
  if(periodPager)root.append(periodPager);
  if(!horizontal)drawChartPeriodLabels(svg,shown,px,step,height-49);
  const legend=elem('div',null,'chart-legend chart-legend--departments');
  legend.setAttribute('role','list');
  legend.setAttribute('aria-label','Обозначения подразделений и показателей');
  series.forEach((entry,index)=>{
    const label=entry.label,tag=elem('span');
    tag.title=label;tag.setAttribute('role','listitem');
    tag.append(departmentLegendSample(entry.metric,seriesColor(entry.organization),bar,fills[index],numbered?entry.orgIndex+1:null),elem('span',label));
    legend.append(tag);
  });
  root.append(legend);
  const scaleText=metrics.map(metric=>metricTitle(metric)+': 100% = '+(scales.get(metric)?
    fmtNumber(scales.get(metric),metric):'нет ненулевых значений')).join('; ');
  root.append(elem('p','На совместном графике каждый показатель нормирован отдельно: 100% — максимум по модулю для этого показателя. Это не процент роста. '+scaleText+'. Точные числа — в подсказках и таблице.','muted chart-scale-note'));
}
