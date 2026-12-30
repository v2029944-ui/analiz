'use strict';
const {test} = require('node:test');
const assert = require('node:assert/strict');
const {manifest, file, manifestName} = require('../preview-release.cjs');
const config = require('../src-tauri/tauri.preview.conf.json');
const stable = require('../src-tauri/tauri.conf.json');

test('Preview release gate checks an independent pin and the exact reviewed digest', t => {
  const fs = require('node:fs'), path = require('node:path');
  const sha = value => require('node:crypto').createHash('sha256').update(value).digest('hex');
  const dir = fs.mkdtempSync(path.join(require('node:os').tmpdir(), 'preview-gate-'));
  t.after(() => fs.rmSync(dir, {recursive: true, force: true}));
  fs.mkdirSync(path.join(dir, 'src-tauri'));
  for (const name of ['preview-release.cjs', 'publish.cjs', 'release-channel.cjs',
    'src-tauri/tauri.preview.conf.json', 'src-tauri/tauri.conf.json']) {
    fs.copyFileSync(path.join(__dirname, '..', name), path.join(dir, name));
  }
  // The only pin written by this test is in the disposable copy.
  const {candidate: sample, upgrade, newKey, oldKey} = require('./fixtures/preview-rotation.cjs').vectors();
  assert.equal(sample.document.version, config.version);
  const pin = path.join(dir, 'src-tauri/preview-v2.sha256');
  const payload = path.join(dir, 'synthetic.bin');
  fs.writeFileSync(payload, sample.body);
  fs.writeFileSync(pin, sha(newKey));
  const {verifyPreviewRelease} = require(path.join(dir, 'preview-release.cjs'));
  const check = (key, digest) => verifyPreviewRelease(payload, key, sample.signature, sample.document, digest);
  const result = check(newKey, sha(sample.body));
  assert.equal(result.version, config.version);
  assert.equal(result.pin, sha(newKey));
  assert.equal(result.sha256, sha(sample.body));
  assert.throws(() => check(oldKey, sha(sample.body)), /ключ/);
  assert.throws(() => check(newKey, sha('another build')), /SHA-256/);
  // A valid signature and digest from Preview 16 cannot approve this release.
  const previous = path.join(dir, 'previous.bin');
  fs.writeFileSync(previous, upgrade.body);
  assert.throws(() => verifyPreviewRelease(previous, newKey, upgrade.signature, upgrade.document,
    sha(upgrade.body)), /Манифест/);
  fs.writeFileSync(pin, 'PENDING_INDEPENDENT_APPROVAL');
  assert.throws(() => check(newKey, sha(sample.body)), /ключ/);
});

test('the preview setup and updater use a dedicated binary, versioned asset and isolated channel', () => {
  const result = manifest(config, ' test-signature ');
  assert.equal(config.bundle.windows.nsis.installMode, 'currentUser');
  assert.equal(config.plugins.updater.requireSignedVersion, true);
  assert.notEqual(config.productName, stable.productName);
  assert.equal(result.version, config.version);
  assert.deepEqual(result.platforms, {'windows-x86_64': {
    url: 'https://github.com/v2029944-ui/analiz/releases/download/tauri-preview-v' + config.version + '/' + file,
    signature: 'test-signature',
  }});
  assert.equal(manifestName, 'tauri-preview.json');
});

test('the Preview manifest rejects the regular product name', () => {
  const collision = {...config, productName: stable.productName};
  assert.throws(() => manifest(collision, 'test-signature'), /имя продукта Preview/i);
});

test('the Preview manifest rejects the production 2.x product name', () => {
  const collision = {...config, productName: 'Анализ работ 2'};
  assert.throws(() => manifest(collision, 'test-signature'), /имя продукта Preview.*Анализ работ 2/i);
});

test('the preview packager refuses stable metadata, mixed endpoints and missing signatures', () => {
  for (const changed of [{plugins: {...config.plugins, updater: {...config.plugins.updater, requireSignedVersion: false}}},
    {identifier: stable.identifier}, {version: '1.13.23'}, {version: '2.0.0'}, {version: '2.0.0-preview.14'},
    {productName: 'Another Preview'},
    {mainBinaryName: 'analiz-rabot-tauri'}, {plugins: stable.plugins},
    {plugins: {updater: {endpoints: [...config.plugins.updater.endpoints, ...stable.plugins.updater.endpoints]}}}]) {
    assert.throws(() => manifest({...config, ...changed}, 'test-signature'), /Preview/);
  }
  assert.throws(() => manifest(config, '   '), /подпись/);
});

test('both channels belong exclusively to the independent repository', () => {
  const root = 'https://github.com/v2029944-ui/analiz/releases/download/';
  assert.deepEqual(stable.plugins.updater.endpoints, [root + 'tauri-updates/tauri-latest.json']);
  assert.deepEqual(config.plugins.updater.endpoints, [root + 'tauri-preview-updates-v2/tauri-preview.json']);
  const old = {...config.plugins.updater, endpoints: [root + 'tauri-preview-updates/tauri-preview.json']};
  assert.throws(() => manifest({...config, plugins: {...config.plugins, updater: old}}, 'test-signature'), /Preview/);
  const updater = {endpoints: [config.plugins.updater.endpoints[0].replace('/analiz/', '/other/')]};
  assert.throws(() => manifest({...config, plugins: {...config.plugins, updater}}, 'test-signature'), /Preview/);
});
