'use strict';
// Pin the public verification key in the reviewed source. No signing material belongs on a runner.
const assert = require('node:assert/strict');
const {createHash} = require('node:crypto');
const fs = require('node:fs');
const exe = process.argv[2];
const key = exe ? process.env.PREVIEW_EXPECTED_PUBLIC : process.env.ANALIZ_PREVIEW_UPDATER_PUBLIC_KEY;
const fingerprint = '03d3be0bbfb64dc49abbc4c04c7e54f89d6abfadeb2e381b58559571c37cb8cc';
assert.equal(createHash('sha256').update(key || '').digest('hex'), fingerprint, 'Unexpected Preview key');
if (exe) {
  const bytes = fs.readFileSync(exe);
  assert.ok(bytes.includes(Buffer.from(key)), 'The installed Preview does not contain its verification key');
  assert.ok(bytes.includes(Buffer.from('https://github.com/v2029944-ui/analiz/releases/download/tauri-preview-updates/tauri-preview.json')),
    'Missing Preview update channel');
}
console.log('Verified Preview public key SHA-256', fingerprint);
