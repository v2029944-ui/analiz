'use strict';
// Produce local, signed Preview artifacts only. This script cannot publish them.
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const {spawnSync} = require('node:child_process');
const {verifyInstaller} = require('./publish.cjs');
const config = require('./src-tauri/tauri.preview.conf.json');
const stable = require('./src-tauri/tauri.conf.json');
const base = 'https://github.com/v2029944-ui/analiz/releases/download/';
const manifestName = 'tauri-preview.json';
const file = 'Analiz-rabot-Preview-Windows-x64-setup.exe';
const tag = version => 'tauri-preview-v' + version;

function validatePreview(preview) {
  if (preview.productName === stable.productName) {
    throw Error('Имя продукта Preview должно отличаться от имени обычной сборки.');
  }
  if (preview.productName === 'Анализ работ 2') {
    throw Error('Имя продукта Preview должно отличаться от «Анализ работ 2».');
  }
  const {version, identifier, mainBinaryName, plugins} = preview;
  const endpoints = plugins?.updater?.endpoints;
  if (!/^2\.\d+\.\d+-preview\.(0|[1-9]\d*)$/.test(version) ||
      identifier !== 'local.analiz.rabot.tauri.preview.ab' || mainBinaryName !== 'analiz-rabot-preview' ||
      plugins?.analiz?.dataModel !== 'parts-only' ||
      plugins?.updater?.requireSignedVersion !== true ||
      !Array.isArray(endpoints) || endpoints.length !== 1 ||
      endpoints[0] !== base + 'tauri-preview-updates/' + manifestName) {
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

function build(outRoot = path.join(__dirname, 'release')) {
  const key = process.env.ANALIZ_PREVIEW_UPDATER_PUBLIC_KEY?.trim();
  if (!key || !process.env.TAURI_SIGNING_PRIVATE_KEY) throw Error('Для Preview нужны отдельный открытый ключ ANALIZ_PREVIEW_UPDATER_PUBLIC_KEY и ключ подписи Tauri.');
  if (process.platform !== 'win32' || process.arch !== 'x64') throw Error('Для сборки требуется Windows x64.');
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
    verifyInstaller(installer, key, signature);
    const out = path.join(outRoot, tag(config.version));
    fs.mkdirSync(out, {recursive: true});
    fs.copyFileSync(installer, path.join(out, file));
    verifyInstaller(path.join(out, file), key, signature);
    fs.writeFileSync(path.join(out, file + '.sig'), signature + '\n');
    fs.writeFileSync(path.join(out, manifestName), JSON.stringify(manifest(config, signature), null, 2) + '\n');
    return out;
  } finally {
    fs.rmSync(temp, {recursive: true, force: true});
  }
}

if (require.main === module) console.log('Подписанная сборка Preview сохранена в ' + build());
module.exports = {manifest, build, file, manifestName};
