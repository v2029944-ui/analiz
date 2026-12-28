'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const {spawnSync} = require('node:child_process');
const {manifest} = require('../preview-release.cjs');
const {scripts} = require('../package.json');
const preview = require('../src-tauri/tauri.preview.conf.json');

test('the documented Preview command builds a locked NSIS installer without test hooks', () => {
  const build = scripts['build:preview'];
  assert.doesNotMatch(build, /--no-bundle|ci-webview2/);
  assert.match(build, /npm run prepare:frontend && npm run icons && tauri build /);
  assert.match(build, /--config src-tauri\/tauri\.preview\.conf\.json --bundles nsis -- --locked$/);
  assert.equal(scripts['build:preview:installer'], 'npm run build:preview');
  const instructions = fs.readFileSync(path.resolve(__dirname, '../README.md'), 'utf8');
  assert.match(instructions, /^npm --prefix tauri run build:preview\r?$/m);
  assert.ok(instructions.includes('build:preview:signed'));
});

test('Preview explicitly targets the current user and reserves update signatures for the signed build', () => {
  const {bundle} = preview;
  assert.equal(bundle.active, true);
  assert.deepEqual(bundle.targets, ['nsis']);
  assert.equal(bundle.windows.nsis.installMode, 'currentUser');
  assert.deepEqual(bundle.windows.nsis.languages, ['Russian']);
  assert.equal(bundle.createUpdaterArtifacts, false);
  assert.equal(scripts['build:preview:signed'], 'node preview-release.cjs');
  assert.ok(!preview.plugins.updater.pubkey);
});

test('invalid installer metadata is rejected before constructing a Preview update', () => {
  for (const changed of [
    {active: false},
    {targets: ['msi']},
    {windows: {nsis: {installMode: 'perMachine'}}},
  ]) {
    const bundle = {...preview.bundle, ...changed};
    assert.throws(() => manifest({...preview, bundle}), /NSIS/);
  }
});

test('signed packaging fails before starting the build when Preview keys are absent', () => {
  const env = {...process.env};
  delete env.ANALIZ_PREVIEW_V2_UPDATER_PUBLIC_KEY;
  delete env.TAURI_SIGNING_PRIVATE_KEY;
  const result = spawnSync(process.execPath, [path.resolve(__dirname, '../preview-release.cjs')], {
    encoding: 'utf8', windowsHide: true, env
  });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /ANALIZ_PREVIEW_V2_UPDATER_PUBLIC_KEY/);
  assert.doesNotMatch(result.stdout, /Built application/);
});
