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
    assert.doesNotMatch(block, /needs: quick-checks/);
    assert.match(block, /fail-fast: false/);
    assert.match(block, /cache-on-failure: false/);
    assert.match(block, /prefix-key: .*pull_request.number.*matrix.lane.*Cargo.lock/);
    assert.match(block, /timeout-minutes: 65\b/);
  }
  for (const crate of ['src-tauri', 'import-core', 'storage-core']) {
    assert.ok(rust.includes('cargo test --locked --manifest-path tauri/' + crate + '/Cargo.toml'));
  }
  assert.match(rust, /storage::shared_folder::tests/);
  for (const command of ['windows_icon.ps1','windows_shared_smoke.py','windows_smoke.py']) {
    assert.ok(installer.includes(command), command);
  }
  assert.match(rust, /lane: \[app, storage\]/);
  assert.match(installer, /lane: \[shared, desktop\]/);
  assert.match(installer, /id: shared_gui_smoke\s+if: .*matrix.lane != 'desktop'/);
  assert.match(installer, /id: personal\s+if: .*matrix.lane != 'shared'/);
  assert.match(installer, /if: github\.ref != 'refs\/heads\/work\/tauri-dropdown-updates-20261117'/);
  assert.match(job('windows-signed'), /if: github\.ref == 'refs\/heads\/work\/tauri-dropdown-updates-20261117'\s+needs: quick-checks/);
  assert.match(job('windows-signed'), /steps: \*package-steps/);
  assert.match(installer, /steps: &package-steps/);
  assert.doesNotMatch(job('preview-native'), /needs: quick-checks/);
  const gate = job('verify-and-build');
  assert.match(gate, /needs: \[quick-checks, windows-rust, windows-package, windows-signed, preview-native\]/);
  assert.match(gate, /if: always\(\)/);
  for (const id of ['quick-checks', 'windows-rust', 'windows-package', 'windows-signed', 'preview-native']) {
    assert.ok(gate.includes('needs.' + id + '.result'));
  }
  assert.match(gate, /NEEDS: .*toJSON\(needs\)/);
  assert.match(gate, /node tauri\/tests\/windows-ci.cjs gate/);
  assert.match(gate, /"\$result" == success .*exit 1/);
  assert.match(gate, /"\$REVIEW" == passed \|\| "\$REVIEW" == initial .*exit 1/);
});

const {gate, receipt, required, outcomes, preview, checkTests} = require('./windows-ci.cjs');
const env = {
  GITHUB_SHA: 'a'.repeat(40), GITHUB_RUN_ID: '123', GITHUB_RUN_ATTEMPT: '2',
  GITHUB_EVENT_NAME: 'pull_request', GITHUB_REPOSITORY: 'synthetic/example', MODE: 'compare',
};
const expected = {
  'quick-checks': ['renderer'],
  'windows-rust': ['app', 'storage'],
  'windows-package': ['shared', 'desktop'],
  'preview-native': ['coverage_app', 'coverage_storage', 'installed'],
};
function complete() {
  const needs = {'windows-signed': {result: 'skipped'}};
  for (const [job, lanes] of Object.entries(expected)) {
    needs[job] = {result: 'success', outputs: {}};
    for (const lane of lanes) needs[job].outputs[lane] = receipt(lane, env);
  }
  needs['quick-checks'].outputs.review = 'passed';
  return needs;
}

const invalid = [undefined, 'failure', 'skipped', 'cancelled', 'timed_out'];
for (const [job, lanes] of Object.entries(expected)) {
  test('aggregate rejects every incomplete result of ' + job, () => {
    for (const result of invalid) {
      const needs = complete();
      if (result) needs[job].result = result;
      else delete needs[job];
      assert.throws(() => gate(needs, env), {message: new RegExp(job)});
    }
  });
  for (const lane of lanes) {
    test('gate requires current ' + lane + ' and each successful step even after upload', () => {
      const needs = complete();
      const outputs = needs[job].outputs;
      delete outputs[lane];
      assert.throws(() => gate(needs, env));
      for (const wrong of ['other', lane + ':old', receipt(lane, {...env, GITHUB_RUN_ATTEMPT: '1'}),
        receipt(lane, {...env, GITHUB_SHA: 'b'.repeat(40)}), receipt(lane, {...env, GITHUB_RUN_ID: '124'})]) {
        outputs[lane] = wrong;
        assert.throws(() => gate(needs, env));
      }
      const ids = required(lane, env);
      assert.ok(ids.length);
      assert.equal(ids.length, new Set(ids).size);
      const steps = Object.fromEntries(ids.map(id => [id, {outcome: 'success', conclusion: 'success'}]));
      outcomes(ids, steps);
      for (const id of ids) {
        for (const outcome of invalid) {
          const damaged = {...steps, [id]: {outcome, conclusion: 'success'}};
          if (!outcome) delete damaged[id];
          assert.throws(() => outcomes(ids, damaged), {message: new RegExp(id)});
        }
      }
    });
  }
}
test('full verification passes and an unresolved visual review blocks it', () => {
  gate(complete(), env);
  const needs = complete();
  for (const review of ['', 'required', undefined, 'failed', 'initial']) {
    needs['quick-checks'].outputs.review = review;
    assert.throws(() => gate(needs, env), /visual review/);
  }
});
test('failed, empty and duplicated test sets cannot be masked by a total', () => {
  checkTests('test a ... ok\ntest b ... ok', 2, 'rust');
  assert.throws(() => checkTests('', 1, 'rust'));
  assert.throws(() => checkTests('test a ... ok\ntest a ... ok', 2, 'rust'));
  assert.throws(() => checkTests('test a ... FAILED', 1, 'rust'));
  assert.throws(() => checkTests('test a ... ok\ntest b ... ignored', 1, 'rust'));
  const names = [
    'WebView2 DevTools is enabled only in the non-distributable GUI test configuration',
    'Windows verification keeps native tests and packaging mandatory on cold runners',
    'remote workflow actions resolve to immutable commits',
    'all eight receipts have real producers and the reusable workflows forward them',
  ];
  const spec = () => names.map(id => '✔ ' + id + ' (1ms)').join('\n') + '\nℹ tests 4\nℹ pass 4';
  checkTests(spec(), 4, 'node');
  names[2] = names[0];
  assert.throws(() => checkTests(spec(), 4, 'node'));
  assert.throws(() => checkTests('ℹ tests 0\nℹ pass 0', 1, 'node'));
  assert.throws(() => checkTests('ℹ tests 2\nℹ pass 1', 2, 'node'));
  assert.throws(() => checkTests('test_x (suite.x) ... ok\ntest_x (suite.x) ... ok', 2, 'python'));
});
test('Preview requires both reports, correct checkout, profile and exact executable bytes', () => {
  const files = new Map();
  const put = (file, value) => files.set(file, Buffer.from(value));
  const read = file => {
    assert.ok(files.has(file), file);
    return files.get(file);
  };
  put('setup.exe', 'example');
  const hash = require('node:crypto').createHash('sha256').update('example').digest('hex');
  const proof = {repository: env.GITHUB_REPOSITORY, run: '123', commit: env.GITHUB_SHA, launches: 2,
    version: '1', model: 'parts-only', installerSha256: hash, diagnostic: false, signed: false};
  const check = () => preview('synthetic', {...env, PREVIEW_HASH: hash}, '1', read);
  assert.throws(check, /verification.json/);
  put('verification.json', JSON.stringify(proof));
  assert.throws(check, /SHA256SUMS/);
  put('SHA256SUMS', hash + '  setup.exe');
  check();
  for (const change of [{run: '9'}, {commit: 'b'.repeat(40)}, {model: 'other'}, {diagnostic: true}]) {
    put('verification.json', JSON.stringify({...proof, ...change}));
    assert.throws(check);
  }
  put('verification.json', JSON.stringify(proof));
  put('setup.exe', 'replacement');
  assert.throws(check);
  const forged = require('node:crypto').createHash('sha256').update('replacement').digest('hex');
  put('SHA256SUMS', forged + '  setup.exe');
  put('verification.json', JSON.stringify({...proof, installerSha256: forged}));
  assert.throws(check, /built installer/);
});

test('signed preview keeps both checks behind the original precondition', () => {
  const signed = {...env, GITHUB_REF: 'refs/heads/work/tauri-dropdown-updates-20261117', GITHUB_EVENT_NAME: 'push'};
  const needs = complete();
  assert.throws(() => gate(needs, signed));
  needs['windows-signed'] = needs['windows-package'];
  needs['windows-package'] = {result: 'skipped'};
  gate(needs, signed);
  for (const result of invalid) {
    needs['windows-signed'].result = result;
    assert.throws(() => gate(needs, signed));
  }
  assert.ok(required('shared', signed).includes('signed_build'));
  assert.ok(required('desktop', signed).includes('signed_save'));
});

test('all eight receipts have real producers and the reusable workflows forward them', () => {
  const read = name => fs.readFileSync(path.resolve(__dirname, '../../.github/workflows', name), 'utf8');
  const native = read('preview-native.yml');
  const renderer = read('preview-renderer.yml');
  assert.match(native, /lane: \[coverage_app, coverage_storage\]/);
  assert.match(native, /fail-fast: false/);
  assert.match(native, /'import-core', 'src-tauri'.*'storage-core'/);
  assert.match(renderer, /steps\.compare\.outputs\.review != 'required'/);
  assert.match(workflow, /needs\.quick-checks\.outputs\.review == 'required'/);
  for (const [job, lanes] of Object.entries(expected)) {
    const source = job === 'quick-checks' ? renderer : job === 'preview-native' ? native : workflow;
    for (const lane of lanes) {
      for (const step of required(lane, env)) assert.ok(source.replaceAll('\r', '').includes('id: ' + step + '\n'), step);
      assert.ok(source.includes('steps.verified.outputs.' + lane), lane);
      if (source !== workflow) assert.ok(source.includes('.outputs.' + lane + ' }}'), lane);
    }
  }
});

test('repeating one receipt in place of the other cannot satisfy the matrix', () => {
  const needs = complete();
  needs['windows-package'].outputs.desktop = needs['windows-package'].outputs.shared;
  assert.throws(() => gate(needs, env), /desktop/);
});
