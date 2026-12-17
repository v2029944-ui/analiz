'use strict';
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const ts = require('typescript');
const root = path.resolve(__dirname, '..');
const read = name => fs.readFileSync(path.join(root, name), 'utf8');
const shell = read('reference-shell.html');

test('every page has its accessible name even before the workspace starts', () => {
  const labels = {};
  for (const [button, key] of shell.matchAll(/<button\b[^>]*data-page="(\w+)"[^>]*>/g)) {
    labels[key] = button.match(/aria-label="([^"]+)"/)?.[1];
  }
  assert.deepEqual(labels, {
    s1: 'Сводка', s2: 'Анализ изменений', upload: 'Отчёты', groups: 'Группы работ',
    databases: 'Базы данных', storage: 'Настройки', chartPanel: 'Динамика',
    structurePanel: 'Состав работ', comparison: 'Сравнение', usualPanel: 'Отклонения',
    regularityPanel: 'Частота',
  });
});

test('summary metrics are unique and do not depend on the order of cards', () => {
  const cards = shell.match(/<div\b[^>]*class="[^"]*\bmetric-card\b[^"]*"[^>]*>/g);
  assert.deepEqual(cards.map(tag => tag.match(/data-metric="(\w+)"/)?.[1]).sort(),
    ['amount', 'average', 'count']);
});

test('source preset names match the desktop workspace', () => {
  const select = read('../index.html').match(/<select id="appearancePreset"[^>]*>(.*?)<\/select>/s)[1];
  const options = Object.fromEntries([...select.matchAll(/<option value="(\w+)"[^>]*>([^<]+)</g)]
    .filter(([, key]) => key !== 'custom').map(([, key, label]) => [key, label]));
  const features = Object.fromEntries([...read('workspace/appearance.tsx').matchAll(/key: '(\w+)', name: '([^']+)'/g)]
    .map(([, key, label]) => [key, label]));
  assert.equal(Object.keys(features).length, 6);
  assert.deepEqual(options, features);
});

// Resolve direct DOM queries and local aliases. Updating children (e.g. the delta)
// and moving an existing node must remain legal.
function destructiveWrites(source) {
  const file = ts.createSourceFile('shell.js', source, ts.ScriptTarget.Latest, true);
  const targets = /(?:#?(?:navigationPlace|divisionChart|styleChoices|appearancePreset|refSettings)|\.metric-card|\.workspace-link|\[data-print-report\]|\.filter-fold\s*>\s*summary|\.data-card\s+\.card-heading\s+button)(?:\[[^\]]+\])*$/;
  const aliases = new Set();
  const failures = [];
  function isTarget(node) {
    if (ts.isIdentifier(node)) return aliases.has(node.text);
    if (ts.isElementAccessExpression(node)) return isTarget(node.expression);
    if (!ts.isCallExpression(node)) return false;
    const selector = node.arguments[0];
    return selector && ts.isStringLiteralLike(selector) && targets.test(selector.text) &&
      /^(getElementById|querySelector(All)?|byId|\$|all)$/.test(node.expression.getText(file).split('.').pop());
  }
  function visit(node) {
    if (ts.isVariableDeclaration(node) && node.initializer && ts.isIdentifier(node.name)) {
      if (isTarget(node.initializer)) aliases.add(node.name.text);
      else aliases.delete(node.name.text);
    }
    const access = ts.isCallExpression(node) ? node.expression :
      ts.isBinaryExpression(node) && node.operatorToken.kind === ts.SyntaxKind.EqualsToken ? node.left : null;
    if (access && ts.isPropertyAccessExpression(access) &&
        ['replaceChildren', 'replaceWith', 'remove', 'innerHTML', 'outerHTML'].includes(access.name.text) &&
        isTarget(access.expression)) failures.push(node.getText(file));
    ts.forEachChild(node, visit);
  }
  visit(file);
  return failures;
}

test('the portal guard catches direct replacement and clearing through an alias', () => {
  for (const action of ['.replaceChildren()', '.innerHTML = ""', '.remove()', '.replaceWith(other)']) {
    assert.equal(destructiveWrites("document.getElementById('navigationPlace')" + action).length, 1);
    assert.equal(destructiveWrites("const card = all('#s1 .metric-card')[0]; card" + action).length, 1);
  }
  assert.deepEqual(destructiveWrites("const card = $('.metric-card'); card.querySelector('.metric-delta').replaceChildren(); rail.append(card)"), []);
});

test('desktop scripts preserve workspace roots and portal targets', () => {
  for (const name of fs.readdirSync(root).filter(name => name.endsWith('.js'))) {
    assert.deepEqual(destructiveWrites(read(name)), [], name);
  }
});
