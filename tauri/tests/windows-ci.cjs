'use strict';

// The expected checks live here, never in the result being checked. Receipts
// are same-run job outputs, not cache entries or signatures from another run.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const {createHash} = require('node:crypto');
const {execFileSync} = require('node:child_process');

const suites = {
  'quick-checks': ['renderer'],
  'windows-rust': ['app', 'storage'],
  'windows-package': ['shared', 'desktop'],
  'preview-native': ['coverage_app', 'coverage_storage', 'installed'],
};

function receipt(lane, env) {
  const {GITHUB_SHA: sha, GITHUB_RUN_ID: run, GITHUB_RUN_ATTEMPT: attempt} = env;
  assert.match(sha, /^[0-9a-f]{40}$/);
  assert.match(run, /^[1-9]\d*$/);
  assert.match(attempt, /^[1-9]\d*$/);
  return [lane, sha, run, attempt].join(':');
}

function gate(needs, env) {
  const signed = env.GITHUB_REF === 'refs/heads/work/tauri-dropdown-updates-20261117';
  const unused = signed ? 'windows-package' : 'windows-signed';
  assert.equal(needs[unused]?.result, 'skipped', unused);
  for (const [key, lanes] of Object.entries(suites)) {
    const job = signed && key === 'windows-package' ? 'windows-signed' : key;
    assert.equal(needs[job]?.result, 'success', job);
    for (const lane of lanes) {
      assert.equal(needs[job].outputs?.[lane], receipt(lane, env), job + '/' + lane);
    }
  }
  const review = needs['quick-checks'].outputs.review;
  assert.ok(review === 'passed' || (review === 'initial' && env.GITHUB_EVENT_NAME !== 'pull_request'),
    'Unresolved visual review');
}

function required(lane, env) {
  const common = ['fresh', 'binaries', 'gui_smoke_build', 'python', 'restore', 'gui_smoke_dependencies', 'helpers'];
  const signed = env.GITHUB_REF === 'refs/heads/work/tauri-dropdown-updates-20261117';
  const build = signed ? ['signed_build', 'signed_save', 'preview_upload'] :
    ['unsigned_build', 'unsigned_save', 'diagnostics'];
  const checks = {
    renderer: ['versions', 'browser', 'fast', 'baseline_tests', 'baseline', 'compare', 'reports'],
    app: ['prepare', 'app_tests', 'import_tests'],
    storage: ['prepare', 'storage_tests', 'share_tests'],
    coverage_app: ['inputs', 'measure', 'reports'],
    coverage_storage: ['inputs', 'measure', 'reports'],
    installed: ['ordinary', 'restart', 'check_preview', 'installer', 'diagnostic', 'webview', 'generation', 'samples'],
    shared: [...build, ...common, 'frontend', 'fixture', 'windows_icons', 'shared_gui_smoke'],
    desktop: [...build, ...common, 'frontend', 'personal'],
  };
  if (!signed) checks.shared.push('experimental');
  if (env.GITHUB_EVENT_NAME === 'pull_request') checks.desktop.push('gallery');
  if (env.MODE === 'compare') checks.renderer.push('reference', 'prepare_reference');
  return checks[lane];
}

function outcomes(ids, steps) {
  for (const id of ids) {
    assert.equal(steps[id]?.outcome, 'success', id + ' outcome');
    assert.equal(steps[id]?.conclusion, 'success', id + ' conclusion');
  }
}

function text(file) {
  const value = fs.readFileSync(file, 'utf8').replace(/^\uFEFF/, '');
  assert.ok(value.trim(), 'Empty report: ' + file);
  return value;
}
const json = file => JSON.parse(text(file));
function digest(file) {
  assert.ok(fs.lstatSync(file).isFile() && fs.statSync(file).size, file);
  return createHash('sha256').update(fs.readFileSync(file)).digest('hex');
}

function preview(dir, env, version, read = file => fs.readFileSync(path.join(dir, file))) {
  const proof = JSON.parse(read('verification.json').toString().replace(/^\uFEFF/, ''));
  const bytes = read('setup.exe');
  assert.ok(bytes.length);
  const hash = createHash('sha256').update(bytes).digest('hex');
  assert.equal(hash, env.PREVIEW_HASH.toLowerCase(), 'Changed since the built installer was preserved');
  assert.equal(proof.repository, env.GITHUB_REPOSITORY);
  assert.equal(proof.commit, env.GITHUB_SHA);
  assert.equal(proof.run, env.GITHUB_RUN_ID);
  assert.match(env.GITHUB_RUN_ATTEMPT, /^[1-9]\d*$/);
  assert.equal(proof.attempt, env.GITHUB_RUN_ATTEMPT, 'Wrong Preview attempt');
  assert.equal(proof.version, version);
  assert.equal(proof.model, 'parts-only');
  assert.equal(proof.diagnostic, false);
  assert.equal(proof.signed, false);
  assert.equal(proof.launches, 2);
  assert.equal(proof.installerSha256.toLowerCase(), hash);
  assert.equal(read('SHA256SUMS').toString().trim().toLowerCase(), hash + '  setup.exe');
}

function restartSamples(env, data) {
  for (const key of ['GITHUB_SHA', 'GITHUB_RUN_ID', 'GITHUB_RUN_ATTEMPT']) {
    assert.equal(data[key], env[key], key);
  }
  assert.equal(data.network, true);
  assert.equal(data.samples.length, 200);
  for (const [i, row] of data.samples.entries()) {
    assert.equal(row.length, 4);
    const [role, ms, bytes, files] = row;
    assert.equal(role, i % 2 ? 'reader' : 'writer');
    assert.ok(Number.isFinite(ms) && ms > 0);
    assert.ok(Number.isSafeInteger(bytes) && bytes > 0);
    assert.ok(Number.isSafeInteger(files) && files > 0);
  }
}

function installedPreview(env) {
  const config = json('tauri/src-tauri/tauri.preview.conf.json');
  return preview(path.join(env.RUNNER_TEMP, 'preview-unsigned'), env, config.version);
}

function renderer(env) {
  const fast = text(env.RUNNER_TEMP + '/fast.log');
  checkNodeReport(fast, true);
  checkTests(fast, 48, 'python');
  assert.match(text('qa-results/node.lcov'), /^SF:.+/m);
  const initial = env.MODE === 'initial';
  const root = 'qa-results/' + (initial ? 'initial' : 'pair');
  const report = json(root + '/performance.json');
  const shots = ['totals.png', 'dynamics.png', 'coincident-lines.png'];
  if (initial) {
    assert.equal(env.REVIEW, 'initial');
    assert.equal(report.comparison, 'no-parent');
    assert.deepEqual(report.revisions, [env.GITHUB_SHA]);
    for (const shot of shots) assert.equal(report.screenshots[shot], digest(root + '/after/' + shot));
  } else {
    assert.equal(env.MODE, 'compare');
    assert.match(env.BASE_SHA, /^[a-f0-9]{40}$/);
    assert.notEqual(env.BASE_SHA, env.GITHUB_SHA);
    assert.deepEqual(report.revisions, [env.BASE_SHA, env.GITHUB_SHA]);
    const pixels = json(root + '/pixels.json');
    const approvals = json('tauri/tests/visual-approvals.json');
    for (const shot of shots) {
      const pair = ['before', 'after'].map(side => digest(root + '/' + side + '/' + shot));
      assert.deepEqual(pixels[shot].hashes, pair);
      if (pixels[shot].changed === 0) assert.equal(pixels[shot].status, 'same');
      else {
        assert.equal(pixels[shot].status, 'approved');
        assert.deepEqual(approvals[shot], pair);
      }
    }
    assert.equal(env.REVIEW, 'passed');
  }
}

const rustMinimum = {'src-tauri': 645, 'import-core': 68, 'storage-core': 628};
const allowedIgnored = [
  'storage::analytics::workspace::benchmark::seven_day_workspace_scaling',
  'storage::import_apply::fault_tests::kill_child',
  'storage::shared_runtime::parts_import::personal_parts_import::tests::preview_ab_large_history',
];

// These Windows lanes run the default features. Follow this workspace's
// file modules and inline test modules without building or executing Rust.
function rustPlan(crate, owners = new Map()) {
  const root = path.resolve(__dirname, '..', crate);
  const ids = new Set();
  const active = new Set();
  function visit(file, prefix, suite = file) {
    const relative = path.relative(path.resolve(__dirname, '..'), file);
    assert.ok(!relative.startsWith('..') && !path.isAbsolute(relative), 'Unexpected Rust module path');
    assert.ok(!active.has(file), 'Repeated Rust module: ' + file);
    active.add(file);
    const source = text(file);
    let inline = '', attributes = '';
    for (const line of source.split(/\r?\n/)) {
      if (/^\s*#\[/.test(line)) {
        attributes += line.trim();
        continue;
      }
      if (!line.trim() || line.trim().startsWith('//')) continue;
      const attrs = attributes;
      attributes = '';
      if (/#\[cfg\((?:unix|target_os = "linux"|feature = "ci-webview2")\)\]/.test(attrs)) continue;
      const child = line.match(/^(?:pub(?:\([^)]+\))? )?mod (\w+)\s*([;{])/);
      if (line.startsWith('}')) inline = '';
      if (child?.[2] === '{') inline = child[1] + '::';
      if (child?.[2] === ';') {
        const explicit = attrs.match(/#\[path = "([^"]+)"\]/)?.[1];
        const base = path.dirname(file);
        const sub = /^(?:lib|main|mod)\.rs$/.test(path.basename(file)) ? base : file.slice(0, -3);
        const stem = path.join(sub, child[1]);
        const next = explicit ? path.resolve(base, explicit) :
          fs.existsSync(stem + '.rs') ? stem + '.rs' : path.join(stem, 'mod.rs');
        visit(next, prefix + child[1] + '::', suite);
      }
      if (!attrs.includes('#[test]')) continue;
      const name = line.match(/^\s*fn (\w+)\(/);
      assert.ok(name, 'Unsupported test declaration in ' + file);
      const id = prefix + inline + name[1];
      assert.ok(!owners.has(id), 'Ambiguous Rust test: ' + id);
      const ignored = attrs.includes('#[ignore');
      owners.set(id, {suite, ignored});
      if (ignored) assert.ok(allowedIgnored.includes(id), 'Unexpected ignored declaration: ' + id);
      else ids.add(id);
    }
    active.delete(file);
  }
  visit(path.join(root, 'src/lib.rs'), '');
  if (crate === 'src-tauri') visit(path.join(root, 'src/main.rs'), '');
  if (crate === 'import-core') {
    for (const name of fs.readdirSync(path.join(root, 'tests'))) {
      if (name.endsWith('.rs')) visit(path.join(root, 'tests', name), '');
    }
  }
  return ids;
}

function requireRustIds(crate, ids, expected) {
  const actual = new Set(ids);
  for (const id of expected) assert.ok(actual.has(id), crate + ' missing test: ' + id);
  for (const id of actual) assert.ok(expected.has(id), crate + ' unexpected test: ' + id);
}

// Validate each libtest block independently. A child process can print its
// own "running 1 test" inside the management restart test, without a result.
function checkRustBlocks(crate, log, owners, filtered = 0) {
  const seen = new Set(), completed = new Set();
  const check = (condition, reason) => assert.ok(condition, 'Rust report ' + crate + ': ' + reason);
  let block;
  for (const line of log.replace(/\x1b\[[0-9;]*m/g, '').split(/\r?\n/)) {
    const start = line.match(/^running (\d+) tests?$/);
    if (start) {
      if (block) {
        check(line === 'running 1 test' && !block.child, 'unexpected nested start');
        block.child = true;
      } else {
        block = {total: Number(start[1]), passed: 0, ignored: 0, running: new Set()};
      }
      continue;
    }
    if (!line.startsWith('test ')) continue;
    check(block, 'result outside a test block');
    if (line.startsWith('test result:')) {
      const result = line.match(/^test result: ok\. (\d+) passed; 0 failed; (\d+) ignored; 0 measured; (\d+) filtered out; finished in [\d.]+s$/);
      check(result && Number(result[1]) === block.passed && Number(result[2]) === block.ignored &&
        Number(result[3]) === filtered && block.total === block.passed + block.ignored, line);
      check(!block.running.size, 'unfinished long-running test');
      check(!block.child || block.restart, 'unrelated child start');
      if (block.suite) completed.add(block.suite);
      block = undefined;
      continue;
    }
    // libtest reports a running test after a minute. Bind the notice
    // to this binary and still require exactly one terminal result.
    const notice = line.match(/^test (\S+) has been running for over 60 seconds$/);
    if (notice) {
      const id = notice[1], owner = owners.get(id);
      check(owner && !owner.ignored && !seen.has(id) && !block.running.has(id), line);
      block.suite ??= owner.suite;
      check(block.suite === owner.suite && !completed.has(owner.suite), 'wrong test binary: ' + id);
      block.running.add(id);
      continue;
    }
    const row = line.match(/^test (\S+) \.\.\. (ok|ignored(?:, .*)?)$/);
    check(row, line);
    const id = row[1], owner = owners.get(id);
    check(owner && !seen.has(id) && owner.ignored === (row[2] !== 'ok'), id);
    block.suite ??= owner.suite;
    check(block.suite === owner.suite && !completed.has(owner.suite), 'wrong test binary: ' + id);
    if (id === 'storage::management_tests::management_restart_cleanup_respects_live_leases_and_preserves_unknown_dirs') {
      block.restart = true;
    }
    block.running.delete(id);
    if (owner.ignored) block.ignored++;
    else block.passed++;
    seen.add(id);
  }
  check(!block, 'unfinished test block');
  for (const id of owners.keys()) check(seen.has(id), 'missing terminal status: ' + id);
}

function checkRustReports(lane, read) {
  assert.ok(['app', 'coverage_app', 'storage', 'coverage_storage'].includes(lane), 'Unknown Rust lane');
  if (lane === 'app' || lane === 'coverage_app') {
    const logs = {'src-tauri': read('src-tauri'), 'import-core': read('import-core')};
    const reports = checkAppReports(crate => logs[crate]);
    for (const crate of Object.keys(logs)) {
      const owners = new Map();
      requireRustIds(crate, reports[crate], rustPlan(crate, owners));
      checkRustBlocks(crate, logs[crate], owners);
    }
  } else {
    const owners = new Map(), storage = rustPlan('storage-core', owners);
    const log = read('storage-core');
    requireRustIds('storage-core', checkTests(log, rustMinimum['storage-core'], 'rust'), storage);
    checkRustBlocks('storage-core', log, owners);
    if (lane === 'storage') {
      const selected = new Map([...owners].filter(([id]) => id.includes('storage::shared_folder::tests')));
      const share = new Set([...storage].filter(id => selected.has(id)));
      const output = read('share');
      requireRustIds('share', checkTests(output, 15, 'rust'), share);
      checkRustBlocks('share', output, selected, owners.size - selected.size);
    }
  }
}

// Only unambiguous literal registrations are recoverable from the source.
// Loop-generated names still have to pass the spec row and identity checks.
function literalNodeTests(renderer) {
  const root = path.resolve(__dirname, '../..');
  const patterns = ['tauri/tests/*.test.cjs', 'tests/test_*.cjs'];
  if (renderer) patterns.push('.github/scripts/pr-safety.test.cjs');
  const names = new Set();
  for (const file of fs.globSync(patterns, {cwd: root})) {
    const tests = text(path.join(root, file));
    for (const match of tests.matchAll(/^test\(\s*(['"])([^'"\r\n\\]+)\1\s*,/gm)) {
      assert.ok(!names.has(match[2]), 'Duplicate test declaration: ' + match[2]);
      names.add(match[2]);
    }
  }
  return names;
}

const rendererTests = ['allows code and synthetic test fixtures',
  'rejects sensitive and distributable files', 'validates exact SHA strings'];

function nodeRows(log, minimum, kind) {
  const clean = log.replace(/\x1b\[[0-9;]*m/g, '');
  const failures = ['fail', 'cancelled', 'skipped', 'todo'];
  const fields = ['tests', 'suites', 'pass', ...failures, 'duration_ms'];
  const totals = new Map();
  assert.ok(!/^ *[✖﹣]/m.test(clean), 'Unsuccessful Node test');
  const parents = [], ids = new Set(), names = new Set();
  let rows = 0;
  for (const line of clean.split(/\r?\n/)) {
    // The renderer appends a coverage table with a directory named "tests".
    if (kind === 'renderer' && /^ℹ tests +\|/.test(line)) continue;
    const field = line.match(/^ℹ (\w+)\b(.*)$/);
    if (field && fields.includes(field[1])) {
      const [, label, value] = field;
      assert.equal(label, fields[totals.size], 'Missing, repeated or misplaced Node total: ' + label);
      const duration = label === 'duration_ms';
      assert.match(value, duration ? /^ \d+(?:\.\d+)?$/ : /^ \d+$/, 'Invalid Node total: ' + label);
      const amount = Number(value);
      assert.ok(duration ? Number.isFinite(amount) : Number.isSafeInteger(amount), 'Invalid Node total: ' + label);
      totals.set(label, amount);
      continue;
    }
    const match = line.match(/^( *)(▶|✔) (.+)$/);
    if (!match) continue;
    assert.equal(totals.size, 0, 'Node tests after summary');
    const depth = match[1].length / 2;
    if (match[2] === '▶') {
      assert.equal(depth, parents.length, 'Invalid Node test nesting');
      parents.push(match[3]);
      continue;
    }
    const row = match[3].match(/^(.+) \(\d+(?:\.\d+)?ms\)$/);
    assert.ok(row, 'Invalid Node test result: ' + line);
    const name = row[1];
    if (depth < parents.length) assert.equal(parents.pop(), name, 'Mismatched Node parent');
    assert.equal(depth, parents.length, 'Invalid Node test nesting');
    rows++;
    if (!depth) names.add(name);
    const id = JSON.stringify([...parents, name]);
    assert.ok(!ids.has(id), 'Duplicate Node test: ' + id);
    ids.add(id);
  }
  assert.equal(totals.size, fields.length, 'Incomplete Node summary');
  for (const label of failures) assert.equal(totals.get(label), 0, 'Unsuccessful Node summary: ' + label);
  const passed = totals.get('pass');
  assert.ok(passed >= minimum, 'Missing Node tests');
  assert.equal(totals.get('tests'), passed, 'Node test totals differ');
  assert.equal(parents.length, 0, 'Unclosed Node group');
  assert.equal(rows, passed, 'Node result count differs from the summary');
  const mandatory = [
    'WebView2 DevTools is enabled only in the non-distributable GUI test configuration',
    'Windows verification keeps native tests and packaging mandatory on cold runners',
    'remote workflow actions resolve to immutable commits',
    'all eight receipts have real producers and the reusable workflows forward them',
    'a larger Rust report cannot replace or contaminate the other crate log',
    'only main pushes populate dependency caches, never a PR, signed or manual run',
    'app and import reuse only the target directory and require independent successful reports',
  ];
  if (kind === 'renderer') mandatory.push(...rendererTests);
  for (const name of mandatory) assert.ok(names.has(name), name);
  return {names, ids};
}

// Review changes to registrations and their full parent paths together with
// node-ci-plan.json. CI only reads this plan. Each section is sorted by JSON ID.
function nodePlan(renderer) {
  const plan = json(path.join(__dirname, 'node-ci-plan.json'));
  assert.deepEqual(Object.keys(plan).sort(), ['common', 'rendererOnly']);
  const ids = new Set();
  for (const group of [plan.common, plan.rendererOnly]) {
    assert.ok(Array.isArray(group) && group.length, 'Missing Node plan group');
    let previous = '';
    for (const parts of group) {
      assert.ok(Array.isArray(parts) && parts.length &&
        parts.every(name => typeof name === 'string' && name.trim() && !/[\r\n]/.test(name)),
        'Invalid Node test path');
      const id = JSON.stringify(parts);
      assert.ok(!ids.has(id), 'Duplicate Node plan path: ' + id);
      assert.ok(id > previous, 'Unsorted Node plan path: ' + id);
      previous = id;
      ids.add(id);
    }
  }
  assert.deepEqual(plan.rendererOnly, rendererTests.map(name => [name]));
  for (const parts of plan.common) {
    if (parts.length > 1) {
      const parent = JSON.stringify(parts.slice(0, -1));
      assert.ok(ids.has(parent), 'Missing Node plan parent: ' + parent);
    }
  }
  if (!renderer) {
    for (const parts of plan.rendererOnly) ids.delete(JSON.stringify(parts));
  }
  return ids;
}

function checkNodeReport(log, renderer) {
  assert.equal(typeof renderer, 'boolean', 'Invalid Node report mode');
  // The importer registers these cases in a loop, outside literalNodeTests.
  const daily = ['warning', 'issues', 'mismatch', 'duplicate', 'empty']
    .map(reason => 'unsafe daily result is rejected atomically: ' + reason);
  const {names, ids} = nodeRows(log, renderer ? 888 : 885, renderer ? 'renderer' : 'node');
  for (const name of [...daily, ...literalNodeTests(renderer)]) {
    assert.ok(names.has(name), 'Missing Node test: ' + name);
  }
  const expected = nodePlan(renderer);
  for (const id of expected) assert.ok(ids.has(id), 'Missing Node test: ' + id);
  for (const id of ids) assert.ok(expected.has(id), 'Unexpected Node test: ' + id);
}

function checkTests(log, minimum, kind) {
  if (kind === 'node' || kind === 'renderer') return nodeRows(log, minimum, kind).names;
  // Compare distinct test IDs within one crate, not across overlapping suites.
  const clean = log.replace(/\x1b\[[0-9;]*m/g, '');
  const pattern = kind === 'rust' ? /^test (\S+) \.\.\. ok$/gm : /^test_\S+ \(([^)]+)\) \.\.\. ok$/gm;
  const ids = [...clean.matchAll(pattern)].map(match => match[1]);
  assert.ok(ids.length >= minimum, 'Missing ' + kind + ' tests');
  if (kind === 'python') assert.doesNotMatch(clean, /\.\.\. skipped|OK \(skipped=/);
  if (kind === 'rust') {
    assert.doesNotMatch(clean, /^test (?:\S+ \.\.\. FAILED|result: FAILED)\b/m);
    const ignored = [...clean.matchAll(/^test (\S+) \.\.\. ignored/gm)].map(match => match[1]);
    for (const id of ignored) assert.ok(allowedIgnored.includes(id), 'Unexpected ignored test: ' + id);
  }
  assert.equal(new Set(ids).size, ids.length, 'Duplicate ' + kind + ' test');
  return ids;
}

// Both suites can use one Cargo target. A large app log must not stand in
// for import-core, even if the same report is captured with different timing.
function checkAppReports(read) {
  const reports = {};
  const app = 'storage::activation::personal_switch::tests::rejects_wrong_version_even_with_matching_digest_and_no_fallback_on_missing_live';
  const xlsx = 'catalog_detects_four_layouts_skips_reports_and_deduplicates';
  for (const [crate, marker, foreign] of [['src-tauri', app, xlsx], ['import-core', xlsx, app]]) {
    const ids = checkTests(read(crate), rustMinimum[crate], 'rust');
    assert.ok(ids.includes(marker), 'Missing suite marker for ' + crate);
    assert.ok(!ids.includes(foreign), 'Mixed Rust reports for ' + crate);
    reports[crate] = ids;
  }
  return reports;
}

function installers(env) {
  const dir = 'tauri/test-artifacts/';
  const bundle = 'tauri/src-tauri/target/release/bundle/nsis/';
  const files = fs.readdirSync(bundle).filter(name => /\.exe$/i.test(name));
  assert.equal(files.length, 1);
  const gui = digest(bundle + files[0]);
  const ordinary = digest(dir + 'setup.exe');
  assert.notEqual(ordinary, gui);
  assert.equal(ordinary, env.ORDINARY_HASH.toLowerCase());
  assert.equal(gui, env.GUI_HASH.toLowerCase());
  return {dir, ordinary, gui};
}

// Only the step that ran the command supplies the proof. Hash and parse the
// same buffers, including the paired coverage report when measuring coverage.
function rustEvidence(lane, crate, env, steps, read = fs.readFileSync) {
  const coverage = lane.startsWith('coverage_');
  const step = coverage ? 'measure' : {
    'src-tauri': 'app_tests', 'import-core': 'import_tests',
    'storage-core': 'storage_tests', share: 'share_tests',
  }[crate];
  const proof = steps[step]?.outputs?.[crate];
  const filter = crate === 'share' ? 'storage::shared_folder::tests' : 'all';
  const log = read(path.join(env.RUNNER_TEMP, crate + '.log'));
  const hash = bytes => createHash('sha256').update(bytes).digest('hex').toUpperCase();
  const fields = [env.GITHUB_SHA, env.GITHUB_RUN_ID, env.GITHUB_RUN_ATTEMPT,
    lane, crate, filter, 0, hash(log)];
  const reportBytes = coverage && read(path.join('coverage-results', crate, 'coverage.json'));
  if (coverage) fields.push(hash(reportBytes));
  assert.equal(proof, fields.join('|'), 'Missing or mismatched producer evidence: ' + lane + '/' + crate);
  if (coverage) {
    const report = JSON.parse(reportBytes.toString('utf8').replace(/^\uFEFF/, ''));
    assert.equal(report.crate, crate);
    assert.ok(report.test_binaries.length);
    for (const metric of ['lines', 'regions', 'functions']) assert.ok(report.totals[metric].count > 0);
  }
  return log.toString('utf8').replace(/^\uFEFF/, '');
}

function verify(lane, env, steps) {
  outcomes(required(lane, env), steps);
  if (lane === 'renderer') return renderer(env);
  if (lane === 'installed') {
    restartSamples(env, json(env.RUNNER_TEMP + '/generation-samples.json'));
    return installedPreview(env);
  }
  if (lane === 'app' || lane === 'storage' || lane.startsWith('coverage_')) {
    checkRustReports(lane, crate => rustEvidence(lane, crate, env, steps));
    return;
  }
  const {dir, ordinary, gui} = installers(env);
  checkNodeReport(text(env.RUNNER_TEMP + '/node.log'), false);
  checkTests(text(env.RUNNER_TEMP + '/restore.log'), 8, 'python');
  checkTests(text(env.RUNNER_TEMP + '/helpers.log'), 106, 'python');
  if (lane === 'shared') {
    const proof = json(dir + 'shared-smb-proof.json');
    assert.equal(proof.status, 'passed');
    assert.equal(proof.ciCheckoutSha, env.GITHUB_SHA);
    assert.equal(proof.guiSha256, gui);
    for (const id of ['two-independent-clients-connected', 'reader-updated-without-test-refresh',
      'explicit-reset-retains-snapshots-and-recovers-same-path-for-two-clients',
      'f32-weekly-generation-visible-to-fresh-observer']) {
      assert.equal(proof.steps.filter(entry => entry.step === id).length, 1, id);
    }
    const icons = json(dir + 'reference-windows-icons.json');
    assert.equal(icons.sha, env.REFERENCE_HEAD_SHA);
    assert.equal(icons.clean.exe, 'verified');
    assert.ok(icons.upgrade.exe);
  } else {
    const build = json(dir + 'build-info.json');
    assert.equal(build.sha256, ordinary);
    assert.ok(build.checks.length >= 38 && new Set(build.checks).size === build.checks.length);
    assert.ok(build.webview2);
  }
}

function main(env, lane) {
  assert.equal(execFileSync('git', ['rev-parse', 'HEAD'], {encoding: 'utf8'}).trim(), env.GITHUB_SHA);
  if (lane === 'gate') return gate(JSON.parse(env.NEEDS), env);
  if (lane === 'check-installers') {
    const {dir, ordinary, gui} = installers(env);
    const source = {
      repository: env.GITHUB_REPOSITORY, commit: env.GITHUB_SHA,
      lane: env.CI_LANE, run: env.GITHUB_RUN_ID, attempt: env.GITHUB_RUN_ATTEMPT,
      ordinarySha256: ordinary, diagnosticSha256: gui,
    };
    fs.writeFileSync(dir + 'windows-build.json', JSON.stringify(source, null, 2), {flag: 'wx'});
    return;
  }
  if (lane === 'check-preview') return installedPreview(env);
  for (const part of lane === 'signed' ? ['shared', 'desktop'] : [lane]) {
    verify(part, env, JSON.parse(env.STEPS));
    fs.appendFileSync(env.GITHUB_OUTPUT, part + '=' + receipt(part, env) + '\n');
  }
}

if (require.main === module) main(process.env, process.argv[2]);
module.exports = {gate, restartSamples, receipt, required, outcomes, preview, checkTests, checkAppReports,
  rustPlan, rustEvidence, checkRustReports, checkNodeReport};
