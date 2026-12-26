/* Render the selected blocks in the preset order. */
(function () {
  'use strict';
  const {el,box,note,button,title} = window.managedElements;

  function heading(view,item,actions) {
    const head = el('h1',{id:'mdHeading',tabIndex:-1,title:item.name},item.name);
    const controls = box('md-actions',
      button('Обновить',actions.refresh,'mdRefresh'),
      button('Настроить',actions.edit,'mdEditChoice'),
      button('Импорт Excel',actions.import,'mdImportChoice',true));
    return box('md-intro',box('md-title',
      el('span',{className:'md-eyebrow'},title(view)+' · версия '+item.definition),head), controls);
  }

  function table(block) {
    const row = (values, footer = false) => el('tr',{'data-total':footer || undefined},
      el('th',{scope:'row'},values[0]),values.slice(1).map((v,i) =>
        el('td',{className:i+1===block.resultIndex?'md-result':''},v)));
    const grid = el('table',{id:'mdTable','aria-label':block.title},
      el('thead',{},el('tr',{},block.headers.map(text=>el('th',{scope:'col'},text)))),
      el('tbody',{},block.rows.map(values=>row(values))),
      el('tfoot',{},row(block.footer,true)));
    return el('section',{className:'md-card md-table-card','data-block':'table'},
      el('div',{className:'md-scroll',tabIndex:0,role:'region','aria-label':'Таблица сводки'},grid));
  }

  function chart(block) {
    const {bars,style} = block;
    const bound = Math.max(0,...bars.map(n=>Math.abs(n??0)));
    const signed = bars.some(n=>n!=null && n<0);
    const lines = block.rows.map(([name,formatted],i)=>{
      const n = bars[i];
      const mark = el('span',{className:'md-bar'+(n<0?' negative':''),hidden:n==null});
      const width = bound ? Math.abs(n||0)/bound*(signed?50:100) : 0;
      const origin = signed ? 50 : 0;
      if (style === 'dot') mark.style.left=(origin+(n<0?-width:width))+'%';
      else {
        mark.style.width=width+'%';
        mark.style.left=(origin-(n<0?width:0))+'%';
      }
      return el('li',{},el('span',{className:'md-label',title:name},name),
        el('span',{className:'md-track','aria-hidden':true},mark),
        el('strong',{},formatted));
    });
    return el('section',{className:'md-card',id:'mdChart','data-block':'chart',
        'data-style':style,'aria-label':'График по подразделениям'},
      el('h2',{},block.title),el('ul',{className:signed?'md-signed':''},lines),
      box('md-chart-total',el('span',{},block.footer[0]),el('strong',{},block.footer[1])));
  }

  function draw(host, projection, actions) {
    const {meta,blocks} = projection;
    const value = key=>meta.find(([label])=>label===key)?.[1];
    const stamp = el('p',{className:'md-scope',id:'mdScope'},value('Отбор'));
    const formula = box('md-formula',
      box('md-definition',el('strong',{},value('Показатель')),el('span',{},value('Формула'))),
      el('strong',{id:'mdResult'},value('Результат')));
    const warnings = meta.filter(([label])=>label==='Внимание').map(([,text])=>note(text));
    const panels = blocks.map(block=>{
      if (block.kind==='table') return table(block);
      if (block.kind==='chart') return chart(block);
      return window.managedInsights.render(block,actions.page);
    });
    const grid = box('md-results',panels);
    grid.dataset.layout = actions.layout;
    grid.dataset.count = String(blocks.length);
    const tools = window.managedOutput.toolbar(projection,actions);
    host.replaceChildren(...[stamp,value('Описание')?el('p',{className:'md-note',id:'mdDescriptionText'},value('Описание')):null,
      formula,warnings.length?box('md-warning',warnings):null,grid,tools].filter(Boolean));
  }
  window.managedSummary=Object.freeze({heading,draw});
})();
