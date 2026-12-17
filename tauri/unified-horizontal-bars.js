/* Horizontal bar rendering and shared desktop plot controls. */
(function(){
'use strict';
const NS='http://www.w3.org/2000/svg';
function make(name,attributes={},text){
 const node=document.createElementNS(NS,name);
 for(const [key,value]of Object.entries(attributes))node.setAttribute(key,String(value));
 if(text!==undefined)node.textContent=String(text);
 return node;
}
// drawChart replaces its children. Reuse each control so changing the SVG
// does not discard the page chooser or its keyboard focus.
const chartPagers=new WeakMap();
function chartPager(plot,key,options){
 let pagers=chartPagers.get(plot);
 if(!pagers){pagers=new Map();chartPagers.set(plot,pagers);}
 let host=pagers.get(key);
 if(!host){host=document.createElement('div');host.dataset.sqlScrollHost=key;pagers.set(key,host);}
 plot.append(host);
 window.sqlRowScroll.attach(host,{...options,footer:host,controlsOnly:true});
}
const chartCursorControls=new WeakMap(),compactLineLayouts=new WeakMap();
function placeBarMarker(marker,{x,y,width,height}){
 for(const [attribute,value] of Object.entries({x,y,width,height}))marker.setAttribute(attribute,value);
}
function roundedBarSegment({x,y,width:w,height:h},radius){
 const r=Math.min(radius,w/2,h/2);
 if(!r)return `M${x} ${y}h${w}v${h}h${-w}Z`;
 return `M${x+r} ${y}h${w-2*r}a${r} ${r} 0 0 1 ${r} ${r}v${h-2*r}`+
  `a${r} ${r} 0 0 1 ${-r} ${r}h${2*r-w}a${r} ${r} 0 0 1 ${-r} ${-r}v${2*r-h}`+
  `a${r} ${r} 0 0 1 ${r} ${-r}Z`;
}
function periodCursor(svg,{left,step,top,bottom,periodCount,labelAt,noticeAt,rowsAt,points,bars,seriesColor,describe,roleAt}){
 if(points&&!bars)compactLineLayouts.set(svg,{left,step,periodCount});
 svg.setAttribute('data-period-cursor','');
 const guide=make('line',{class:'chart-period-guide',y1:top,y2:bottom,visibility:'hidden','aria-hidden':'true'});
 const marker=points?.length?make(bars?'rect':'circle',{
  ...(bars?{class:'chart-bar-cursor'}:{class:'chart-line-cursor',r:4}),visibility:'hidden',tabindex:-1,'pointer-events':'none'
 }):null;
 svg.append(guide);
 if(marker)svg.append(marker);
 chartCursorControls.set(svg,{keyboard:Boolean(marker),mount(root,wrap,notices){
  const tip=document.createElement('div');
  tip.className='chart-period-tooltip';tip.hidden=true;
  tip.setAttribute('aria-hidden','true');
  root.classList.add('chart-period-host');root.append(tip);
  let pointer=null,keyboardPoint=null,selected=-1,shown=-1,frame=0;
  const xAt=index=>left+step*(index+.5);
  function hide(){tip.hidden=true;guide.setAttribute('visibility','hidden');}
  function render(){
   if(!wrap.isConnected)return;
   const keyboard=document.activeElement===marker?keyboardPoint:null;
   const area=wrap.getBoundingClientRect(),host=root.getBoundingClientRect(),matrix=svg.getScreenCTM();
   if(!matrix){hide();return;}
   const axisWidth=left*matrix.a;
   const anchor=pointer?.x??(keyboard?xAt(keyboard.index)*matrix.a+matrix.e:null);
   if(anchor===null||anchor<area.left+axisWidth||anchor>=area.right){hide();return;}
   let index=keyboard?.index;
   if(pointer){
    const {x,y}=new DOMPoint(pointer.x,pointer.y).matrixTransform(matrix.inverse());
    if(y<top||y>bottom||pointer.y<area.top||pointer.y>=area.bottom){hide();return;}
    index=Math.floor((x-left)/step);
   }
   if(index<0||index>=periodCount){hide();return;}
   if(index!==shown){
    const heading=document.createElement('strong');heading.textContent=labelAt(index);
    const rows=rowsAt(index).map(({label,value,color})=>{
     const row=document.createElement('div'),swatch=document.createElement('i'),name=document.createElement('span'),number=document.createElement('b');
     swatch.style.backgroundColor=color;name.textContent=label;number.textContent=value;
     row.append(swatch,name,number);return row;
    });
    tip.replaceChildren(heading,...rows);
    const notice=noticeAt?.(index);
    if(notice){const message=document.createElement('p');message.textContent=notice;tip.append(message);}
    shown=index;
    guide.setAttribute('x1',xAt(index));guide.setAttribute('x2',xAt(index));
   }
   guide.setAttribute('visibility','visible');tip.hidden=false;
   // The snapped line follows the data. Anchor the panel to the pointer so
   // changing the date under a stationary mouse doesn't move the panel.
   const zoom=root.currentCSSZoom||1,offset=(area.left-host.left)/zoom;
   const x=(anchor-area.left)/zoom,limit=Math.max(8,wrap.clientWidth-tip.offsetWidth-8);
   const side=x+12<=limit?x+12:x-tip.offsetWidth-12;
   const y=Math.max(8,area.top+top*matrix.d+8*zoom);
   tip.style.left=offset+Math.max(8,Math.min(side,limit))+'px';
   tip.style.top=(y-host.top)/zoom+'px';
   tip.style.maxBlockSize=Math.max(64,(window.innerHeight-y)/zoom-8)+'px';
   tip.toggleAttribute('data-scrollable',tip.scrollHeight>tip.clientHeight);
  }
  function schedule(){
   if(!frame)frame=requestAnimationFrame(()=>{frame=0;render();});
  }
  svg.addEventListener('pointermove',event=>{pointer={x:event.clientX,y:event.clientY};schedule();});
  svg.addEventListener('pointerleave',event=>{if(!tip.contains(event.relatedTarget)){pointer=null;schedule();}});
  tip.addEventListener('pointerleave',event=>{if(!svg.contains(event.relatedTarget)){pointer=null;schedule();}});
  wrap.addEventListener('scroll',schedule,{passive:true});
  wrap.addEventListener('keydown',event=>{
   if(event.key==='Escape'){pointer=null;keyboardPoint=null;hide();return;}
   if(!marker)return;
   const visibleNotices=notices.filter(notice=>notice.isConnected);
   const notice=visibleNotices.indexOf(event.target);
   if(event.target!==wrap&&event.target!==marker&&notice<0)return;
   const next=nextChartPoint(event.key,event.target===marker?selected:notice,visibleNotices.length+points.length);
   if(next===null)return;
   event.preventDefault();
   if(next<visibleNotices.length){visibleNotices[next].focus();return;}
   selected=next;keyboardPoint=points[next-visibleNotices.length];pointer=null;
   if(bars)placeBarMarker(marker,keyboardPoint);
   else{
    marker.setAttribute('cx',keyboardPoint.x);marker.setAttribute('cy',keyboardPoint.y);
   }
   marker.setAttribute('fill',seriesColor(keyboardPoint.name));marker.setAttribute('visibility','visible');
   if(roleAt){
    marker.dataset.periodRole=roleAt(keyboardPoint.name);
    marker.setAttribute('stroke',seriesColor(keyboardPoint.name));
   }
   marker.setAttribute('aria-label',describe(keyboardPoint));
   marker.focus({preventScroll:true});marker.scrollIntoView({block:'nearest',inline:'nearest'});schedule();
  });
  marker?.addEventListener('blur',()=>{marker.setAttribute('visibility','hidden');schedule();});
 }});
}
function nextChartPoint(key,index,total){
 if(key==='Home')return 0;
 if(key==='End')return total-1;
 const forward=key==='ArrowRight'||key==='ArrowDown',backward=key==='ArrowLeft'||key==='ArrowUp';
 if(!forward&&!backward)return null;
 if(index<0)return forward?0:total-1;
 return Math.max(0,Math.min(total-1,index+(forward?1:-1)));
}
function compactHorizontalBars(root,svg,points,{left,top,groupHeight,describe}){
 if(!points.length)return;
 const radius=parseFloat(getComputedStyle(root).getPropertyValue('--radius-control'))||0;
 const series=new Map(),barsByPath=new Map();
 for(const point of points){
  if(!series.has(point.series))series.set(point.series,{paint:point.paint,bars:new Map(),segments:[]});
  const {bars,segments}=series.get(point.series);
  segments.push(roundedBarSegment(point,radius));
  bars.set(point.index,point);
 }
 for(const {paint,bars,segments} of series.values()){
  const path=make('path',{...paint,d:segments.join(' '),class:'chart-bar-series'});
  svg.append(path);barsByPath.set(path,bars);
 }
 const focus=make('rect',{visibility:'hidden',tabindex:-1,'pointer-events':'none'});
 const hover=make('rect',{visibility:'hidden',fill:'none',stroke:'var(--text)','stroke-width':2,'pointer-events':'none','aria-hidden':'true'});
 svg.append(hover,focus);
 chartCursorControls.set(svg,{keyboard:true,mount(_root,wrap){
  let selected=-1,hovered=null,hoveredPoint=null;
  function clearHover(){
   if(!hovered)return;
   hovered.removeAttribute('data-chart-tooltip');hovered=null;
   hoveredPoint=null;
   hover.setAttribute('visibility','hidden');
  }
  svg.addEventListener('pointermove',event=>{
   const path=event.target,bars=barsByPath.get(path);
   if(hovered!==path)clearHover();
   if(!bars)return;
   const matrix=svg.getScreenCTM(),area=wrap.getBoundingClientRect();
   if(!matrix||event.clientX<area.left+left*matrix.a||event.clientY<area.top+top*matrix.d){clearHover();return;}
   // The hit path identifies the series. The SVG coordinate identifies the period after scrolling.
   const {y}=new DOMPoint(event.clientX,event.clientY).matrixTransform(matrix.inverse());
   const point=bars.get(Math.floor((y-top)/groupHeight));
   if(!point){clearHover();return;}
   if(point===hoveredPoint)return;
   hovered=path;
   hoveredPoint=point;
   path.dataset.chartTooltip=describe(point);
   placeBarMarker(hover,point);hover.setAttribute('visibility','visible');
  });
  svg.addEventListener('pointerleave',clearHover);
  wrap.addEventListener('scroll',clearHover,{passive:true});
  wrap.addEventListener('keydown',event=>{
   if(event.target!==wrap&&event.target!==focus)return;
   const next=nextChartPoint(event.key,event.target===focus?selected:-1,points.length);
   if(next===null)return;
   event.preventDefault();
   selected=next;
   const point=points[next],label=describe(point);
   placeBarMarker(focus,point);
   for(const [attribute,value] of Object.entries(point.paint))focus.setAttribute(attribute,value);
   focus.dataset.chartTooltip=label;focus.setAttribute('aria-label',label);
   focus.setAttribute('aria-describedby','chartTooltip');
   focus.setAttribute('visibility','visible');
   focus.focus({preventScroll:true});focus.scrollIntoView({block:'nearest',inline:'nearest'});
   requestAnimationFrame(()=>{
    if(document.activeElement===focus)focus.dispatchEvent(new Event('chart-point-change',{bubbles:true}));
   });
  });
  focus.addEventListener('blur',()=>focus.setAttribute('visibility','hidden'));
 }});
}
function chartPlot(root,svg,className='chart-plot-scroll',left=0,top=0,maxHeight=0){
 const wrap=document.createElement('div');
 wrap.className=className;
 if(maxHeight>0)wrap.style.maxHeight=maxHeight+'px';
 wrap.tabIndex=0;
 wrap.setAttribute('role','region');
 const marks=Array.from(svg.querySelectorAll('[data-chart-tooltip][tabindex]'));
 const cursor=chartCursorControls.get(svg),compactCursor=cursor?.keyboard;
 wrap.setAttribute('aria-label',marks.length||compactCursor?'Область графика. Для выбора точки используйте стрелки, Home и End.':'Область графика');
 for(const mark of marks)mark.setAttribute('tabindex','-1');
 if(!compactCursor&&marks.length)wrap.addEventListener('keydown',event=>{
  const visibleMarks=marks.filter(mark=>mark.isConnected);
  const index=visibleMarks.indexOf(event.target);
  if(event.target!==wrap&&index<0)return;
  const next=nextChartPoint(event.key,index,visibleMarks.length);
  if(next===null)return;
  event.preventDefault();
  visibleMarks[next]?.focus();
 });
 wrap.append(svg);root.append(wrap);
 const viewBox=svg.getAttribute?.('viewBox');
 if(left&&viewBox){
  const [,,width,height]=viewBox.split(' ').map(Number);
  wrap.classList.add('chart-fixed-axes');
  const leftAxis=moveAxis('left',left,height);
  const topAxis=top?moveAxis('top',width,top):null;
  function moveAxis(side,width,height){
   const labels=svg.querySelectorAll('[data-fixed-axis="'+side+'"]');
   const axis=make('svg',{viewBox:`0 0 ${width} ${height}`,width,height,'aria-hidden':'true','data-plot-axis':side});
   axis.append(make('rect',{width,height,fill:'var(--plot-axis-background, var(--surface))'}),...labels);
   wrap.append(axis);
   return axis;
  }
  const align=()=>{
   const scale=Math.min(svg.clientWidth/width,svg.clientHeight/height);
   if(!scale)return;
   const xInset=(svg.clientWidth-width*scale)/2,yInset=(svg.clientHeight-height*scale)/2;
   leftAxis.style.width=left*scale+'px';leftAxis.style.height=height*scale+'px';
   leftAxis.style.marginBlockStart=yInset+'px';wrap.style.scrollPaddingLeft=left*scale+'px';
   if(topAxis){
    topAxis.style.width=width*scale+'px';topAxis.style.height=top*scale+'px';
    topAxis.style.marginInlineStart=xInset+'px';wrap.style.scrollPaddingTop=top*scale+'px';
   }
  };
  align();
  const size=new ResizeObserver(()=>{if(svg.isConnected)align();else size.disconnect();});
  size.observe(svg);
 }
 cursor?.mount(root,wrap,marks);
}
function chartLegend(root,legend){
 root.append(legend);
 const items=[...legend.children];
 if(items.length<2||items.length>10||typeof ResizeObserver!=='function')return;
 const observer=new ResizeObserver(([entry])=>{
  if(!legend.isConnected){observer.disconnect();return;}
  if(!entry.contentRect.width)return;
  legend.style.removeProperty('--legend-columns');
  if(items.every(item=>item.offsetTop===items[0].offsetTop))return;
  const gap=parseFloat(getComputedStyle(legend).columnGap)||0;
  const fit=Math.max(1,Math.floor((entry.contentRect.width+gap)/(88+gap)));
  const rows=Math.max(2,Math.ceil(items.length/fit));
  legend.style.setProperty('--legend-columns',String(Math.ceil(items.length/rows)));
 });
 observer.observe(legend);
}
function printableLine(plot,source,index){
 const section=document.createElement('section'),heading=document.createElement('h2');
 heading.textContent=plot.parentElement.querySelector('h3').textContent;
 section.append(heading);
 const legend=plot.querySelector('.chart-legend').cloneNode(true);
 legend.style.removeProperty('--legend-columns');
 section.append(legend);
 const {left,step,periodCount}=compactLineLayouts.get(source);
 const height=source.viewBox.baseVal.height;
 // Reuse the vector paths, clipping each paper-width range independently.
 // The scale stays the same and appears alongside each range of dates.
 const plotId='print-line-'+index,axisId=plotId+'-axis';
 const definitions=make('svg',{width:0,height:0,'aria-hidden':'true'}),defs=make('defs');
 const content=make('g',{id:plotId}),copy=source.cloneNode(true);
 copy.querySelectorAll('.chart-line-cursor,.chart-period-guide').forEach(node=>node.remove());
 const axis=make('g',{id:axisId});
 const fixedAxis=source.parentElement.querySelector('[data-plot-axis="left"]');
 axis.append(...[...fixedAxis.children].map(node=>node.cloneNode(true)));
 content.append(...copy.children);
 defs.append(content,axis);definitions.append(defs);section.append(definitions);
 const paperPlotWidth=720,periodsPerPlot=Math.max(1,Math.floor((paperPlotWidth-left)/step));
 for(let start=0;start<periodCount;start+=periodsPerPlot){
  const width=Math.min(periodsPerPlot,periodCount-start)*step,fullWidth=left+width;
  const fragment=make('svg',{class:'print-line-chart',width:fullWidth,viewBox:`0 0 ${fullWidth} ${height}`,
   role:'img','aria-label':source.getAttribute('aria-label')});
  const clip=make('svg',{x:left,width,height,overflow:'hidden',viewBox:`${left+start*step} 0 ${width} ${height}`});
  clip.append(make('use',{href:'#'+plotId}));
  fragment.append(clip,make('use',{href:'#'+axisId}));
  section.append(fragment);
 }
 const notices=plot.querySelector('.chart-period-notices ul');
 if(notices)section.append(notices.cloneNode(true));
 const gaps=plot.querySelector('p.warn');
 if(gaps)section.append(gaps.cloneNode(true));
 return section;
}
function chartPrint(container,{caption,isCurrent=()=>true}={}){
 const charts=()=>[...container.querySelectorAll('.metric-plot .chart-plot-scroll > svg')]
  .filter(svg=>compactLineLayouts.has(svg)&&svg.querySelector('.chart-series'));
 if(!charts().length)return;
 const button=document.createElement('button');
 button.type='button';button.className='button secondary';button.textContent='Печать графиков / PDF';
 button.addEventListener('click',()=>{
  if(!button.isConnected||!isCurrent())return;
  const sources=charts();
  if(!sources.length||document.getElementById('referencePrintDocument'))return;
  const print=document.createElement('section'),heading=document.createElement('h1');
  print.id='referencePrintDocument';print.className='print-line-document';
  heading.textContent='Динамика';print.append(heading);
  if(caption){
   const context=document.createElement('p');context.textContent=caption;print.append(context);
  }
  for(const [index,source] of sources.entries())print.append(printableLine(source.closest('.metric-plot'),source,index));
  document.body.append(print);document.body.dataset.referencePrint='document';
  try{window.print();}finally{print.remove();delete document.body.dataset.referencePrint;}
 });
 container.append(button);
}
function horizontalBars(periods,shown,data,metric,root,options,color,redraw,seriesNumbers){
 if(!periods.length||!shown.length)return;
 const pageSize=options.continuous?periods.length:12,pageCount=Math.ceil(periods.length/pageSize);
 const page=Math.max(0,Math.min(pageCount-1,Number.isSafeInteger(options.periodPage)?options.periodPage:0));
 const start=page*pageSize,visible=periods.slice(start,start+pageSize);
 const presentation=window.unifiedOriginal;
 const values=data.flatMap(point=>point?shown.map(name=>point.get(name)?.[metric]).filter(Number.isFinite):[]);
 const scale=presentation.chartNiceScale(values),{min,max}=scale;
 const left=160,right=30,top=54,bottom=57,width=Math.max(740,root.clientWidth||740);
 const barHeight=options.barWidth?.()??13,rowHeight=Math.max(28.5,barHeight+12);
 const plotWidth=width-left-right,groupHeight=shown.length*rowHeight+52.5;
 const height=top+visible.length*groupHeight+bottom;
 const px=v=>left+(v-min)/(max-min)*plotWidth;
 const svg=make('svg',{viewBox:'0 0 '+width+' '+height,role:'img','aria-label':'Горизонтальные столбцы по отчётным периодам'});
 svg.style.minWidth=width+'px';
 const ticks=scale.ticks.map(v=>[px(v),presentation.chartTickLabel(v,scale.step)]);
 for(const [x,label] of ticks){
  svg.append(make('text',{x,y:16,'text-anchor':'middle',fill:'var(--plot-label)','font-size':11,'data-fixed-axis':'top'},label));
 }
 const zero=px(0);
 const numbered=new Set();
 const points=visible.length*shown.length>1000?[]:null;
 const paints=shown.map(name=>({fill:color(name)}));
 const describe=({name,caption,value})=>(options.label?options.label(name):name)+' · '+caption+': '+presentation.fmt(value,metric);
 let hasCompleteValue=false;
 visible.forEach((period,index)=>{
  const originalIndex=start+index,y=top+index*groupHeight,point=data[originalIndex];
  const caption=presentation.displayPeriod(period);
  const heading=make('text',{x:8,y:y+14,fill:'var(--plot-label)','font-size':12,'data-fixed-axis':'left'},caption);
  heading.append(make('title',{},caption));svg.append(heading);
  const gridTop=y+18,gridBottom=gridTop+shown.length*rowHeight;
  for(const [x] of ticks)svg.append(make('line',{x1:x,y1:gridTop,x2:x,y2:gridBottom,stroke:'var(--grid)'}));
  svg.append(make('line',{x1:zero,y1:gridTop,x2:zero,y2:gridBottom,stroke:'var(--axis)'}));
  if(!point){
   svg.append(make('text',{x:left+8,y:y+32,fill:'var(--warning)','font-size':11},
    typeof options.pointNotice==='function'&&options.pointNotice(originalIndex,shown)||'Нет полного отчёта'));
   return;
  }
  shown.forEach((name,j)=>{
   const item=point.get(name),v=item?.[metric],ybar=y+21+j*rowHeight;
   const reason=metric==='average'?presentation.averageQuantityReason(item?.count):'';
   if(Number.isFinite(v)||reason)hasCompleteValue=true;
   if(!Number.isFinite(v)){
    svg.append(make('text',{x:left+8,y:ybar+11,fill:'var(--warning)','font-size':11},reason?'— '+reason:'— нет данных'));
    return;
   }
   if(seriesNumbers&&!numbered.has(name)){
    svg.append(make('text',{x:left-8,y:ybar+11,'text-anchor':'end',fill:'var(--text)','font-size':11,'aria-hidden':'true'},seriesNumbers.get(name)));
    numbered.add(name);
   }
   const x=px(v);
   const rect={x:Math.min(x,zero),y:ybar,width:Math.max(1,Math.abs(x-zero)),height:barHeight};
   if(points){points.push({...rect,index,series:j,name,caption,value:v,paint:paints[j]});return;}
   const mark=make('rect',{...rect,rx:2,...paints[j],tabindex:0});
   const accessible=describe({name,caption,value:v});
   mark.dataset.chartTooltip=accessible;mark.setAttribute('aria-describedby','chartTooltip');mark.setAttribute('aria-label',accessible);mark.append(make('title',{},accessible));svg.append(mark);
  });
 });
 if(points)compactHorizontalBars(root,svg,points,{left,top,groupHeight,describe});
 chartPlot(root,svg,'horizontal-bar-scroll',left,top,options.chartHeight?.());
 if(pageCount>1){
  chartPager(root,'chart-periods',{index:page,size:pageSize,count:visible.length,total:periods.length,
   axis:'x',label:'Периоды горизонтальной диаграммы',go:index=>{options.periodPage=index;redraw();}});
 }
 const legend=document.createElement('div');legend.className='chart-legend';
 for(const name of shown){
  const label=options.label?options.label(name):name,item=document.createElement('span');
  item.textContent=seriesNumbers?seriesNumbers.get(name)+' · '+label:label;item.title=label;
  item.style.setProperty('--series',color(name));legend.append(item);
 }
 chartLegend(root,legend);
 if(!hasCompleteValue){const message=document.createElement('p');message.className='muted small';message.textContent='Нет полных данных за показанные периоды. Пропуски не заменены нулями.';root.append(message);}
}
window.unifiedChartPager=chartPager;
window.unifiedChartPlot=chartPlot;
window.unifiedPeriodCursor=periodCursor;
window.unifiedChartLegend=chartLegend;
window.unifiedChartPrint=chartPrint;
window.unifiedHorizontalBars=horizontalBars;
window.unifiedCompactHorizontalBars=compactHorizontalBars;
window.unifiedRoundedBarSegment=roundedBarSegment;
if(typeof module==='object'&&module?.exports)module.exports={horizontalBars};
})();
