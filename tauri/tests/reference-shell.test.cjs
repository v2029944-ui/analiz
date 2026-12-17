'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const {buildUnified} = require('../unified-build.cjs');

const original = fs.readFileSync(path.resolve(__dirname, '../../index.html'), 'utf8');
const {html, script} = buildUnified(original);

test('installed reference screens and detail tools share the same native forms', () => {
  for (const id of ['s1','s2','reportShell','refNative','toolsPage','sheet','upload','groups','storage']) {
    assert.equal(html.split('id="' + id + '"').length - 1, 1, id);
  }
  assert.match(html, /id="refNative"><header class="topbar">/);
  assert.doesNotMatch(html, /id="refData"|id="refWorkspaceDialog"|Исходный макет|<iframe\b|ref-day-2026|Демоданные|3 772 233,26|mountEngine\(/);
  const boot = html.indexOf('src="tauri-unified-app.js"');
  for (const name of ['reference-calendar','reference-detail','reference-results','reference-filters','reference-desktop']) {
    const offset = html.indexOf('src="tauri-' + name + '.js"');
    assert.ok(offset !== -1 && offset < boot);
  }
});

test('desktop scale shares the design card while classic appearance controls remain available', () => {
  function fields(markup) {
    return Array.from(markup.matchAll(/<select id="appearance(Preset|Design|Palette|Theme|Size)"[\s>]/g), match => match[1]);
  }
  assert.deepEqual(fields(original),['Preset','Design','Theme','Palette','Size']);
  assert.deepEqual(fields(html),['Size','Theme','Palette']);
  assert.doesNotMatch(html, /Готовый стиль|id="appearancePresetHelp"/);
  assert.match(html, /<input type="hidden" id="appearancePreset"><div id="styleChoices"><\/div>/);
  assert.match(html, /<legend>Дизайн интерфейса<\/legend>(?:(?!<\/fieldset>)[\s\S])*id="appearanceSize"/);
  assert.doesNotMatch(html, /<div class="appearance-preview">|<fieldset class="appearance-category appearance-size">/);
});

test('desktop starts in reference colors and honors previously selected appearance', () => {
  const context = {window:{}};
  vm.runInNewContext(script, context);
  const theme = args => vm.runInNewContext('appearancePreferences(' + args + ').theme', context);
  assert.equal(theme('null,null,null'), 'dark');
  assert.equal(vm.runInNewContext('appearancePreferences(null,null,null).design', context), 'neon');
  assert.equal(vm.runInNewContext('appearancePreferences("dark","minimal","classic").design', context), 'classic');
  assert.equal(theme('"system","minimal","modern"'), 'system');
  assert.equal(theme('"light","paper","compact"'), 'light');
});


test('main change metric is read only and neighboring periods have a distinct heading',()=>{
 assert.doesNotMatch(html,/data-change-metric=/);assert.match(html,/data-current-change-metric=/);
 assert.match(html,/<h2 id="changesHeading">Изменения между соседними периодами<\/h2>/);
 assert.match(html,/<div class="changes-heading"><h2[^>]*>Значимые изменения<\/h2>/);
});

test('desktop keeps compact scales and normalizes old larger sizes to 100%', () => {
  const context = {window:{}};
  vm.runInNewContext(script, context);
  const options = html.match(/<select id="appearanceSize">([\s\S]*?)<\/select>/)[1];
  const values = Array.from(options.matchAll(/value="([^"]+)"/g), match => match[1]);
  assert.deepEqual(values, ['80', '90', 'standard']);
  for (const value of values) {
    assert.equal(vm.runInNewContext(`uiSizePreference(${JSON.stringify(value)})`, context), value);
  }
  for (const previous of ['large','xlarge','110','125','150']) {
    assert.equal(vm.runInNewContext(`uiSizePreference(${JSON.stringify(previous)})`, context), 'standard');
  }
  assert.equal(vm.runInNewContext('uiSizePreference(null)', context), 'standard');
  assert.equal(html.split('id="appVersion"').length - 1, 1);
  assert.match(html, /id="onlineUpdates"[^>]*>[\s\S]*?Приложение и обновления<\/h2>\s*<span id="appVersion"/);
});

test('reference colors stay readable across palettes in both themes', () => {
  const css = ['reference-shell.css', 'reference-shell-controls.css']
    .map(file => fs.readFileSync(path.join(__dirname, '..', file), 'utf8')).join('');
  assert.ok(css.includes(':scope[data-theme="light"] :is(#s1,#s2,#sharedHeader,#reportShell) .table-viewport tbody tr:hover {background:var(--hover)}'));
  const luminance = hex => {
    const channels = hex.slice(1).match(/../g).map(channel => {
      const value = parseInt(channel, 16) / 255;
      return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
    });
    return channels[0] * 0.2126 + channels[1] * 0.7152 + channels[2] * 0.0722;
  };
  const ratio = (a, b) => {
    const values = [luminance(a), luminance(b)].sort((a,b) => b-a);
    return (values[0]+0.05)/(values[1]+0.05);
  };
  const cssSource = fs.readFileSync(path.resolve(__dirname, '../browser.css'), 'utf8');
  const palettes = [...cssSource.matchAll(/:root\[data-palette="([^"]+)"\]\[data-theme="(light|dark)"\]\{([^}]+)\}/g)];
  assert.ok(palettes.length >= 12);
  for (const [, name, theme, tokens] of palettes) {
    const color = token => tokens.match(new RegExp('--'+token+':(#[0-9a-f]{6})(?:;|$)', 'i'))[1];
    const pairs = ['text','muted','accent','positive','negative','warning'].map(ink => [ink,'hover']);
    pairs.push(['accent','selected'], ['on-accent','accent-fill'], ['on-accent','accent-hover'], ['warning','warning-bg']);
    for (const [ink,background] of pairs)
      assert.ok(ratio(color(ink),color(background)) >= 4.5, [name,theme,ink,background].join(' / '));
    if (theme === 'light')
      for (const ink of ['#075d87','#9c421e']) assert.ok(ratio(ink,color('hover')) >= 4.5, name + ' / ' + ink);
  }
  assert.ok(css.includes(':is(#s1,#s2,#sharedHeader,#reportShell) .table-viewport tbody tr:hover {background:#202833}'));
});

test('deviation and frequency analytics are permanent tab content with optional help', () => {
  for (const [id,heading] of [['usualPanel','usualHeading'],['regularityPanel','regularityHeading']]) {
    assert.ok(html.includes('<section class="panel" id="'+id+'" aria-labelledby="'+heading+'">'));
    const start = html.indexOf('id="'+id+'"');
    const help = html.indexOf('<details class="quick-help"><summary>', start);
    assert.ok(help > start && help < html.indexOf('</section>', start));
  }
});
