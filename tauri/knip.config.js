'use strict';

const {desktopScripts} = require('./unified-build.cjs');
const {browserAssets} = require('./browser-contract.cjs');
const {presentationFiles} = require('./desktop-compiler.cjs');

// prepare.cjs copies these scripts into the WebView instead of importing them.
// The shared presentation and its platform components are read as JS source.
const webview = desktopScripts
  .filter(name => name !== 'unified-original')
  .map(name => name === 'workspace' ? 'workspace/index.tsx' : name + '.js');

module.exports = {
  entry: [
    ...webview,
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
    'check-update-signing.cjs', // Invoked directly by the release workflow.
    'publish.cjs',
  ],
};
