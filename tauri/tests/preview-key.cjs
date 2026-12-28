'use strict';
// Pin the public verification key in the reviewed source. No signing material belongs on a runner.
const assert = require('node:assert/strict');
const {feed, requirePreviewKey} = require('../preview-release.cjs');
const fs = require('node:fs');
const exe = process.argv[2];
const key = (exe ? process.env.PREVIEW_EXPECTED_PUBLIC : process.env.ANALIZ_PREVIEW_V2_UPDATER_PUBLIC_KEY)?.trim();
const fingerprint = requirePreviewKey(key);
if (exe) {
  const bytes = fs.readFileSync(exe);
  assert.ok(bytes.includes(Buffer.from(key)), 'The installed Preview does not contain its verification key');
  assert.ok(bytes.includes(Buffer.from(feed)), 'Missing Preview v2 update channel');
  assert.ok(!bytes.includes(Buffer.from(feed.replace('-v2/', '/'))), 'Old Preview feed still present');
}
console.log('Verified Preview public key SHA-256', fingerprint);
