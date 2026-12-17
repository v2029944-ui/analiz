'use strict';
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');

const workflow = fs.readFileSync(path.resolve(__dirname, '../../.github/workflows/tauri-windows.yml'), 'utf8');
const branch = 'develop/analiz-2';
const ref = "github.ref == 'refs/heads/" + branch + "'";

test('Windows CI runs on development pushes and cancels superseded runs', () => {
  const branches = workflow.match(/^  push:\s+branches: \[([^\]]+)\]/m)?.[1].split(',').map(s => s.trim());
  assert.ok(branches?.includes(branch), 'Missing push trigger for ' + branch);
  assert.ok(workflow.match(/^  cancel-in-progress: (.+)$/m)?.[1].includes(ref), 'Missing concurrency guard');
});

const steps = workflow.split(/^      - /m).slice(1);
for (const [step, key] of [
  ['id: gui_smoke_build', 'if'],
  ['uses: actions/setup-python@', 'if'],
  ['name: Test SQLite recovery rehearsal on copies', 'if'],
  ['name: Run installed Windows application with real WebView2', 'ANALIZ_SMOKE_UNSIGNED_CI'],
  ['name: Upload isolated Windows GUI smoke diagnostics', 'if'],
]) {
  test('Windows CI includes ' + branch + ' in ' + step, () => {
    const block = steps.find(s => s.includes(step));
    const condition = block?.split(/\r?\n/).find(line => line.trimStart().startsWith(key + ':'));
    assert.ok(condition?.includes(ref), 'Missing ' + branch + ' in ' + key);
  });
}
