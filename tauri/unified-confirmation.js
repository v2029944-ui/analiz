(function(){
'use strict';

// The caller renders the dialog and owns the action and workspace checks.
window.showDesktopConfirmation=function({dialog,host,initialFocus,choices,dismissed,opener}){
 return new Promise((resolve,reject)=>{
  let answer=dismissed;
  for(const [button,value] of choices){
   button.addEventListener('click',()=>{
    if(!dialog.open)return;
    answer=value;
    dialog.close();
   });
  }
  dialog.addEventListener('cancel',event=>{event.preventDefault();dialog.close();});
  dialog.addEventListener('close',()=>{
   dialog.remove();
   if(opener?.isConnected&&!opener.disabled)opener.focus({preventScroll:true});
   resolve(answer);
  },{once:true});
  host.append(dialog);
  try{dialog.showModal();initialFocus.focus();}
  catch(error){dialog.remove();reject(error);}
 });
};
})();
