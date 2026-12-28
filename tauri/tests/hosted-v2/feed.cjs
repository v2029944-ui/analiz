'use strict';
// Fixed test inputs only. No signing or server control exposed over HTTP.
// The TLS and updater private keys are synthetic, held only by this process.
const assert = require('node:assert/strict');
const crypto = require('node:crypto');
const fs = require('node:fs');
const https = require('node:https');
const path = require('node:path');
const readline = require('node:readline');
const {once} = require('node:events');

const digest = data => crypto.createHash('sha256').update(data).digest('hex');
const out = value => process.stdout.write(JSON.stringify(value) + '\n');
const bridge = '2.0.0-preview.15', next = '2.0.0-preview.16';
const platform = 'windows-x86_64';
const phases = ['idle', 'issuer', 'asset-issuer', 'address', 'signer', 'bytes',
  'version', 'cancel', 'retry', 'upgrade', 'current'];
let server;
function fail(error) {
  console.error(error.stack);
  process.exitCode = 1;
  process.stdin.destroy();
  server?.close();
  server?.closeAllConnections();
}

async function main() {
  const app = path.resolve('src/tauri');
  const {installer, signingFixture} = require(path.join(app, 'tests/fixtures/publish-signing.cjs'));
  const pair = signingFixture(), old = signingFixture();
  const pub = fixture => Buffer.from('untrusted comment: minisign public key\n' +
    fixture.publicKey + '\n').toString('base64');
  const tls = crypto.generateKeyPairSync('ec', {namedCurve: 'prime256v1'});
  const sign = (issuer, data, bound, version = next) => issuer.signedBundle(version, data, bound)
    .get(installer + '.sig').toString();
  const encode = obj => Buffer.from(JSON.stringify(obj) + '\n');
  let phase = 'idle', origin, normal, alien, feed, asset, payload, changed;
  let log = [], errors = 0, pending = 0, release, waiting;
  const manifests = new Map();
  const alerts = [];
  out({public: pub(pair), previousPin: digest(pub(old)),
    spki: tls.publicKey.export({format: 'pem', type: 'spki'})});

  function bundle(number, expected) {
    assert.equal(number, manifests.size ? 16 : 15);
    assert(!payload);
    const file = String(number) + '.bin', data = fs.readFileSync(file);
    assert.equal(digest(data), expected);
    const version = number === 15 ? bridge : next;
    for (const name of ['preview-release.cjs', 'src-tauri/tauri.preview.conf.json']) {
      delete require.cache[require.resolve(path.join(app, name))];
    }
    const gate = require(path.join(app, 'preview-release.cjs'));
    const cfg = require(path.join(app, 'src-tauri/tauri.preview.conf.json'));
    const sig = sign(pair, data, version, version);
    const doc = gate.manifest(cfg, sig);
    const proof = gate.verifyPreviewRelease(file, pub(pair), sig, doc, expected);
    assert.equal(proof.version, version);
    assert.throws(() => gate.verifyPreviewPayload(file, pub(old), sig, doc, version),
      /Подпись не подтверждает/);
    assert.equal(new URL(proof.feed).origin, origin);
    feed = new URL(proof.feed).pathname;
    if (number === 16) {
      assert.equal(new URL(doc.platforms[platform].url).origin, origin);
      asset = new URL(doc.platforms[platform].url).pathname;
      payload = data;
      changed = Buffer.from(data);
      changed[changed.length - 1] ^= 1;
      for (const [name, detached] of [['signer', sign(old, data, next)],
        ['version', sign(pair, data, bridge)]]) {
        const invalid = gate.manifest(cfg, detached);
        assert.throws(() => gate.verifyPreviewRelease(file, pub(pair), detached, invalid, expected),
          name === 'signer' ? /Подпись не подтверждает/ : /Подписанная версия Preview/);
        manifests.set(name, encode(invalid));
      }
      const bad = structuredClone(doc);
      bad.platforms[platform].url = origin + '/unexpected.exe';
      assert.throws(() => gate.verifyPreviewRelease(file, pub(pair), sig, bad, expected),
        /Манифест Preview/);
      manifests.set('address', encode(bad));
    }
    manifests.set(version, encode(doc));
    return {...proof, signature: digest(sig), manifest: digest(encode(doc)), oldTrustRejected: true};
  }

  async function respond(req, res) {
    const current = phase;
    const exact = req.method === 'GET' && req.headers.host === new URL(origin).host
      && current !== 'idle' && payload;
    let bytes, route;
    if (exact && req.url === feed) {
      bytes = manifests.get(current) || manifests.get(next);
      route = feed;
      if (current === 'asset-issuer') server.setSecureContext(alien);
    } else if (exact && req.url === asset) {
      bytes = current === 'bytes' ? changed : payload;
      route = asset;
    }
    // Never echo headers, query strings, unknown paths or any local filesystem data.
    const entry = {phase: current, path: route || 'rejected', status: bytes ? 200 : 404,
      length: bytes?.length || 0, hash: bytes && digest(bytes), finished: false};
    log.push(entry);
    pending++;
    res.once('finish', () => { entry.finished = true; });
    res.once('close', () => { pending--; });
    if (route === asset && bytes && waiting) await waiting;
    res.writeHead(entry.status, {'Connection': 'close', 'Cache-Control': 'no-store',
      'Content-Type': route === feed ? 'application/json' : 'application/octet-stream',
      'Content-Length': entry.length});
    res.end(bytes);
  }

  const input = readline.createInterface({input: process.stdin, crlfDelay: Infinity});
  for await (const line of input) {
    const cmd = JSON.parse(line);
    switch (cmd.op) {
      case 'listen': {
        assert(!server);
        const options = cert => ({key: tls.privateKey.export({format: 'pem', type: 'pkcs8'}),
          cert, minVersion: 'TLSv1.2', secureOptions: crypto.constants.SSL_OP_NO_TICKET});
        normal = options(cmd.cert);
        alien = options(cmd.alien);
        server = https.createServer(normal, (req, res) => respond(req, res).catch(fail));
        server.on('tlsClientError', error => {
          errors++;
          alerts.push({phase, code: /^[A-Z0-9_]+$/.test(error.code) ? error.code : 'UNKNOWN'});
        });
        server.listen(0, '127.0.0.1');
        await once(server, 'listening');
        server.on('error', fail);
        origin = 'https://127.0.0.1:' + server.address().port;
        out({origin});
        break;
      }
      case 'bundle':
        out(bundle(cmd.number, cmd.expected));
        break;
      case 'phase':
        assert(phases.includes(cmd.name) && payload && !pending && !waiting);
        phase = cmd.name;
        server.setSecureContext(phase === 'issuer' ? alien : normal);
        if (phase === 'upgrade') waiting = new Promise(resolve => { release = resolve; });
        out({offset: log.length, errors, manifest: digest(manifests.get(phase) || manifests.get(next)),
          binary: digest(phase === 'bytes' ? changed : payload)});
        break;
      case 'confirmed':
        assert(phase === 'upgrade' && waiting);
        release();
        waiting = release = null;
        out({confirmed: true});
        break;
      case 'log':
        out({log, errors, alerts, pending});
        break;
      default:
        throw new Error('Unknown fixture operation');
    }
  }
  release?.();
  server?.close();
  server?.closeAllConnections();
}

process.on('uncaughtException', fail);
process.on('unhandledRejection', fail);
main().catch(fail);
