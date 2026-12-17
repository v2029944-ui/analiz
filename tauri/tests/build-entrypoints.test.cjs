'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const {execFileSync} = require('node:child_process');
const {scripts} = require('../package.json');
const preview = require('../src-tauri/tauri.preview.conf.json');

test('npm run build uses the frontend compiler with the caller’s workspace setting', () => {
  assert.equal(scripts.build, 'npm run prepare:frontend');
  assert.equal(scripts['prepare:frontend'], 'node prepare.cjs');
});

test('Preview restores its React assets after a build without the workspace', t => {
  const project = path.resolve(__dirname, '..');
  const dir = fs.mkdtempSync(path.join(project, '.preview-build-'));
  t.after(() => fs.rmSync(dir, {recursive: true, force: true}));
  const cwd = path.join(dir, 'tauri');
  fs.mkdirSync(cwd);
  fs.copyFileSync(path.join(project, '../index.html'), path.join(dir, 'index.html'));
  for (const entry of fs.readdirSync(project, {withFileTypes: true})) {
    if ((entry.isFile() && /\.(?:c?js|css|html|json)$/.test(entry.name)) ||
         ['assets', 'workspace'].includes(entry.name)) {
      fs.cpSync(path.join(project, entry.name), path.join(cwd, entry.name), {recursive: true});
    }
  }
  const run = command => {
    const [node, ...args] = command.split(' ');
    assert.equal(node, 'node');
    execFileSync(process.execPath, args, {
      cwd, windowsHide: true, env: {...process.env, ANALIZ_WORKSPACE: '0'},
    });
  };
  const html = () => fs.readFileSync(path.join(cwd, 'web/index.html'), 'utf8');
  run(scripts['prepare:frontend']);
  assert.doesNotMatch(html(), /tauri-workspace/);
  if (preview.build?.beforeBuildCommand) run(preview.build.beforeBuildCommand);
  assert.match(html(), /tauri-workspace\.js/);
  assert.match(html(), /tauri-workspace\.css/);
  assert.match(html(), /tauri-workspace-styles\.css/);
  for (const name of ['tauri-workspace.js', 'tauri-workspace.css', 'tauri-workspace-styles.css']) {
    assert.ok(fs.statSync(path.join(cwd, 'web', name)).size > 0, name);
  }
});

test('the build instructions include the version check and workspace-free entry point', () => {
  const instructions = fs.readFileSync(path.resolve(__dirname, '../README.md'), 'utf8');
  assert.ok(instructions.includes('node scripts/sync-version.cjs --check'));
  assert.ok(instructions.includes('ANALIZ_WORKSPACE'));
  assert.match(instructions, /^npm run build\r?$/m);
});

test('the Preview data path documents profile selection and both startup IPC routes', () => {
  const map = fs.readFileSync(path.resolve(__dirname, '../../docs/ARCHITECTURE.md'), 'utf8');
  for (const name of ['plugins.analiz.dataModel', 'native_analysis_index_type',
    'native_analysis_index_page', 'native_analysis_index_settings']) assert.ok(map.includes(name), name);
});
