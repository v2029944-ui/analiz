'use strict';

const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');

const installer = 'Analiz-rabot-Tauri-Windows-x64-setup.exe';
const repository = 'v2029944-ui/analiz';

function signingFixture() {
  const pair = crypto.generateKeyPairSync('ed25519');
  const id = Buffer.from('f1c72033c7569500', 'hex');
  const publicKey = Buffer.concat([
    Buffer.from('Ed'), id, pair.publicKey.export({format: 'der', type: 'spki'}).subarray(-32),
  ]).toString('base64');

  function signedBundle(version, text = `fixture ${version}`, signedVersion) {
    const bytes = Buffer.from(text);
    const payload = crypto.createHash('blake2b512').update(bytes).digest();
    const signature = crypto.sign(null, payload, pair.privateKey);
    const trustedComment = signedVersion === undefined
      ? `timestamp:0\tfile:${installer}\thashed`
      : 'timestamp:0\tfile:setup.exe\tversion:' + signedVersion;
    const globalSignature = crypto.sign(null,
      Buffer.concat([signature, Buffer.from(trustedComment)]), pair.privateKey);
    const envelope = [
      'untrusted comment: synthetic installer signature',
      Buffer.concat([Buffer.from('ED'), id, signature]).toString('base64'),
      `trusted comment: ${trustedComment}`,
      globalSignature.toString('base64'),
      '',
    ].join('\n');
    const encoded = Buffer.from(envelope).toString('base64');
    const manifest = Buffer.from(JSON.stringify({
      version,
      notes: 'Тестовые данные',
      pub_date: '2024-01-01T00:00:00Z',
      platforms: {'windows-x86_64': {signature: encoded, url:
        `https://github.com/${repository}/releases/download/tauri-v${version}/${installer}`}},
    }, null, 2) + '\r\n');
    return new Map([[installer, bytes], [`${installer}.sig`, Buffer.from(encoded)],
      ['tauri-latest.json', manifest]]);
  }

  function writeBundle(dir, bundle) {
    fs.mkdirSync(dir, {recursive: true});
    for (const [name, bytes] of bundle) fs.writeFileSync(path.join(dir, name), bytes);
  }

  return {publicKey, signedBundle, writeBundle};
}

module.exports = {installer, repository, signingFixture};
