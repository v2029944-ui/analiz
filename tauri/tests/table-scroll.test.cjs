'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const fs=require('node:fs'),vm=require('node:vm');

function pair(){
 const listeners=new Map();
 function node(){
  return {style:{},scrollLeft:0,scrollWidth:1000,clientWidth:500,
   setAttribute(){},append(){},classList:{add(){}},
   addEventListener(type,fn){if(type==='scroll')listeners.set(this,fn);},
   scroll(){listeners.get(this)();}};
 }
 let track,refresh;
 const viewport=node(),table={parentElement:viewport,matches:()=>false};
 viewport.before=n=>{track=n;};
 const window={};
 vm.runInNewContext(fs.readFileSync(require.resolve('../sql-row-scroll.js'),'utf8'),{
  window,document:{createElement:node},MutationObserver:class{observe(){}},
  ResizeObserver:class{constructor(fn){refresh=fn;}observe(){}}
 });
 window.sqlRowScroll.observeTables({querySelectorAll:()=>[table]});
 return {viewport,track,refresh};
}

for(const source of ['viewport','track'])for(const [first,last] of [[20,55],[430,350],[72.5,72.75]]){
 test(source+' keeps '+last+' when the delayed scroll for '+first+' arrives first',()=>{
  const p=pair(),a=p[source],b=a===p.track?p.viewport:p.track;
  a.scrollLeft=first;a.scroll();assert.equal(b.scrollLeft,first);
  a.scrollLeft=last;b.scroll();
  assert.equal(a.scrollLeft,last);
  a.scroll();b.scroll();a.scroll();
  assert.equal(a.scrollLeft,last);assert.equal(b.scrollLeft,last);
 });
}
test('resizing before track dispatch and vertical-only events do not undo a drag',()=>{
 const {viewport,track,refresh}=pair();
 viewport.scrollLeft=190;viewport.scroll();
 track.scrollLeft=220;refresh();
 assert.equal(track.scrollLeft,220);assert.equal(viewport.scrollLeft,220);
 track.scrollLeft=270;viewport.scrollTop=30;viewport.scroll();
 assert.equal(track.scrollLeft,270);track.scroll();
 assert.equal(viewport.scrollLeft,270);assert.equal(viewport.scrollTop,30);
});
test('rapid reversal and repeated resize preserve position without feedback writes',()=>{
 const {viewport,track,refresh}=pair();
 let writes=0,value=0;
 Object.defineProperty(viewport,'scrollLeft',{get:()=>value,set:v=>{writes++;value=v;}});
 for(const x of [120,320,120,320]){
  track.scrollLeft=x;viewport.scroll();refresh();track.scroll();viewport.scroll();
  assert.deepEqual([track.scrollLeft,viewport.scrollLeft],[x,x]);
 }
 assert.equal(writes,4);
});

test('a hidden track cannot reset the viewport on reappearance',()=>{
 const {viewport,track,refresh}=pair();
 viewport.scrollLeft=165;viewport.scroll();
 viewport.clientWidth=0;refresh();assert.equal(track.hidden,true);
 track.scrollLeft=0;track.scroll();
 viewport.clientWidth=500;refresh();
 assert.equal(track.hidden,false);assert.deepEqual([viewport.scrollLeft,track.scrollLeft],[165,165]);
});
