'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const read = file => fs.readFileSync(path.resolve(__dirname, '..', file), 'utf8');
const json = file => JSON.parse(read(file));

test('Preview, Tauri, npm and Cargo identify the same application version', () => {
  const version = json('src-tauri/tauri.conf.json').version;
  assert.match(version, /^\d+\.\d+\.\d+(?:-[\w.-]+)?$/);
  const lock = json('package-lock.json');
  const cargo = read('src-tauri/Cargo.toml').split(/^\[/m).find(section => section.startsWith('package]'));
  const locked = read('src-tauri/Cargo.lock').split('[[package]]')
    .filter(section => /^name = "analiz-rabot-tauri"$/m.test(section));
  assert.equal(locked.length, 1);
  const cargoVersion = section => section.match(/^version\s*=\s*"([^"]+)"/m)?.[1];
  for (const [file, actual] of Object.entries({
    'src-tauri/tauri.preview.conf.json': json('src-tauri/tauri.preview.conf.json').version,
    'package.json': json('package.json').version,
    'package-lock.json': lock.version,
    'package-lock.json root package': lock.packages[''].version,
    'src-tauri/Cargo.toml': cargoVersion(cargo),
    'src-tauri/Cargo.lock': cargoVersion(locked[0]),
  })) assert.equal(actual, version, file + ' must match tauri.conf.json');
});

test('the Preview CI checks versions before running the renderer suite', () => {
  assert.equal(json('package.json').scripts['check:versions'], 'node --test tests/versions.test.cjs');
  assert.match(read('../.github/workflows/preview-renderer.yml'), /^\s*run: npm --prefix tauri run check:versions\s*$/m);
});

test('the Preview upgrade check targets the preceding version and pins its installer', () => {
  const version = json('src-tauri/tauri.preview.conf.json').version;
  const script = read('tests/preview_upgrade.py');
  const previous = script.match(/^PREVIOUS = "([^"]+)"/m)?.[1];
  const [,series,number] = version.match(/^(.+-preview\.)(\d+)$/);
  assert.equal(previous, series + (Number(number) - 1));
  assert.match(script, /^PIN = "[a-f0-9]{64}"$/m);
  // Match the published installer, not just a well-formed SHA-256 from an older release.
  assert.equal(previous, '2.0.0-preview.10');
  assert.match(script, /^LEGACY = "2\.0\.0-preview\.8"$/m);
  assert.equal(script.match(/^LEGACY_PIN = "([^"]+)"$/m)?.[1],
    'b2af80495ddd561e7e935d121d549d55befb61deee2016c354e1feb903638463');
  assert.match(script, /^\s*install\(legacy, dest, LEGACY_PIN\)$/m);
  assert.equal(script.match(/^PIN = "([^"]+)"/m)?.[1],
    'c9abf0311bd815ffb0a1ceb219d96a0a0022d37935985e4e34c4e1a5ca7f9b40');
  assert.match(script, /^\s*install\(previous, dest, PIN\)$/m);
  assert.match(read('release-notes/' + version + '.md'), new RegExp('Preview ' + number + '\\b'));
});
