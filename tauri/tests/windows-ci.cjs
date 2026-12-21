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
    installed: ['ordinary', 'restart', 'check_preview', 'installer', 'diagnostic', 'webview'],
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
  assert.equal(proof.version, version);
  assert.equal(proof.model, 'parts-only');
  assert.equal(proof.diagnostic, false);
  assert.equal(proof.signed, false);
  assert.equal(proof.launches, 2);
  assert.equal(proof.installerSha256.toLowerCase(), hash);
  assert.equal(read('SHA256SUMS').toString().trim().toLowerCase(), hash + '  setup.exe');
}

function installedPreview(env) {
  const config = json('tauri/src-tauri/tauri.preview.conf.json');
  return preview(path.join(env.RUNNER_TEMP, 'preview-unsigned'), env, config.version);
}

function renderer(env) {
  const fast = text(env.RUNNER_TEMP + '/fast.log');
  checkTests(fast, 888, 'renderer');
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

function checkTests(log, minimum, kind) {
  // Compare distinct test IDs within one crate, not across overlapping suites.
  const clean = log.replace(/\x1b\[[0-9;]*m/g, '');
  if (kind === 'node' || kind === 'renderer') {
    const passed = Number(clean.match(/^[^a-zA-Z0-9]+ pass (\d+)$/m)?.[1]);
    assert.ok(passed >= minimum, 'Missing Node tests');
    assert.equal(Number(clean.match(/^[^a-zA-Z0-9]+ tests (\d+)$/m)?.[1]), passed);
    // Some parameterized tests deliberately truncate their labels. Only use
    // stable, distinct contract names as IDs, never all spec display names.
    const mandatory = [
      'WebView2 DevTools is enabled only in the non-distributable GUI test configuration',
      'Windows verification keeps native tests and packaging mandatory on cold runners',
      'remote workflow actions resolve to immutable commits',
      'all eight receipts have real producers and the reusable workflows forward them',
      'a larger Rust report cannot replace or contaminate the other crate log',
      'only main pushes populate dependency caches, never a PR, signed or manual run',
      'app and import reuse only the target directory and require independent successful reports',
    ];
    if (kind === 'renderer') mandatory.push('allows code and synthetic test fixtures',
      'rejects sensitive and distributable files', 'validates exact SHA strings');
    const lines = clean.split(/\r?\n/);
    for (const name of mandatory) {
      assert.equal(lines.filter(line => line.includes(' ' + name + ' (')).length, 1, name);
    }
    return;
  }
  const pattern = kind === 'rust' ? /^test (\S+) \.\.\. ok$/gm : /^test_\S+ \(([^)]+)\) \.\.\. ok$/gm;
  const ids = [...clean.matchAll(pattern)].map(match => match[1]);
  assert.ok(ids.length >= minimum, 'Missing ' + kind + ' tests');
  if (kind === 'python') assert.doesNotMatch(clean, /\.\.\. skipped|OK \(skipped=/);
  if (kind === 'rust') {
    assert.doesNotMatch(clean, /^test (?:\S+ \.\.\. FAILED|result: FAILED)\b/m);
    const ignored = [...clean.matchAll(/^test (\S+) \.\.\. ignored/gm)].map(match => match[1]);
    const allowed = [
      'storage::analytics::workspace::benchmark::seven_day_workspace_scaling',
      'storage::import_apply::fault_tests::kill_child',
      'storage::shared_runtime::parts_import::personal_parts_import::tests::preview_ab_large_history',
    ];
    for (const id of ignored) assert.ok(allowed.includes(id), 'Unexpected ignored test: ' + id);
  }
  assert.equal(new Set(ids).size, ids.length, 'Duplicate ' + kind + ' test');
  return ids;
}

// Both suites can use one Cargo target. A large app log must not stand in
// for import-core, even if the same report is captured with different timing.
function checkAppReports(read) {
  const app = 'storage::activation::personal_switch::tests::rejects_wrong_version_even_with_matching_digest_and_no_fallback_on_missing_live';
  const xlsx = 'catalog_detects_four_layouts_skips_reports_and_deduplicates';
  for (const [crate, marker, foreign] of [['src-tauri', app, xlsx], ['import-core', xlsx, app]]) {
    const ids = checkTests(read(crate), rustMinimum[crate], 'rust');
    assert.ok(ids.includes(marker), 'Missing suite marker for ' + crate);
    assert.ok(!ids.includes(foreign), 'Mixed Rust reports for ' + crate);
  }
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

function verify(lane, env, steps) {
  outcomes(required(lane, env), steps);
  if (lane === 'renderer') return renderer(env);
  if (lane === 'installed') return installedPreview(env);
  if (lane === 'app') return checkAppReports(crate => text(env.RUNNER_TEMP + '/' + crate + '.log'));
  const crates = lane.endsWith('storage') ? ['storage-core'] : ['import-core', 'src-tauri'];
  if (lane.startsWith('coverage_') || lane === 'storage') {
    for (const crate of crates) {
      checkTests(text(env.RUNNER_TEMP + '/' + crate + '.log'), rustMinimum[crate], 'rust');
      if (!lane.startsWith('coverage_')) continue;
      const report = json('coverage-results/' + crate + '/coverage.json');
      assert.equal(report.crate, crate);
      assert.ok(report.test_binaries.length);
      for (const metric of ['lines', 'regions', 'functions']) assert.ok(report.totals[metric].count > 0);
    }
    if (lane === 'storage') checkTests(text(env.RUNNER_TEMP + '/share.log'), 15, 'rust');
    return;
  }
  const {dir, ordinary, gui} = installers(env);
  checkTests(text(env.RUNNER_TEMP + '/node.log'), 885, 'node');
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
module.exports = {gate, receipt, required, outcomes, preview, checkTests, checkAppReports};
