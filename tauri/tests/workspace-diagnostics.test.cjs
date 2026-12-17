'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const {diagnostics, rootOptions, setDiagnosticRoute} = require('../workspace/diagnostics.ts');

test('React root records all error kinds, deferring only to its own boundary', t => {
  const output = t.mock.method(console, 'error', () => {});
  class OwnBoundary { componentDidCatch() {} }
  const hooks = rootOptions('навигация', OwnBoundary);
  const info = {componentStack: '\n    at Menu (file:///private/location.js:17:9)'};
  const fault = new TypeError('private data');
  setDiagnosticRoute('s2', '');
  hooks.onCaughtError(fault, {...info, errorBoundary: new OwnBoundary()});
  assert.equal(diagnostics().length, 0);
  hooks.onCaughtError(fault, {...info, errorBoundary: {componentDidCatch() {}}});
  hooks.onUncaughtError(fault, info);
  hooks.onRecoverableError(fault, info);
  const rows = diagnostics();
  assert.deepEqual(rows.map(row => row.kind), ['caught', 'uncaught', 'recoverable']);
  assert.ok(rows.every(row => row.route === 's2/' && row.componentStack === 'Menu'));
  assert.doesNotMatch(JSON.stringify(rows), /private/);
  assert.doesNotMatch(JSON.stringify(output.mock.calls.map(call => call.arguments)), /private/);
});
