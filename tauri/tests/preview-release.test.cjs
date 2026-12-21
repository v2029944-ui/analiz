'use strict';
const {test} = require('node:test');
const assert = require('node:assert/strict');
const {manifest, file, manifestName} = require('../preview-release.cjs');
const config = require('../src-tauri/tauri.preview.conf.json');
const stable = require('../src-tauri/tauri.conf.json');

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
    {identifier: stable.identifier}, {version: '1.13.23'}, {version: '2.0.0'},
    {mainBinaryName: 'analiz-rabot-tauri'}, {plugins: stable.plugins},
    {plugins: {updater: {endpoints: [...config.plugins.updater.endpoints, ...stable.plugins.updater.endpoints]}}}]) {
    assert.throws(() => manifest({...config, ...changed}, 'test-signature'), /Preview/);
  }
  assert.throws(() => manifest(config, '   '), /подпись/);
});

test('both channels belong exclusively to the independent repository', () => {
  const root = 'https://github.com/v2029944-ui/analiz/releases/download/';
  assert.deepEqual(stable.plugins.updater.endpoints, [root + 'tauri-updates/tauri-latest.json']);
  assert.deepEqual(config.plugins.updater.endpoints, [root + 'tauri-preview-updates/tauri-preview.json']);
  const updater = {endpoints: [config.plugins.updater.endpoints[0].replace('/analiz/', '/other/')]};
  assert.throws(() => manifest({...config, plugins: {...config.plugins, updater}}, 'test-signature'), /Preview/);
});
