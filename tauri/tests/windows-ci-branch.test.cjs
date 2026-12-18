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

test('Windows verification keeps native tests and packaging mandatory on cold runners', () => {
  const jobs = workflow.split(/^  (?=[\w-]+:\r?$)/m);
  const job = id => jobs.find(block => block.startsWith(id + ':'));
  const rust = job('windows-rust'), installer = job('windows-package');
  for (const block of [rust, installer]) {
    assert.match(block, /needs: quick-checks/);
    assert.match(block, /timeout-minutes: 65\b/);
  }
  for (const crate of ['src-tauri', 'import-core', 'storage-core']) {
    assert.ok(rust.includes('cargo test --locked --manifest-path tauri/' + crate + '/Cargo.toml'));
  }
  assert.match(rust, /storage::shared_folder::tests/);
  for (const command of ['windows_icon.ps1','windows_shared_smoke.py','windows_smoke.py']) {
    assert.ok(installer.includes(command), command);
  }
  const gate = job('verify-and-build');
  assert.match(gate, /needs: \[quick-checks, windows-rust, windows-package, preview-native\]/);
  assert.match(gate, /if: always\(\)/);
  for (const id of ['quick-checks', 'windows-rust', 'windows-package', 'preview-native']) {
    assert.ok(gate.includes('needs.' + id + '.result'));
  }
  assert.match(gate, /"\$result" == success .*exit 1/);
  assert.match(gate, /"\$REVIEW" == passed \|\| "\$REVIEW" == initial .*exit 1/);
});
