'use strict';
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');

const workflow = fs.readFileSync(path.resolve(__dirname, '../../.github/workflows/tauri-windows.yml'), 'utf8');
const branch = 'develop/analiz-2';
const ref = "github.ref == 'refs/heads/" + branch + "'";

test('Windows CI runs on development pushes and cancels superseded runs', () => {
  // A path-filtered required workflow leaves docs-only PRs waiting forever.
  const safety = fs.readFileSync(path.resolve(__dirname, '../../.github/workflows/pr-safety.yml'), 'utf8');
  for (const source of [workflow, safety]) {
    const lines = source.split(/\r?\n/).filter(line => line.trim() && !line.trimStart().startsWith('#'));
    const pr = lines.indexOf('  pull_request:');
    assert.ok(pr >= 0 && !/^ {3}/.test(lines[pr + 1]), 'Required PR checks must run without filters');
  }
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
    assert.match(block, /prefix-key: .*runner\.os.*runner\.arch.*matrix\.lane.*Cargo\.lock/);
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

const {gate, receipt, required, outcomes, preview, checkTests, checkAppReports,
  rustPlan, rustEvidence, checkRustReports, checkNodeReport} = require('./windows-ci.cjs');

test('a larger Rust report cannot replace or contaminate the other crate log', () => {
  const log = (marker, n) => [marker, ...Array.from({length: n - 1}, (_, i) => 'fixture::' + i)]
    .map(id => 'test ' + id + ' ... ok').join('\n');
  const app = log('storage::activation::personal_switch::tests::rejects_wrong_version_even_with_matching_digest_and_no_fallback_on_missing_live', 645);
  const xlsx = log('catalog_detects_four_layouts_skips_reports_and_deduplicates', 68);
  const verify = (a, b) => checkAppReports(crate => ({'src-tauri': a, 'import-core': b})[crate]);
  verify(app, xlsx);
  assert.throws(() => verify(app, app), /Missing suite marker/);
  assert.throws(() => verify(app, app + '\n' + xlsx.split('\n')[0]), /Mixed Rust reports/);
  assert.throws(() => verify(app, xlsx + '\ntest unexpected ... FAILED'), /FAILED/);
  for (const broken of ['', xlsx.slice(0, xlsx.lastIndexOf('\n'))]) assert.throws(() => verify(app, broken));
  assert.throws(() => verify(app.slice(0, app.lastIndexOf('\n')), xlsx));

  // Feed the lane checks independent sets of IDs, with overlap across crates.
  const cases = {
    'src-tauri': [...rustPlan('src-tauri')],
    'storage-core': [...rustPlan('storage-core')],
    'import-core': [...rustPlan('import-core')],
  };
  cases.share = cases['storage-core'].filter(id => id.startsWith('storage::shared_folder::tests::'));
  assert.ok(cases.share.some(id => id.endsWith('nested_group_edits_sync_between_clients_without_changing_reports')));
  const bare = cases['storage-core'].map(id => 'test ' + id + ' ... ok').join('\n');
  assert.throws(() => checkRustReports('coverage_storage', () => bare), /Rust report/);

  function report(crate, names) {
    const owners = new Map();
    if (crate !== 'share') rustPlan(crate, owners);
    const selected = new Set(names);
    const suites = new Map();
    for (const id of [...names, ...[...owners.keys()].filter(id => !selected.has(id) && owners.get(id).ignored)]) {
      const {suite, ignored} = owners.get(id) ?? {suite: crate};
      if (!suites.has(suite)) suites.set(suite, []);
      suites.get(suite).push('test ' + id + ' ... ' + (ignored ? 'ignored, manual' : 'ok'));
    }
    const filtered = crate === 'share' ? cases['storage-core'].length + 3 - names.length : 0;
    return [...suites.values()].map(rows => {
      const passed = rows.filter(row => row.endsWith(' ... ok')).length;
      return ['running ' + rows.length + (rows.length === 1 ? ' test' : ' tests'), ...rows,
        'test result: ok. ' + passed + ' passed; 0 failed; ' + (rows.length - passed) +
          ' ignored; 0 measured; ' + filtered + ' filtered out; finished in 0.01s'].join('\r\n');
    }).join('\r\n');
  }
  const run = (lane, overrides = {}) => checkRustReports(lane, crate =>
    report(crate, overrides[crate] ?? cases[crate]));
  const storage = report('storage-core', cases['storage-core']);
  const verifyStorage = log => checkRustReports('coverage_storage', () => log);
  const ignored = storage.match(/^test .* \.\.\. ignored, manual$/m)[0];
  const id = cases['storage-core'][0], end = 'test ' + id + ' ... ok';
  const progress = 'test ' + id + ' has been running for over 60 seconds';
  const slow = storage.replace(end, progress + '\r\n' + end);
  verifyStorage(slow);
  for (const invalid of [
    storage.replace(end, progress), // progress alone is never a terminal result
    storage.replace(end, progress + '\n' + end.replace('ok', 'FAILED')),
    storage.replace(end, end + '\n' + progress),
    slow.replace(progress, progress + '\n' + progress),
    slow.replace(progress, progress.replace(id, 'foreign')),
    slow.replace(progress, progress.replace(id, ignored.split(' ')[1])),
    slow.replace(progress, progress + ' ... ok'),
    slow.replace(progress, progress + ' garbage'),
    storage + '\n' + progress,
  ]) assert.throws(() => verifyStorage(invalid));
  verifyStorage(storage.replace(ignored, 'running 1 test\n' + ignored));
  for (const bad of [
    storage.replace(ignored, ''), storage.replace(ignored, ignored + '\n' + ignored),
    storage.replace('3 ignored', '0 ignored'), storage.replace('0 failed', '1 failed'),
    storage.replace('0 filtered out', '1 filtered out'), storage.replace(/running \d+ tests/, 'running 0 tests'),
    storage.replace(/test result: .*/, ''), storage + '\ntest foreign ... skipped',
  ]) assert.throws(() => verifyStorage(bad), /Rust report/);
  assert.throws(() => run('unknown'), /Rust lane/);
  // Keep both the global set and every block's count intact, but exchange
  // two successful rows belonging to different test binaries.
  for (const target of ['src-tauri', 'import-core']) {
    const log = report(target, cases[target]);
    const firstRows = log.split(/^test result: .*$/m).slice(0, 2)
      .map(block => block.match(/^test \S+ \.\.\. ok$/m)[0]);
    const swapped = log.replace(firstRows[0], '@swap@').replace(firstRows[1], firstRows[0])
      .replace('@swap@', firstRows[1]);
    assert.throws(() => checkRustReports('app', crate =>
      crate === target ? swapped : report(crate, cases[crate])), /wrong test binary/);
  }
  for (const lane of ['app', 'coverage_app']) {
    run(lane);
    assert.throws(() => run(lane, {'import-core': cases['src-tauri']}), /Missing suite marker/);
    const names = cases['src-tauri'];
    const removed = names.find(id => id.endsWith('::exit_at_requested_boundary'));
    assert.ok(removed);
    const incomplete = names.filter(id => id !== removed);
    for (const replacement of [[], ['storage::other::exit_at_requested_boundary']]) {
      assert.throws(() => run(lane, {'src-tauri': incomplete.concat(replacement)}), /missing test/);
    }
  }
  for (const lane of ['storage', 'coverage_storage']) {
    run(lane);
    assert.throws(() => run(lane, {'storage-core': cases['src-tauri']}), /unexpected test/);
  }
  const unrelated = cases['storage-core'].filter(id => !cases.share.includes(id));
  for (const share of [cases['storage-core'], unrelated.slice(0, cases.share.length)]) {
    assert.throws(() => run('storage', {share}), /(?:unexpected|missing) test/);
  }
});

test('only main pushes populate dependency caches, never a PR, signed or manual run', () => {
  const caches = steps.filter(s => s.includes('uses: Swatinem/rust-cache@'));
  assert.equal(caches.length, 2);
  const push = "github.event_name == 'push' && github.ref == 'refs/heads/main'";
  const pr = "github.event_name == 'pull_request' && github.base_ref == 'main'";
  for (const step of caches) {
    const field = key => {
      const matches = step.split(/\r?\n/).map(s => s.trim()).filter(s => s.startsWith(key + ':'));
      assert.equal(matches.length, 1, key);
      return matches[0].slice(key.length + 1).trim();
    };
    assert.equal(field('if'), '(' + push + ') || (' + pr + ')');
    assert.equal(field('save-if'), '${{ ' + push + ' }}');
    for (const flag of ['cache-on-failure', 'cache-bin', 'cache-all-crates', 'cache-workspace-crates']) {
      assert.equal(field(flag), 'false', flag);
    }
    const key = field('prefix-key');
    assert.doesNotMatch(key, /github\.|run_id|pull_request/);
    assert.match(key, /runner\.os.*runner\.arch.*matrix\.lane.*hashFiles\(/);
    for (const file of ['tauri/*/Cargo.lock', 'tauri/*/Cargo.toml', '**/.cargo/config*',
      '**/rust-toolchain*', 'tauri/package*.json', 'tauri/src-tauri/tauri*.json',
      '.github/workflows/tauri-windows.yml']) assert.ok(key.includes("'" + file + "'"), file);
    assert.doesNotMatch(step, /cache-directories:|shared-key:|continue-on-error:/);
  }
  assert.doesNotMatch(workflow, /cache-hit|cache_hit/);
});

test('app and import reuse only the target directory and require independent successful reports', () => {
  const app = steps.find(s => s.includes('id: app_tests'));
  const imp = steps.find(s => s.includes('id: import_tests'));
  assert.ok(app && imp && steps.indexOf(app) < steps.indexOf(imp));
  assert.match(app, /--manifest-path tauri\/src-tauri\/Cargo.toml \| Tee-Object[^\n]+src-tauri\.log/);
  assert.match(imp, /--manifest-path tauri\/import-core\/Cargo.toml --target-dir tauri\/src-tauri\/target \| Tee-Object[^\n]+import-core\.log/);
  for (const step of [app, imp]) {
    assert.match(step, /if: matrix.lane == 'app'\r?\n/);
    assert.match(step, /cargo test --locked /);
    assert.match(step, /if \(\$LASTEXITCODE\) \{ throw/);
  }
  const success = {outcome: 'success', conclusion: 'success'};
  const ids = required('app', {});
  const done = {prepare: success, app_tests: success, import_tests: success};
  outcomes(ids, done);
  for (const id of ['app_tests', 'import_tests']) {
    assert.throws(() => outcomes(ids, {...done, [id]: undefined}));
    assert.throws(() => outcomes(ids, {...done, [id]: {outcome: 'failure', conclusion: 'success'}}));
  }

  const digest = bytes => require('node:crypto').createHash('sha256').update(bytes).digest('hex').toUpperCase();
  const log = Buffer.from('test example ... ok\r\n');
  const share = [env.GITHUB_SHA, '123', '2', 'storage', 'share', 'storage::shared_folder::tests', 0, digest(log)];
  const read = (proof, bytes = log) => rustEvidence('storage', 'share', {...env, RUNNER_TEMP: '.'},
    {share_tests: {outputs: {share: proof}}}, () => bytes);
  assert.equal(read(share.join('|')), log.toString());
  assert.throws(() => read(undefined), /producer evidence/);
  for (const [index, wrong] of ['b'.repeat(40), '124', '1', 'app', 'storage-core', 'all', 1, '0'.repeat(64)].entries()) {
    assert.throws(() => read(share.with(index, wrong).join('|')), /producer evidence/);
  }
  assert.throws(() => read(share.join('|'), Buffer.from('test another ... ok\r\n')), /producer evidence/);

  const metrics = {lines: {count: 1}, regions: {count: 1}, functions: {count: 1}};
  const report = Buffer.from(JSON.stringify({crate: 'storage-core', test_binaries: ['fixture'], totals: metrics}));
  const pair = [env.GITHUB_SHA, '123', '2', 'coverage_storage', 'storage-core', 'all', 0, digest(log), digest(report)];
  const coverage = (proof, get) => rustEvidence('coverage_storage', 'storage-core', {...env, RUNNER_TEMP: '.'},
    {measure: {outputs: {'storage-core': proof}}}, get);
  const seen = new Set();
  const once = file => {
    assert.ok(!seen.has(file), 'File reopened: ' + file);
    seen.add(file);
    return file.endsWith('.log') ? log : report;
  };
  assert.equal(coverage(pair.join('|'), once), log.toString());
  assert.equal(seen.size, 2);
  const get = file => file.endsWith('.log') ? log : report;
  assert.throws(() => coverage(pair.slice(0, -1).join('|'), get), /producer evidence/);
  assert.throws(() => coverage(pair.join('|'), file => file.endsWith('.log') ? log :
    Buffer.from(report.toString().replace('"count":1', '"count":9'))), /producer evidence/);
  assert.throws(() => coverage(pair.join('|'), file => {
    if (!file.endsWith('.log')) throw new Error('Missing coverage file');
    return log;
  }), /Missing coverage file/);
});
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
      if (lane === 'installed') {
        const {restartSamples} = require('./windows-ci.cjs');
        const samples = Array.from({length: 200}, (_, i) => [i % 2 ? 'reader' : 'writer', 520, 3478, 14]);
        const proof = {...env, network: true, samples};
        restartSamples(env, proof);
        for (const wrong of [{network: false}, {samples: samples.slice(1)}, {GITHUB_RUN_ATTEMPT: '1'},
          {samples: samples.with(1, samples[0])}, {samples: samples.with(0, ['writer', 11, 0, 0])}]) {
          assert.throws(() => restartSamples(env, {...proof, ...wrong}));
        }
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
function nodeTotals(count) {
  return ['ℹ tests ' + count, 'ℹ suites 0', 'ℹ pass ' + count, 'ℹ fail 0', 'ℹ cancelled 0',
    'ℹ skipped 0', 'ℹ todo 0', 'ℹ duration_ms 42.75'].join('\n');
}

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
    'a larger Rust report cannot replace or contaminate the other crate log',
    'only main pushes populate dependency caches, never a PR, signed or manual run',
    'app and import reuse only the target directory and require independent successful reports',
  ];
  const spec = () => names.map(id => '✔ ' + id + ' (1ms)').join('\n') + '\n' + nodeTotals(7);
  checkTests(spec(), 7, 'node');
  const report = (rows, count = 9) => spec().replace(nodeTotals(7), [...rows, nodeTotals(count)].join('\n'));
  const row = '✔ unrelated (2ms)';
  const valid = report([row, '✔ another (3ms)']);
  checkTests(valid, 7, 'node');
  for (const broken of [
    valid.replace(row, ''), report([row, '✔ unrelated (4ms)']),
    valid.replace('✔ WebView2', '✖ WebView2'), valid.replace(row, '﹣ unrelated (2ms) # SKIP'),
    valid + '\nℹ tests 9', valid + '\nℹ fail 1',
  ]) assert.throws(() => checkTests(broken, 7, 'node'));
  const nested = group => '▶ ' + group + '\n  ✔ child (1ms)\n✔ ' + group + ' (2ms)';
  const children = report([nested('A'), nested('B')], 11);
  assert.throws(() => checkTests(children.replace('▶ A', '▶ wrong'), 7, 'node'), /parent/);
  checkTests(children, 7, 'node');
  assert.throws(() => checkTests(children.replaceAll(' B', ' A'), 7, 'node'));
  // The lower-level parser can check arbitrary synthetic rows. The production
  // check also requires the checkout's top-level test registrations.
  const padded = report([row, '✔ another (3ms)'], 885)
    .replace(row, Array.from({length: 877}, (_, i) => '✔ fixture-' + i + ' (1ms)').join('\n'));
  checkTests(padded, 885, 'node');
  assert.throws(() => checkNodeReport(padded, false), /Missing Node test:/);
  const fixture = '✔ unsafe daily result is rejected atomically: ' +
    '{"reports":[{"type":"day","start":"2024-01-01","end":"2024-01-01","fileName":"ye (1ms)';
  const four = report(Array(4).fill(fixture), 11);
  for (const old of [four, four.replace(fixture, row)]) {
    assert.throws(() => checkTests(old, 7, 'node'), /Duplicate Node test/);
  }

  const daily = ['warning', 'issues', 'mismatch', 'duplicate', 'empty']
    .map(reason => 'unsafe daily result is rejected atomically: ' + reason);
  for (const renderer of [false, true]) {
    const plan = [...names, ...daily];
    if (renderer) plan.push('allows code and synthetic test fixtures',
      'rejects sensitive and distributable files', 'validates exact SHA strings');
    const rows = Array.from({length: 888}, (_, i) => plan[i] ?? 'fixture-' + i);
    const check = ids => checkNodeReport(ids.map(id => '✔ ' + id + ' (1ms)').join('\n') +
      '\n' + nodeTotals(888), renderer);
    for (const missing of [...daily.map(id => [id]), daily.slice(0, 4), daily]) {
      const changed = rows.map((id, i) => missing.includes(id) ? 'replacement-' + i : id);
      assert.throws(() => check(changed), {message: 'Missing Node test: ' + missing[0]});
    }
    assert.throws(() => check(rows.map(id => id === daily[0] ? daily[1] : id)), /Duplicate Node test/);
  }
  const saved = names[4];
  names[4] = 'unrelated test';
  assert.throws(() => checkTests(spec(), 7, 'node'));
  names[4] = saved;
  names[2] = names[0];
  assert.throws(() => checkTests(spec(), 7, 'node'));
  assert.throws(() => checkTests(nodeTotals(0), 1, 'node'));
  assert.throws(() => checkTests(nodeTotals(2).replace('ℹ pass 2', 'ℹ pass 1'), 2, 'node'));
  assert.throws(() => checkTests('test_x (suite.x) ... ok\ntest_x (suite.x) ... ok', 2, 'python'));
  checkPlannedNodeReports();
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
  const proof = {repository: env.GITHUB_REPOSITORY, run: '123', attempt: '2', commit: env.GITHUB_SHA, launches: 2,
    version: '1', model: 'parts-only', installerSha256: hash, diagnostic: false, signed: false};
  const check = () => preview('synthetic', {...env, PREVIEW_HASH: hash}, '1', read);
  assert.throws(check, /verification.json/);
  put('verification.json', JSON.stringify(proof));
  assert.throws(check, /SHA256SUMS/);
  put('SHA256SUMS', hash + '  setup.exe');
  check();
  assert.throws(() => preview('synthetic', {...env, GITHUB_RUN_ATTEMPT: '3', PREVIEW_HASH: hash}, '1', read));
  for (const change of [{attempt: undefined}, {attempt: 2}, {attempt: '1'}, {run: '9'},
    {commit: 'b'.repeat(40)}, {model: 'other'}, {diagnostic: true}]) {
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

// Build independent spec examples from the reviewed paths, never from a test log.
function checkPlannedNodeReports() {
  const {common, rendererOnly} = require('./node-ci-plan.json');
  function render(paths) {
    const children = new Map();
    for (const parts of paths) {
      const parent = JSON.stringify(parts.slice(0, -1));
      if (!children.has(parent)) children.set(parent, []);
      children.get(parent).push(parts.at(-1));
    }
    function rows(parent) {
      const indent = '  '.repeat(parent.length);
      return (children.get(JSON.stringify(parent)) || []).flatMap(name => {
        const nested = rows([...parent, name]);
        const end = indent + '✔ ' + name + ' (1ms)';
        return nested.length ? [indent + '▶ ' + name, ...nested, end] : [end];
      });
    }
    return [...rows([]), nodeTotals(paths.length)].join('\n');
  }
  for (const renderer of [false, true]) {
    const plan = renderer ? [...common, ...rendererOnly] : common;
    const check = paths => checkNodeReport(render(paths), renderer);
    const dynamic = 'chart axis covers zero and []';
    const child = plan.find(parts => parts.length === 2);
    const other = plan.find(parts => parts.length === 2 && parts[0] !== child[0]);
    assert.ok(child && other && plan.some(([id]) => id === dynamic));
    check(plan);
    check([...plan].reverse());
    const complete = render(plan);
    const coverage = renderer ? '\nℹ start of coverage report\nℹ tests   |    |    |\nℹ end of coverage report' : '';
    checkNodeReport((complete + coverage).replaceAll('\n', '\r\n'), renderer);
    // Keep every test ID and the passed count intact. An incomplete or
    // duplicated spec footer must not become a successful CI receipt.
    const reject = log => assert.throws(() => checkNodeReport(log, renderer), /Node/);
    reject(complete.slice(0, complete.indexOf('\nℹ fail ')));
    reject(complete.replace('ℹ fail 0\nℹ cancelled 0', 'ℹ cancelled 0\nℹ fail 0'));
    reject(nodeTotals(plan.length) + '\n' + complete.slice(0, complete.indexOf('\nℹ tests ')));
    for (const line of nodeTotals(plan.length).split('\n')) {
      reject(complete.replace('\n' + line, ''));
      reject(complete + coverage + '\n' + line);
    }
    for (const label of ['fail', 'cancelled', 'skipped', 'todo']) {
      const line = 'ℹ ' + label + ' 0';
      reject(complete.replace(line, 'ℹ ' + label + ' 1'));
      reject(complete.replace(line, 'ℹ ' + label + ' -1'));
    }
    reject(complete.replace('duration_ms 42.75', 'duration_ms NaN'));
    reject(complete.replace('duration_ms 42.75', 'duration_ms ' + '9'.repeat(320)));
    assert.throws(() => checkNodeReport(render(plan), !renderer));
    assert.throws(() => check([...plan, ['unplanned']]), /Unexpected Node test/);
    assert.throws(() => check([...plan, child]), /Duplicate Node test/);
    assert.throws(() => check(plan.filter(parts => parts !== child)), /Missing Node test/);
    assert.throws(() => check(plan.map(parts => parts[0] === dynamic ? ['other'] : parts)), /Missing Node test/);
    assert.throws(() => check(plan.map(parts => parts === child ? [other[0], child[1]] : parts)), /Missing Node test/);
  }
}
