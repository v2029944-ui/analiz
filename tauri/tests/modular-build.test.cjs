'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const {buildUnified} = require('../unified-build.cjs');

const root = path.resolve(__dirname, '../..');
const read = name => fs.readFileSync(path.join(root, name), 'utf8');
const source = read('index.html');

test('the browser entry loads the standalone styles and both controllers from local files', () => {
  assert.equal(/<style\b|<script(?![^>]*\bsrc=)/i.test(source), false, 'inline CSS or JS in index.html');
  const scripts = [...source.matchAll(/<script src="([^"]+)"><\/script>/g)].map(m => m[1]);
  const links = [...source.matchAll(/<link rel="stylesheet" href="([^"]+)">/g)].map(m => m[1]);
  assert.equal(scripts.length, 2);
  assert.equal(links.length, 1);
  for (const asset of [...scripts, ...links]) {
    assert.match(asset, /^tauri\/[a-z0-9-]+\.(?:css|js)$/);
    assert.ok(read(asset).length);
  }
  assert.match(read(links[0]), /@font-face/);
  assert.match(read(scripts[0]), /XLSX/);
  assert.match(read(scripts[1]), /window\.appReady=main\(\);/);
  assert.doesNotMatch([...scripts.map(read), source].join('\n'), /tauri-bridge\.js|window\.unifiedOriginal\s*=/);
});

test('desktop templates use the shared input, local styles and named slots instead of rewriting source', () => {
  const {html} = buildUnified(source);
  assert.equal(/<style\b|<script(?![^>]*\bsrc=)/i.test(html), false, 'inline CSS or JS in desktop index');
  assert.match(html, /<link rel="stylesheet" href="tauri-base\.css">/);
  assert.doesNotMatch(html, /<!--\s*@|<template\b|browser-(?:app|xlsx)\.js/);
  assert.equal(read('tauri/unified-build.cjs').includes('replaceRequired'), false);
  const title = /<title>[^<]+<\/title>/;
  assert.match(source, title);
  assert.match(buildUnified(source.replace(title, '<title>Контрольный заголовок</title>')).html, /<title>Контрольный заголовок<\/title>/);
  const missing = source.replace('id="groupEditor"', 'id="invalidGroupEditor"');
  assert.notEqual(missing, source);
  assert.throws(() => buildUnified(missing), /groupEditor/);
});

test('the build refuses absent, ambiguous or unexpected template components', () => {
  const token = '<!-- @slot charts -->';
  assert.ok(source.includes(token));
  for (const bad of ['', token + token, '<!-- @slot unknown -->']) {
    assert.throws(() => buildUnified(source.replace(token, bad)), /slot|charts|unknown/i);
  }
});

test('the desktop presenter composes declarations without matching browser function text', () => {
  const controller = read('tauri/browser-app.js');
  const changed = controller.replace('function appearancePreferences(', 'function  appearancePreferences (');
  assert.notEqual(changed, controller);
  const {script} = buildUnified(source, {controller: changed});
  const context = {window: {}};
  vm.runInNewContext(script, context);
  assert.equal(vm.runInNewContext('appearancePreferences(null,null,null).theme', context), 'dark');
  assert.equal(context.window.appReady, undefined);
  const extra = 'window.unexpectedStartup = true;\n' + controller;
  assert.throws(() => buildUnified(source, {controller: extra}), /bootstrap changed/);
  assert.throws(() => buildUnified(source, {controller: controller.replace('function drawChart(', 'function missingPlot(')}), /drawChart/);
});

test('a missing SQL chart implementation cannot silently enable browser history aggregation', t => {
  const readFile = fs.readFileSync;
  const charts = path.join(root, 'tauri/desktop-charts.js');
  const text = readFile(charts, 'utf8');
  const end = text.indexOf('function drawChart(');
  assert.ok(end > 0);
  t.mock.method(fs, 'readFileSync', (file, ...args) =>
    file === charts ? text.slice(0, end) : readFile(file, ...args));
  assert.throws(() => buildUnified(source), /drawChart/);
});
