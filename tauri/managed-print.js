/* A separate print tree has no screen viewport, sticky header or collapsed
   row. Build it before checking the revision and opening the system dialog. */
(function () {
  'use strict';
  const {el,byId} = window.managedElements;
  let pending, attached;

  function stripes(block) {
    const width = block.headers.length;
    const keys = Array.from({length:width},(_,i)=>i);
    if (width <= 7) return [keys];
    const repeat = block.kind === 'detail' ? 4 : 1;
    const result = [];
    for (let i=repeat; i<width; i+=7-repeat) {
      result.push([...keys.slice(0,repeat),...keys.slice(i,i+7-repeat)]);
    }
    return result;
  }

  function graph(block) {
    const {bars} = block;
    if (!bars) return null;
    const max = bars.reduce((n,v)=>Math.max(n,Math.abs(v??0)),0);
    const signed = bars.some(v=>v!=null && v<0);
    return i=>{
      const value=bars[i];
      if (value == null) return null;
      const size=max?Math.abs(value)/max*(signed?50:100):0;
      const origin=signed?50:0;
      const mark=el('span',{className:block.style==='dot'?'dot':'band'});
      mark.style.left=(origin+(value<0?-size:block.style==='dot'?size:0))+'%';
      if (block.style!=='dot') mark.style.width=size+'%';
      return el('span',{className:'md-print-bar','aria-hidden':true,'data-signed':signed},mark);
    };
  }

  function printTable(block, ids) {
    const mark=graph(block);
    const row = (cells,i) => {
      const total = i == null;
      const tr = el('tr',{className:total?'md-print-total':''});
      for (const k of ids) {
        const value = cells[k];
        const cell = el('td',{className:block.numbers.includes(k)?'num':''},value);
        if (!total && mark && k===block.numbers[0]) {
          const bar=mark(i);
          if (bar) cell.append(bar);
        }
        if (value.length>450 || value.split('\n',12).length>10) tr.classList.add('md-long-row');
        tr.append(cell);
      }
      return tr;
    };
    const body = el('tbody',{},block.rows.map(row));
    // A normal last row avoids the repeating print footer in Chromium.
    if (block.footer) body.append(row(block.footer));
    const header = el('thead',{},el('tr',{},ids.map(i=>el('th',{scope:'col'},block.headers[i]))));
    const grid = el('table',{'aria-label':block.title}, header, body);
    if (block.kind==='detail') {
      const colgroup=el('colgroup');
      for (const k of ids) {
        const col=el('col');
        if (k<4) col.style.width=[13,13,14,24][k]+'%';
        colgroup.append(col);
      }
      grid.prepend(colgroup);
    }
    return grid;
  }

  function build({meta,blocks}) {
    const root=el('section',{id:'referencePrintDocument',className:'md-print'});
    for (const [label,text] of meta) {
      root.append(el(label==='Вариант'?'h1':'p',{},el('strong',{},label+' '),text));
    }
    for (const block of blocks) {
      const section=el('section',{'data-block':block.kind},el('h2',{},block.title));
      if (block.caption) section.append(el('p',{className:'md-print-caption'},block.caption));
      for (const ids of stripes(block)) section.append(printTable(block,ids));
      root.append(section);
    }
    return root;
  }

  function clear() {
    if (pending) clearTimeout(pending.timer);
    pending=null;
  }

  function show(root,valid) {
    clear();
    pending={root,valid,timer:setTimeout(clear,60000)};
    // WebView2 is allowed to dispatch beforeprint after print() returns.
    try { window.print(); } catch (e) { clear(); throw e; }
  }

  function attach() {
    const request=pending;
    clear();
    if (document.body.dataset.referencePrint || byId('referencePrintDocument')) return;
    if (request?.valid()) attached=request.root;
    else if (byId('refRoot')?.matches('[data-managed-report]:not([data-management-open],[data-report-editor],[data-settings-page])') &&
        !byId('managedSummary')?.hidden && !document.querySelector('dialog[open]')) {
      // A native accelerator bypassing keydown cannot await a page read.
      attached=el('section',{id:'referencePrintDocument',className:'md-print'},
        el('h1',{},'Для печати выберите «Печать и PDF» в сводке'),
        el('p',{},'Сначала нужно проверить ревизию и подготовить все строки отчёта.'));
    } else return;
    document.body.append(attached);
    document.body.dataset.referencePrint='document';
  }

  function detach() {
    if (!attached) return;
    attached.remove();
    attached=null;
    if (!byId('referencePrintDocument')) delete document.body.dataset.referencePrint;
  }

  window.addEventListener('beforeprint',attach,true);
  window.addEventListener('afterprint',detach,true);
  document.addEventListener('pointerdown',clear,true);
  document.addEventListener('keydown',event=>{
    clear();
    if (!(event.ctrlKey || event.metaKey) || event.altKey || event.shiftKey || event.code!=='KeyP') return;
    const button=byId('mdPrint');
    if (button?.checkVisibility() && !document.querySelector('dialog[open]')) {
      event.preventDefault();
      event.stopImmediatePropagation();
      button.click();
    }
  },true);
  window.managedPrint=Object.freeze({build,show});
})();
