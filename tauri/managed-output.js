/* Save/print the selected projection, including every page of an explicitly
   included detail block. Never export a partial page as the whole report. */
(function () {
  'use strict';
  const {el,box,button,select,message} = window.managedElements;
  const changed = 'Отбор или база изменились. Обновите сводку и повторите вывод.';
  const excessive = 'Слишком большой отчёт. Сократите период, отберите источники или выведите отдельный блок.';
  const titles = {table:'Таблица',chart:'График',trend:'Динамика',comparison:'Сравнение',detail:'Детализация'};

  async function complete(projection,kind,actions,ensure,progress) {
    const maxCells=500000;
    const selected=projection.blocks.filter(block=>kind==='all' || block.kind===kind);
    if (!selected.length) throw Error('Выберите блок для вывода.');
    // Each page reports the full detail count. Include the other selected
    // blocks before requesting rows, even when detail is ordered first.
    let expected=0;
    for (const {page,headers,rows} of selected) {
      expected+=page ? page.count*headers.length : rows.reduce((sum,row)=>sum+row.length,0);
      if (expected>maxCells) throw Error(excessive);
    }
    const blocks=[];
    let utf16Units=0, cells=0;
    const inspect=rows=>{
      for (const row of rows) {
        cells+=row.length;
        for (const text of row) utf16Units+=text.length;
        if (cells>maxCells || utf16Units>16000000) throw Error(excessive);
      }
    };
    for (const block of selected) {
      const {page,lines} = block;
      if (!page || page.offset===0 && block.rows.length===page.count) {
        inspect(block.rows);
        blocks.push(block);
        continue;
      }
      const rows=[];
      // Reuse the visible first page where possible. An offset page is
      // not the beginning, so the complete output always starts at zero.
      if (!page.offset) {
        inspect(block.rows);
        rows.push(...block.rows);
      }
      while (rows.length<page.count) {
        ensure();
        progress('Готовим строки · '+rows.length+' из '+page.count);
        const batch=await actions.more(rows.length,500);
        ensure();
        const values=lines(batch);
        if (values.length!==Math.min(page.count-rows.length,500)) throw Error(changed);
        inspect(values);
        rows.push(...values);
      }
      blocks.push({...block,rows});
    }
    return {meta:projection.meta,blocks};
  }

  function toolbar(projection,actions) {
    const {stamp,valid,send}=actions;
    const selectBlock=select('mdExportBlock',[
      ['all','Все видимые блоки'],...projection.blocks.map(b=>[b.kind,titles[b.kind]])
    ],'all');
    selectBlock.setAttribute('aria-label','Что вывести в CSV, на печать или в PDF');
    const csv=button('Сохранить CSV',()=>run(false),'mdCsv');
    const print=button('Печать и PDF',()=>run(true),'mdPrint');
    const details=button(projection.blocks.some(b=>b.kind==='detail')?'К детализации':'Детализация',
      actions.details,'mdInsights');
    const restore=actions.temporary?button('К сохранённому виду',actions.restore,'mdResetBlocks'):null;
    const status=el('p',{id:'mdOutputStatus',role:'status',hidden:true});
    const progress=text=>{status.textContent=text;status.hidden=!text;};
    let busy=false, cancelled=false;
    const stop=button('Отменить',()=>{cancelled=true;stop.disabled=true;progress('Отменяем подготовку…');},'mdCancelOutput');
    stop.hidden=true;

    async function run(printing) {
      if (busy || !valid()) return;
      const kind=selectBlock.value, started=actions.visit;
      const stillHere=()=>started===actions.visit && !cancelled && valid() && selectBlock.value===kind;
      const ensure=()=>{ if (!stillHere()) throw Error(changed); };
      busy=csv.disabled=print.disabled=selectBlock.disabled=true;
      cancelled=stop.disabled=stop.hidden=false;
      progress('Сверяем данные отчёта…');
      let sent=false;
      try {
        const result=await complete(projection,kind,actions,ensure,progress);
        ensure();
        if (printing) {
          const root=window.managedPrint.build(result);
          const reply=await send({kind:'verify_output',stamp});
          ensure();
          if (reply.kind!=='current' || ['database','epoch','revision','head'].some(k=>stamp[k]!==reply.stamp?.[k])) {
            throw Error(changed);
          }
          stop.hidden=true;
          progress('Для PDF выберите сохранение в файл в окне печати.');
          window.managedPrint.show(root,stillHere);
          return;
        }
        const sheet={meta:result.meta,blocks:result.blocks.map(({kind,title,caption,headers,rows,footer})=>
          ({kind,title,caption,headers,rows,footer}))};
        progress('Выберите новый файл CSV.');
        const reply=await send({kind:'choose_csv',stamp,sheet});
        if (reply.kind==='cancelled') { progress('Сохранение отменено.'); return; }
        if (reply.kind!=='destination' || !reply.ticket) throw Error(changed);
        // A new selection can arrive while the OS dialog was open. Release
        // that one-use capability without sending a save in this case.
        if (!stillHere()) {
          await send({kind:'dismiss',selection:reply.ticket});
          throw Error(changed);
        }
        stop.hidden=true;
        progress('Сохраняем CSV…');
        sent=true;
        const saved=await send({kind:'save_csv',stamp,ticket:reply.ticket});
        if (saved.kind!=='saved') throw Error('Нет подтверждения записи.');
        progress('CSV сохранён.');
      } catch (error) {
        // The status node belongs to this toolbar alone. Keep it accurate
        // while hidden too. A dispatched save cannot be cancelled retroactively.
        const issue=message(error);
        progress(sent?'Сохранение не подтверждено. Проверьте выбранный файл перед повтором. '+issue:
          cancelled || started!==actions.visit?'Подготовка отменена.':issue);
      } finally {
        const restoreFocus=document.activeElement===stop;
        stop.hidden=true;
        busy=csv.disabled=print.disabled=selectBlock.disabled=false;
        if (restoreFocus && valid()) (printing?print:csv).focus();
      }
    }
    return el('section',{className:'md-output-tools','aria-label':'Детализация и вывод отчёта'},
      box('md-actions',details,restore,selectBlock,csv,print,stop),status);
  }

  window.managedOutput=Object.freeze({toolbar,complete});
})();
