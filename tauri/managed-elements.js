/* DOM constructors. Workbook text and user labels are only text nodes. */
(function () {
  'use strict';
  const byId = id => document.getElementById(id);

  function el(tag, attrs, ...children) {
    const node = document.createElement(tag);
    for (const [name,value] of Object.entries(attrs || {})) {
      if (value == null) continue;
      if (name.startsWith('aria-') || name.startsWith('data-') || name === 'role') {
        node.setAttribute(name,String(value));
      } else node[name] = value;
    }
    for (const child of children.flat()) if (child != null) node.append(child);
    return node;
  }

  const box = (className,...content) => el('div',{className},...content);
  const note = text => el('p',{className:'md-note'},text);
  const button = (label,onclick,id,primary = false) =>
    el('button',{type:'button',id,onclick,title:label,className:primary?'btn md-action':'btn'},label);
  const field = (label,control) => el('label',{className:'md-field'},el('span',{},label),control);
  const input = (id,value = '',attrs) => el('input',{id,type:'text',value,maxLength:120,...attrs});
  const check = (id,label,checked) =>
    el('label',{className:'md-check'},el('input',{id,type:'checkbox',checked:Boolean(checked)}),el('span',{},label));

  function select(id, options, value) {
    const node = el('select',{id});
    for (const [key,text,disabled] of options) {
      node.append(el('option',{value:String(key),disabled:Boolean(disabled)},text));
    }
    if (value != null) node.value = String(value);
    return node;
  }

  const today = () => {
    const d = new Date();
    const pair = v => String(v).padStart(2,'0');
    return [d.getFullYear(), pair(d.getMonth()+1), pair(d.getDate())].join('-');
  };
  const date = day => day.split('-').reverse().join('.');
  const period = range => !range ? 'Дневных отчётов нет' :
    range.first === range.last ? date(range.first) : date(range.first)+' – '+date(range.last);
  // A detail export can contain 500,000 cells. Reuse one formatter per
  // precision (the definition allows 0 through 8), never the formatted values.
  const formats = new Map();
  function number(value,digits = 2) {
    if (value == null) return '—';
    if (!formats.has(digits)) formats.set(digits,new Intl.NumberFormat('ru-RU',{
      minimumFractionDigits:digits,maximumFractionDigits:digits
    }));
    return formats.get(digits).format(value);
  }
  const withUnit = (label,unit) => unit ? label+' ('+unit+')' : label;
  const title = v => v.classic ? 'Работы · конструктор' : v.name;
  const message = err => String(err?.message || err || 'Не удалось выполнить действие.');
  function explain(spec,classic) {
    const f = spec.formula;
    if (classic) return 'Сумма по полным парам / количество по этим же парам';
    const name = i => 'Σ «'+(spec.fields[i]?.name || '…')+'»';
    if (f.op === 'sum') return name(f.field);
    return name(f.numerator)+' / '+name(f.denominator)+(Number(f.factor) === 1 ? '' : ' × '+(f.factor || '…').replace('.',','));
  }
  window.managedElements = Object.freeze({
    byId,el,box,note,button,field,input,check,select,today,period,number,withUnit,title,message,explain
  });
})();
