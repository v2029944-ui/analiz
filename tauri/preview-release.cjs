'use strict';
// Produce local, signed Preview artifacts only. This script cannot publish them.
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const {spawnSync} = require('node:child_process');
const {createHash} = require('node:crypto');
const {verifyInstaller} = require('./publish.cjs');
const config = require('./src-tauri/tauri.preview.conf.json');
const stable = require('./src-tauri/tauri.conf.json');
const base = 'https://github.com/v2029944-ui/analiz/releases/download/';
const manifestName = 'tauri-preview.json';
const file = 'Analiz-rabot-Preview-Windows-x64-setup.exe';
const tag = version => 'tauri-preview-v' + version;
const feed = base + 'tauri-preview-updates-v2/' + manifestName;
const previousPin = '03d3be0bbfb64dc49abbc4c04c7e54f89d6abfadeb2e381b58559571c37cb8cc';

function checkPublicFormat(key) {
  const bytes = Buffer.from(key, 'base64');
  const [comment, encoded, ...extra] = bytes.toString('utf8').trimEnd().split(/\r?\n/);
  const raw = Buffer.from(encoded || '', 'base64');
  if (bytes.toString('base64') !== key || !comment.startsWith('untrusted comment: ') ||
      extra.length || raw.length !== 42 || raw.toString('base64') !== encoded ||
      raw.subarray(0, 2).toString() !== 'Ed') {
    throw Error('Неверный формат открытого ключа Tauri.');
  }
}

function requirePreviewKey(key) {
  checkPublicFormat(key?.trim() || '');
  const pin = fs.readFileSync(path.join(__dirname, 'src-tauri/preview-v2.sha256'), 'utf8').trim();
  if (!/^[a-f0-9]{64}$/.test(pin) || pin === previousPin || !key ||
      createHash('sha256').update(key.trim()).digest('hex') !== pin) {
    throw Error('Не подтверждён отдельный открытый ключ Preview v2.');
  }
  return pin;
}

function validatePreview(preview) {
  if (preview.productName === stable.productName) {
    throw Error('Имя продукта Preview должно отличаться от имени обычной сборки.');
  }
  if (preview.productName === 'Анализ работ 2') {
    throw Error('Имя продукта Preview должно отличаться от «Анализ работ 2».');
  }
  const {version, identifier, mainBinaryName, plugins} = preview;
  const endpoints = plugins?.updater?.endpoints;
  const number = Number(/^2\.0\.0-preview\.([1-9]\d*)$/.exec(version)?.[1] || 0);
  if (number < 15 || number > 0xffffffff ||
      preview.productName !== 'Анализ работ 2.0 Preview' ||
      identifier !== 'local.analiz.rabot.tauri.preview.ab' || mainBinaryName !== 'analiz-rabot-preview' ||
      plugins?.analiz?.dataModel !== 'parts-only' ||
      plugins?.updater?.requireSignedVersion !== true ||
      !Array.isArray(endpoints) || endpoints.length !== 1 ||
      endpoints[0] !== feed) {
    throw Error('Проверьте версию, идентификатор, имя программы и отдельный канал Preview.');
  }
  const {bundle} = preview;
  if (bundle?.active !== true || !Array.isArray(bundle.targets) || bundle.targets.length !== 1 ||
      bundle.targets[0] !== 'nsis' || bundle.windows?.nsis?.installMode !== 'currentUser') {
    throw Error('Preview требует установщик NSIS для текущего пользователя.');
  }
}

function manifest(preview, signature) {
  validatePreview(preview);
  const {version} = preview;
  if (!signature?.trim()) throw Error('Отсутствует подпись установщика Preview.');
  return {
    version, pub_date: new Date().toISOString(),
    notes: 'Предварительная версия «Анализа работ 2.0» с отдельной личной базой А/Б.',
    platforms: {'windows-x86_64': {signature: signature.trim(), url: base + tag(version) + '/' + file}},
  };
}

// The expected version comes from the reviewed release, not from the feed.
function verifyPreviewPayload(installer, publicKey, detached, document, expectedVersion) {
  checkPublicFormat(publicKey);
  const signature = detached.trim();
  const expected = manifest({...config, version: expectedVersion}, signature);
  const target = document?.platforms?.['windows-x86_64'];
  if (document?.version !== expectedVersion || !target ||
      Object.keys(document.platforms).length !== 1 ||
      target.url !== expected.platforms['windows-x86_64'].url || target.signature !== signature ||
      'url' in document || 'signature' in document) {
    throw Error('Манифест Preview не соответствует версии, адресу или подписи.');
  }
  verifyInstaller(installer, publicKey, signature);
  // Only interpret the trusted comment after verifying its global signature.
  const envelope = Buffer.from(signature, 'base64');
  const lines = envelope.toString('utf8').trimEnd().split(/\r?\n/);
  const fields = lines[2]?.split('\t').filter(field => field.startsWith('version:'));
  if (envelope.toString('base64') !== signature || lines.length !== 4 ||
      fields?.length !== 1 || fields[0] !== 'version:' + expectedVersion) {
    throw Error('Подписанная версия Preview не совпадает с ожидаемой.');
  }
}

// Single release gate for an already built setup, including offline signing.
// No pin, version or channel override is accepted from the downloaded files.
function verifyPreviewRelease(installer, publicKey, detached, document, expectedSha256) {
  const pin = requirePreviewKey(publicKey);
  const digest = () => createHash('sha256').update(fs.readFileSync(installer)).digest('hex');
  if (typeof expectedSha256 !== 'string' || digest() !== expectedSha256.toLowerCase()) {
    throw Error('SHA-256 установщика не совпадает с проверенным артефактом.');
  }
  verifyPreviewPayload(installer, publicKey.trim(), detached, document, config.version);
  const sha256 = digest();
  if (sha256 !== expectedSha256.toLowerCase()) throw Error('Установщик изменился во время проверки.');
  return {version: config.version, sha256, pin, feed};
}

function build(outRoot = path.join(__dirname, 'release')) {
  const key = process.env.ANALIZ_PREVIEW_V2_UPDATER_PUBLIC_KEY?.trim();
  if (!key || !process.env.TAURI_SIGNING_PRIVATE_KEY) throw Error('Для Preview нужны отдельный открытый ключ ANALIZ_PREVIEW_V2_UPDATER_PUBLIC_KEY и ключ подписи Tauri.');
  if (process.platform !== 'win32' || process.arch !== 'x64') throw Error('Для сборки требуется Windows x64.');
  requirePreviewKey(key);
  validatePreview(config);
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'analiz-preview-'));
  try {
    const override = path.join(temp, 'preview.json');
    fs.writeFileSync(override, JSON.stringify({
      ...config,
      bundle: {...config.bundle, createUpdaterArtifacts: true},
      plugins: {...config.plugins, updater: {...config.plugins.updater, pubkey: key}},
    }));
    require('./prepare.cjs').prepare();
    const cli = path.join(path.dirname(require.resolve('@tauri-apps/cli')), 'tauri.js');
    for (const args of [['icon', 'assets/icon.svg', '--output', 'src-tauri/icons'],
      ['build', '--config', override, '--bundles', 'nsis', '--', '--locked']]) {
      const result = spawnSync(process.execPath, [cli, ...args], {cwd: __dirname, stdio: 'inherit'});
      if (result.error) throw result.error;
      if (result.status !== 0) throw Error('Сборка Preview завершилась с ошибкой.');
    }
    const target = path.resolve(__dirname, process.env.CARGO_TARGET_DIR || 'src-tauri/target');
    const installer = path.join(target, 'release/bundle/nsis', config.productName + '_' + config.version + '_x64-setup.exe');
    const signature = fs.readFileSync(installer + '.sig', 'utf8').trim();
    const document = manifest(config, signature);
    const sha256 = createHash('sha256').update(fs.readFileSync(installer)).digest('hex');
    verifyPreviewRelease(installer, key, signature, document, sha256);
    const out = path.join(outRoot, tag(config.version));
    fs.mkdirSync(out, {recursive: true});
    fs.copyFileSync(installer, path.join(out, file));
    verifyPreviewRelease(path.join(out, file), key, signature, document, sha256);
    fs.writeFileSync(path.join(out, file + '.sig'), signature + '\n');
    fs.writeFileSync(path.join(out, manifestName), JSON.stringify(document, null, 2) + '\n');
    return out;
  } finally {
    fs.rmSync(temp, {recursive: true, force: true});
  }
}

if (require.main === module) console.log('Подписанная сборка Preview сохранена в ' + build());
module.exports = {manifest, build, file, manifestName, feed, requirePreviewKey, verifyPreviewRelease, verifyPreviewPayload};
