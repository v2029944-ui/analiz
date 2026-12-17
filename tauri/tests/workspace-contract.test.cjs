'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const ts = require('typescript');
const {buildUnified} = require('../unified-build.cjs');

test('the build rejects missing and ambiguous structural hosts in the shell', t => {
  const read = fs.readFileSync;
  const source = read(path.join(__dirname, '../../index.html'), 'utf8');
  const file = path.resolve(__dirname, '../reference-shell.html');
  const shell = read(file, 'utf8');
  let variant;
  t.mock.method(fs, 'readFileSync', (name, ...args) =>
    name === file ? variant : read(name, ...args));
  for (const id of ['divisionChart', 'desktopNavigation', 'toolsPage', 'managementTabs', 'refSettings']) {
    const marker = 'id="' + id + '"';
    for (const replacement of ['id="missing"', marker + '><span ' + marker + '></span']) {
      variant = shell.replace(marker, replacement);
      assert.throws(() => buildUnified(source), new RegExp(id));
    }
  }
});

test('workspace does not assert non-null DOM nodes or store a second navigation state', () => {
  const workspace = path.resolve(__dirname, '../workspace');
  const violations = [];
  for (const name of fs.readdirSync(workspace).filter(name => name.endsWith('.tsx'))) {
    const text = fs.readFileSync(path.join(workspace, name), 'utf8');
    const file = ts.createSourceFile(name, text, ts.ScriptTarget.Latest, true);
    function visit(node) {
      if (ts.isNonNullExpression(node) || (name === 'index.tsx' && ts.isCallExpression(node) &&
          /^(?:React\.)?use(?:State|Reducer)$/.test(node.expression.getText(file)))) {
        violations.push(name + ': ' + node.getText(file));
      }
      ts.forEachChild(node, visit);
    }
    visit(file);
  }
  assert.deepEqual(violations, []);
});
