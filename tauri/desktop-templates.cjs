'use strict';

// Slots live in the shared document. Their default contents are the browser
// controls. Every slot has exactly one named desktop template.
function templates(text) {
  const entries = new Map();
  for (const [, id, content] of text.matchAll(/<template id="([\w-]+)">([\s\S]*?)<\/template>/g)) {
    if (entries.has(id)) throw Error('Duplicate template: ' + id);
    entries.set(id, content);
  }
  return entries;
}

function include(template, parts) {
  return template.split(/<!-- @include ([\w-]+) -->/g).map((item, i) => {
    if (i % 2 === 0) return item;
    if (!parts.has(item)) throw Error('Missing or duplicate include: ' + item);
    const value = parts.get(item);
    parts.delete(item);
    return value;
  }).join('');
}

function renderDesktop(source, read, assets) {
  const slots = templates(read('desktop-panels.html'));
  const shell = templates(read('reference-shell.html')).get('reference-shell-template');
  if (!shell) throw Error('Missing desktop interface template');
  const parts = new Map(Object.entries(assets));
  parts.set('databasePanel', read('database-panel.html'));
  const stack = [{children: []}];
  for (const token of source.split(/(<!-- @(?:slot [\w-]+|end) -->)/g)) {
    const slot = /^<!-- @slot ([\w-]+) -->$/.exec(token);
    if (slot) {
      const id = slot[1];
      if (!slots.has(id)) throw Error('Missing or duplicate slot: ' + id);
      stack.push({id, template: slots.get(id), children: []});
      slots.delete(id);
    } else if (token === '<!-- @end -->') {
      if (stack.length === 1) throw Error('Unexpected slot end');
      const {id, template, children} = stack.pop();
      if (id === 'workspace') {
        const layout = new Map([['native', children.join('')]]);
        parts.set('shell', include(shell, layout));
        if (layout.size) throw Error('Missing native content slot');
      }
      stack.at(-1).children.push(include(template, parts));
    } else {
      stack.at(-1).children.push(token);
    }
  }
  if (slots.size || stack.length !== 1) throw Error('Unmatched slot: ' + (stack.at(-1).id || [...slots]));
  if (parts.size) throw Error('Unused desktop includes: ' + [...parts.keys()]);
  return stack[0].children.join('');
}

module.exports = {renderDesktop};
