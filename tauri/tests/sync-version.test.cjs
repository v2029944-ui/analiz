'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {spawnSync} = require('node:child_process');

const project = path.resolve(__dirname, '..');
const script = 'scripts/sync-version.cjs';
const config = 'src-tauri/tauri.conf.json';
const cargoLock = 'src-tauri/Cargo.lock';
const files = [config, 'src-tauri/tauri.preview.conf.json', 'package.json',
  'package-lock.json', 'src-tauri/Cargo.toml', cargoLock];
const read = (dir, name) => fs.readFileSync(path.join(dir, name), 'utf8');
const snapshot = dir => files.map(name => read(dir, name));

function run(dir, ...args) {
  return spawnSync(process.execPath, [path.join(dir, script), ...args],
    {cwd: path.dirname(dir), encoding: 'utf8'});
}

function fixture(t) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'analiz-version-'));
  t.after(() => fs.rmSync(dir, {recursive: true, force: true}));
  for (const file of [script, ...files]) {
    const target = path.join(dir, file);
    fs.mkdirSync(path.dirname(target), {recursive: true});
    fs.writeFileSync(target, read(project, file).replace(/\r?\n/g, '\r\n'));
  }
  return dir;
}

test('npm exposes the version sync command', () => {
  assert.equal(JSON.parse(read(project, 'package.json')).scripts['sync:version'], 'node scripts/sync-version.cjs');
});

test('sync-version checks all manifests and locks from any working directory', () => {
  const result = run(project, '--check');
  assert.equal(result.status, 0, result.stderr);
});

test('check is read-only and sync only edits the application versions', t => {
  const dir = fixture(t);
  const current = JSON.parse(read(dir, config)).version;
  const next = current === '3.1.0-preview.12' ? '3.1.0-preview.13' : '3.1.0-preview.12';
  const expected = snapshot(dir).map((text, i) => {
    const field = files[i] === cargoLock ? /(^name = "analiz-rabot-tauri"\r?\nversion = ")[^"]+/m
      : files[i].endsWith('.toml') ? /(^version = ")[^"]+/m : /(^  "version": ")[^"]+/m;
    const updated = text.replace(field, '$1' + next);
    return files[i] === 'package-lock.json'
      ? updated.replace(/(^      "version": ")[^"]+/m, '$1' + next) : updated;
  });
  fs.writeFileSync(path.join(dir, config), expected[0]);
  const before = snapshot(dir);
  const check = run(dir, '--check');
  assert.equal(check.status, 1);
  for (const name of files.slice(1)) assert.ok(check.stderr.includes(name), check.stderr);
  assert.deepEqual(snapshot(dir), before);
  const sync = run(dir);
  assert.equal(sync.status, 0, sync.stderr);
  assert.deepEqual(snapshot(dir), expected);
  assert.equal(run(dir, '--check').status, 0);
  assert.equal(run(dir).status, 0);
  assert.deepEqual(snapshot(dir), expected);
});

test('missing Cargo package or invalid source version prevents all writes', t => {
  const dir = fixture(t);
  const original = read(dir, cargoLock);
  const pkg = path.join(dir, 'package.json');
  fs.writeFileSync(pkg, JSON.stringify({...JSON.parse(read(dir, 'package.json')), version: '0.1.0'}));
  fs.writeFileSync(path.join(dir, cargoLock), original.replace('name = "analiz-rabot-tauri"', 'name = "other"'));
  const before = snapshot(dir);
  assert.equal(run(dir).status, 1);
  assert.deepEqual(snapshot(dir), before);
  fs.writeFileSync(path.join(dir, cargoLock), original);
  fs.writeFileSync(path.join(dir, config), '{"version":"invalid"}');
  const invalid = snapshot(dir);
  assert.equal(run(dir).status, 1);
  assert.deepEqual(snapshot(dir), invalid);
});
