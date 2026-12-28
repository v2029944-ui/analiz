'use strict';

const {readFileSync} = require('node:fs');
const {join} = require('node:path');
const {desktopScripts} = require('./unified-build.cjs');
const {browserAssets} = require('./browser-contract.cjs');
const {presentationFiles} = require('./desktop-compiler.cjs');

// prepare.cjs copies these scripts into the WebView instead of importing them.
// The shared presentation and its platform components are read as JS source.
const webview = desktopScripts
  .filter(name => name !== 'unified-original')
  .map(name => name === 'workspace' ? 'workspace/index.tsx' : name + '.js');

// The isolated WebView bootstrap is embedded by Rust, outside the JS bundle.
const native = readFileSync(join(__dirname, 'src-tauri/src/main.rs'), 'utf8');
const injected = [...native.matchAll(/initialization_script\(include_str!\("([\w/-]+\.js)"\)\)/g)]
  .map(([, name]) => 'src-tauri/src/' + name);

module.exports = {
  entry: [
    ...webview,
    ...injected,
    browserAssets.app,
    browserAssets.xlsx,
    ...presentationFiles,
    'native-folder-auto-import.js',
    'native-folder-status.js',
    'bridge-window.d.ts',
    'ipc-contract.d.ts', // Generated public Rust command declarations, checked by check:ipc.
    'tests/*.test.cjs',
    'tests/shared_report_paging.js', // Injected by windows_shared_smoke.py.
    'tests/preview-key.cjs', // Called by the native Preview workflow and installer test.
    'tests/hosted-v2/feed.cjs', // Launched by hosted-v2/stand.py on the disposable runner.
    'check-update-signing.cjs', // Invoked directly by the release workflow.
    'publish.cjs',
  ],
};
