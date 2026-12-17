'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const fs = require('node:fs');
const native = path.resolve(__dirname, '../src-tauri');
const config = require('../src-tauri/tauri.conf.json');
const preview = require('../src-tauri/tauri.preview.conf.json');
const {manifest} = require('../preview-release.cjs');

test('each profile explicitly selects its format even with identical package versions', () => {
  assert.equal(config.version, preview.version);
  assert.equal(config.plugins.analiz?.dataModel, 'legacy');
  assert.equal(preview.plugins.analiz?.dataModel, 'parts-only');
  assert.notEqual(config.identifier, preview.identifier);
});

test('startup, restore, folder and updater commands never infer the profile from a version', () => {
  const source = path.join(native, 'src');
  const matches = fs.readdirSync(source, {recursive: true}).filter(name => name.endsWith('.rs') &&
    /\.version\s*\.\s*major\b/.test(fs.readFileSync(path.join(source, name), 'utf8')));
  assert.deepEqual(matches, []);
});

test('signed Preview metadata always keeps the A/B profile', () => {
  for (const analiz of [undefined, {dataModel: 'legacy'}, {dataModel: 'unknown'}]) {
    const changed = {...preview, plugins: {...preview.plugins, analiz}};
    assert.throws(() => manifest(changed, 'test-signature'), /Preview/);
  }
});
