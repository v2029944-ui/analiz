'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const {execFileSync} = require('node:child_process');

test('a workspace-free build requires no React or esbuild and removes stale workspace assets', t => {
  const cwd = path.resolve(__dirname, '..');
  const output = fs.mkdtempSync(path.join(os.tmpdir(), 'analiz-no-workspace-'));
  t.after(() => fs.rmSync(output, {recursive: true, force: true}));
  for (const name of ['tauri-workspace.js', 'tauri-workspace.css', 'tauri-workspace-styles.css']) {
    fs.writeFileSync(path.join(output, name), 'obsolete');
  }
  execFileSync(process.execPath, ['-e', [
    "require('node:module').registerHooks({resolve(name, context, next) {",
    "  if (/^(react|react-dom|esbuild)(\\/|$)/.test(name)) throw Error('Optional dependency requested: ' + name);",
    "  return next(name, context);",
    "}});",
    "require('./prepare.cjs').prepare({output: process.argv[1]});",
  ].join('\n'), output], {cwd, windowsHide: true, env: {...process.env, ANALIZ_WORKSPACE: '0'}});
  const html = fs.readFileSync(path.join(output, 'index.html'), 'utf8');
  assert.doesNotMatch(html, /tauri-workspace(?:-styles)?\.(?:js|css)/);
  assert.match(html, /tauri-reference-desktop\.js/);
  assert.match(html, /id="refSettings"/);
  assert.deepEqual(fs.readdirSync(output).filter(name => name.startsWith('tauri-workspace')), []);
});

test('npm omits workspace libraries only with dev tools and always keeps the presentation compiler', () => {
  const pkg = require('../package.json');
  const lock = require('../package-lock.json');
  for (const name of ['react', 'react-dom', 'esbuild']) {
    assert.ok(pkg.devDependencies?.[name], name);
    assert.equal(lock.packages['node_modules/' + name].dev, true, name);
    assert.equal(lock.packages['node_modules/' + name].optional, undefined, name);
    assert.equal(lock.packages[''].devDependencies[name], pkg.devDependencies[name]);
    assert.equal(pkg.dependencies?.[name], undefined);
    assert.equal(pkg.optionalDependencies?.[name], undefined);
  }
  assert.ok(pkg.dependencies.typescript);
  assert.equal(pkg.devDependencies?.typescript, undefined);
  assert.equal(lock.packages[''].dependencies.typescript, pkg.dependencies.typescript);
  assert.equal(lock.packages['node_modules/typescript'].dev, undefined);
});

test('missing workspace tools explain how to install or explicitly build without React', () => {
  const cwd = path.resolve(__dirname, '..');
  assert.throws(() => execFileSync(process.execPath, ['-e', [
    "require('node:module').registerHooks({resolve(name, context, next) {",
    "  if (name === 'esbuild') throw Object.assign(Error('missing esbuild'), {code:'MODULE_NOT_FOUND'});",
    "  return next(name, context);",
    "}});",
    "require('./prepare.cjs').prepare();",
  ].join('\n')], {cwd, windowsHide: true, stdio: 'pipe', env: {...process.env, ANALIZ_WORKSPACE: '1'}}),
  error => /npm ci/.test(error.stderr) && /ANALIZ_WORKSPACE=0/.test(error.stderr));
});
