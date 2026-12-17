'use strict';

// Static native response fixture. Status, coverage and totals are supplied by each case.
function reportCalendar(year,{months={},days={},annual={},known_quality=false}={}){
 const prefix=String(year).padStart(4,'0');
 const pad=n=>String(n).padStart(2,'0');
 const point=(stamp,length,extra)=>({start:prefix+'-'+stamp,days:length,missing:length,available_reports:0,
  complete:false,total:{count:null,amount:null},available_total:{count:null,amount:null},...extra});
 const calendar=Array.from({length:12},(_,index)=>{
  const key=pad(index+1),stamp=key+'-01',custom=months[key];
  const last=new Date(prefix+'-'+stamp+'T00:00:00Z');
  last.setUTCMonth(index+1,0);
  const length=last.getUTCDate();
  return {status:'missing',loaded:0,reports:0,warnings:0,sources:[],warned:false,unknown_quality:false,...custom,
   point:point(stamp,length,custom?.point),
   days:Array.from({length},(_,d)=>{
    const date=key+'-'+pad(d+1),value=days[date];
    return {status:'missing',warned:false,unknown_quality:false,outside_selection:false,zero:false,
     ...value,point:point(date,1,value?.point)};
   })};
 });
 return {months:calendar,annual:point('01-01',calendar[1].days.length===29?366:365,annual),known_quality};
}
if(typeof module!=='undefined')module.exports=reportCalendar;
else window.reportCalendar=reportCalendar;
