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
  // Preview 14 was never published. The last public installer is pinned below.
  const bridge = script.match(/^BRIDGE = "([^"]+)"/m)?.[1];
  assert.equal(bridge, '2.0.0-preview.15');
  const prior = script.match(/^CHANNEL_PREVIOUS = "([^"]+)"/m)?.[1];
  assert.equal(prior, series + (Number(number) - 1));
  assert.equal(script.match(/^CHANNEL_SETUP_PIN = "([^"]+)"/m)?.[1],
    '02ecb27066da166d586176ce4a3c9560847ab89e767eb9e77b6e702a5ee06f1a');
  assert.equal(script.match(/^CHANNEL_APP_PIN = "([^"]+)"/m)?.[1],
    '8e5249f4f55b9fb8c78a14e8cb29481021ed034410f233e745d16000befae163');
  const workflow = read('../.github/workflows/preview-channel.yml');
  assert.match(workflow, /published-upgrade:\s*\n[^]*?steps: &check_update/);
  assert.match(workflow, /published-upgrade-previous:\s*\n[^]*?TEST_PREVIOUS_RELEASE: '1'\s+steps: \*check_update/);
  assert.match(script, /install\(bridge, dest, os\.environ\["BRIDGE_SETUP_HASH"\]\)/);
  assert.match(script, /predecessor = BRIDGE[^]*?if os\.getenv\("TEST_PREVIOUS_RELEASE"\) == "1":/);
  assert.match(script, /install\(package, dest, CHANNEL_SETUP_PIN\)[^]*?source_hash == CHANNEL_APP_PIN[^]*?predecessor = CHANNEL_PREVIOUS/);
  assert.match(script, /channel_upgrade\(launch\(exe, predecessor\), db, version, predecessor\)/);
  assert.doesNotMatch(script, /channel_upgrade\(launch\(exe, PREVIOUS\)/);
  assert.match(script, /^PIN = "[a-f0-9]{64}"$/m);
  // Match the published installer, not just a well-formed SHA-256 from an older release.
  assert.equal(previous, '2.0.0-preview.13');
  assert.equal(script.match(/^SLASH_BASE = "([^"]+)"/m)?.[1], '2.0.0-preview.12');
  assert.match(script, /^LEGACY = "2\.0\.0-preview\.8"$/m);
  assert.equal(script.match(/^LEGACY_PIN = "([^"]+)"$/m)?.[1],
    'b2af80495ddd561e7e935d121d549d55befb61deee2016c354e1feb903638463');
  assert.match(script, /^\s*install\(legacy, dest, LEGACY_PIN\)$/m);
  assert.equal(script.match(/^SLASH_PIN = "([^"]+)"/m)?.[1],
    'f7a00f4f75a08369145517bf2a0f168829f0d05c571c194f33578b2836854b3a');
  assert.match(script, /^\s*install\(slash_base, dest, SLASH_PIN\)$/m);
  assert.equal(script.match(/^PIN = "([^"]+)"/m)?.[1],
    '17d84f2db920902f3885e8fe227094aeca625f192dc6fe95e0ddea9ca2c0aa46');
  assert.match(script, /^\s*install\(previous, dest, PIN\)$/m);
  assert.match(read('release-notes/' + version + '.md'), new RegExp('Preview ' + number + '\\b'));
});
