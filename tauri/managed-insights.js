/* Native results supply the labels and exact values. Only bar geometry is scaled here. */
(function () {
  'use strict';
  const {el, box, note, button} = window.managedElements;
  const ids = {trend: 'mdTrend', comparison: 'mdComparison', detail: 'mdDetail'};

  function scale(values) {
    let extent = 0;
    let signed = false;
    for (const value of values) {
      if (!Number.isFinite(value)) continue;
      extent = Math.max(extent, Math.abs(value));
      if (value < 0) signed = true;
    }
    const origin = signed ? 50 : 0;
    return value => {
      if (!Number.isFinite(value)) return null;
      const width = extent ? Math.abs(value) / extent * (100 - origin) : 0;
      const fill = el('span', {className:'md-insight-fill'});
      fill.style.width = width + '%';
      fill.style.left = (value < 0 ? origin - width : origin) + '%';
      return el('span', {
        className:'md-insight-track', 'aria-hidden':true,
        'data-signed':signed, 'data-sign':Math.sign(value)
      }, fill);
    };
  }

  function table(block, label, description) {
    const numeric = new Set(block.numbers);
    const bars = block.kind === 'trend' && block.bars;
    const meter = bars ? scale(bars) : null;
    const cellClass = i => numeric.has(i) ? 'md-insight-number' : 'md-insight-text';
    const columns = block.headers.map((text,i) =>
      el('th',{scope:'col',className:cellClass(i),'data-long':text.length > 48 || undefined},text));
    const row = (cells,index) => el('tr',{},cells.map((text,i) => {
      if (i === 0) return el('th',{scope:'row',className:cellClass(i)},text);
      // Keep a long literal reachable without stretching all its peers over thousands of lines.
      if (block.kind === 'detail' && i === 3 && (text.length > 300 || text.split('\n',9).length > 8)) {
        return el('td',{className:cellClass(i)},el('span',{
          className:'md-insight-literal',tabIndex:0,role:'region','aria-label':'Полное название работы'
        },text));
      }
      const bar = meter && index != null && i === block.numbers[0] ? meter(bars[index]) : null;
      return el('td',{className:cellClass(i)},text,bar);
    }));
    const grid = el('table',{'aria-labelledby':label,'aria-describedby':description},
      el('thead',{},el('tr',{},columns)), el('tbody',{},block.rows.map(row)),
      block.footer ? el('tfoot',{},row(block.footer)) : null);
    return el('div',{
      className:'md-scroll md-insight-scroll', tabIndex:0, role:'region', 'aria-labelledby':label
    },grid);
  }

  function pager({offset,limit,count}, visible, onPage) {
    const previous = button('Предыдущая',() => onPage(Math.max(0,offset-limit)),'mdDetailPrev');
    const next = button('Следующая',() => onPage(offset+limit),'mdDetailNext');
    previous.disabled = offset <= 0;
    next.disabled = offset+limit >= count;
    const range = visible ? 'Строки '+(offset+1)+'–'+(offset+visible)+' из '+count : 'Всего 0 строк';
    return el('nav',{className:'md-insight-pages','aria-label':'Страницы детализации'},
      el('span',{role:'status'},range),
      box('md-actions',previous,next));
  }

  function render(block, onPage) {
    if (!Object.hasOwn(ids,block.kind)) throw Error('Неизвестный блок отчёта.');
    const id = ids[block.kind];
    const heading = el('h2',{id:id+'Heading',tabIndex:-1},block.title);
    const caption = block.caption ? el('p',{id:id+'Caption',className:'md-note'},block.caption) : null;
    return el('section',{
      id, className:'md-card md-insight', 'data-block':block.kind, 'aria-labelledby':heading.id
    },
    box('md-insight-heading',heading,caption),
    table(block,heading.id,caption?.id),
    block.rows.length ? null : note('Нет строк для выбранных условий.'),
    block.page ? pager(block.page,block.rows.length,onPage) : null);
  }

  window.managedInsights = Object.freeze({render});
})();
