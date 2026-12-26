'use strict';
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const { desktopScripts } = require('../unified-build.cjs');
const root = path.resolve(__dirname, '../..');
const read = name => fs.readFileSync(path.join(root, name), 'utf8');
const map = read('docs/ARCHITECTURE.md');

test('Preview map follows the loaded scripts, IPC and native handlers', () => {
  const bridge = read('tauri/bridge.js');
  const main = read('tauri/src-tauri/src/main.rs');
  for (const name of ['bridge', 'unified-reports', 'analysis-summary', 'period-dynamics', 'unified-analytics',
    'report-picker', 'report-presets', 'managed-reports']) {
    assert.ok(desktopScripts.includes(name), name);
    assert.ok(map.includes(name + '.js'), name);
  }
  const commands = [...new Set(map.match(/\bnative_[a-z_]+\b(?!\.rs)/g))];
  for (const required of ['native_import_sheets', 'native_parts_import_apply', 'native_parts_import_outcome',
    'native_settings_bootstrap', 'native_managed_report', 'native_daily_analysis_summary',
    'native_daily_analysis_trends', 'native_analysis_work_timelines']) {
    assert.ok(commands.includes(required), required);
  }
  for (const command of commands) {
    assert.ok(bridge.includes("'" + command + "'"), command);
    assert.match(main, new RegExp('\\b' + command + '\\s*,'));
    let file = 'commands/native_analysis_queries';
    if (command === 'native_settings_bootstrap') file = 'main';
    else if (command === 'native_managed_report') file = 'commands/personal/managed_reports';
    else if (command === 'native_import_sheets' || command.startsWith('native_parts_')) file = 'commands/import/mod';
    assert.ok(read('tauri/src-tauri/src/' + file + '.rs').includes('fn ' + command + '('), command);
  }
});

test('Independent review lists only the selected renderer and synthetic test files', () => {
  const request = JSON.parse(read('tauri/tests/preview-review.json'));
  assert.deepEqual(Object.keys(request).sort(), ['files', 'instruction']);
  assert.deepEqual(request.files, [
    'tauri/period-dynamics.js', 'tauri/analysis-summary.js',
    'tests/fixtures/period-dynamics-desktop.js', 'tauri/tests/test_period_dynamics_browser.py',
  ]);
  for (const file of request.files) assert.ok(read(file).trim());
  assert.ok(request.instruction.trim());
});
