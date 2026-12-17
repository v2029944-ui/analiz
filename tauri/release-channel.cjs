'use strict';

const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');

const channelTag = 'tauri-updates';
const manifestName = 'tauri-latest.json';
const sha256 = bytes => crypto.createHash('sha256').update(bytes).digest('hex');
const manifestReadDelays = [0, 1000, 2000, 4000, 8000];
const manifestPromotionDelays = [...manifestReadDelays, 15000, 30000, 60000];

function compareVersions(a, b) {
  const other = b.split('.').map(BigInt);
  for (const [index, part] of a.split('.').map(BigInt).entries()) {
    if (part !== other[index]) return part < other[index] ? -1 : 1;
  }
  return 0;
}

function attemptNames(hash) {
  const pendingName = `tauri-latest.pending-${hash}.json`;
  const backupPrefix = `tauri-latest.backup-${hash}-`;
  const previousPrefix = `tauri-latest.previous-${hash}-`;
  return {
    pendingName, backupPrefix, previousPrefix,
    backupName: bytes => `${backupPrefix}${sha256(bytes)}.json`,
    previousName: (asset, bytes) => `${previousPrefix}${asset.id}-${sha256(bytes)}.json`,
  };
}

function channelFiles(github, channel) {
  if (channel.draft || channel.immutable) throw Error('Канал обновлений недоступен для записи.');
  const assets = () => github.channelAssets(channel.id);
  function byName(name) {
    const matches = assets().filter(asset => asset.name === name);
    if (matches.length > 1) throw Error(`Имя служебного файла неоднозначно: ${name}`);
    return matches[0];
  }
  function bytesFor(asset) {
    if (!asset || asset.state !== 'uploaded' || asset.size < 1 || asset.size > 1024 * 1024) {
      throw Error('Файл манифеста отсутствует или не загружен полностью.');
    }
    const bytes = github.readAsset(asset.id);
    if (bytes.length !== asset.size || (asset.digest && asset.digest !== `sha256:${sha256(bytes)}`)) {
      throw Error('Скачанные байты манифеста не совпадают с данными GitHub.');
    }
    return bytes;
  }
  function verifyAsset(asset, expected) {
    if (!bytesFor(asset).equals(expected)) throw Error('Содержимое служебного манифеста не совпадает с ожидаемым.');
    return asset;
  }
  function verifyPublic(expected, delays = manifestReadDelays) {
    let problem;
    for (const milliseconds of delays) {
      if (milliseconds) github.waitForManifest(milliseconds);
      try {
        if (github.publicManifest().equals(expected)) return;
        problem = 'Скачанные байты отличаются.';
      } catch (error) {
        problem = error.message;
      }
    }
    throw Error(`Проверка канонического URL после публикации не подтвердила ожидаемый манифест. ${problem}`);
  }
  function rename(asset, name) {
    const existing = byName(name);
    if (existing?.id === asset.id) return existing;
    if (existing) throw Error(`Имя уже принадлежит другому файлу: ${name}`);
    if (byName(asset.name)?.id !== asset.id) throw Error('Подготовленный файл изменился.');
    try {
      github.renameAsset(asset.id, name);
    } catch (error) {
      if (byName(name)?.id !== asset.id) throw error;
    }
    const observed = byName(name);
    if (observed?.id !== asset.id) throw Error('GitHub не подтвердил переименование манифеста.');
    return observed;
  }
  function restore(previous, expected) {
    verifyAsset(previous, expected);
    verifyAsset(rename(previous, manifestName), expected);
    verifyPublic(expected);
  }
  return {assets, byName, bytesFor, verifyAsset, verifyPublic, rename, restore};
}

function restoreChannel(github, channel, hash, parseManifest, verifyPrevious, confirmMain) {
  if (!/^[a-f0-9]{64}$/.test(hash ?? '')) throw Error('Укажите полный SHA-256 кандидата прерванной попытки.');
  const {pendingName, backupPrefix, previousPrefix, backupName, previousName} = attemptNames(hash);
  const {assets, byName, bytesFor, verifyAsset, restore} = channelFiles(github, channel);
  function requireVacant() {
    if (byName(manifestName)) throw Error('Канонический манифест уже существует. Восстановление остановлено.');
  }
  function verifiedPair() {
    const files = assets();
    const displaced = files.filter(asset => asset.name.startsWith(previousPrefix));
    const backups = files.filter(asset => asset.name.startsWith(backupPrefix));
    if (displaced.length !== 1 || backups.length !== 1 || displaced[0].id === backups[0].id) {
      throw Error('Для этой попытки не найдена одна однозначная пара previous и backup.');
    }
    const [previous] = displaced;
    const [backup] = backups;
    const original = bytesFor(previous);
    if (previous.name !== previousName(previous, original) || backup.name !== backupName(original)) {
      throw Error('ID или SHA-256 резервных файлов не совпадают.');
    }
    verifyAsset(backup, original);
    // A successfully promoted candidate no longer has its pending name.
    // Requiring the pending bytes ties this pair to an interrupted promotion.
    const pending = byName(pendingName);
    const candidate = bytesFor(pending);
    if (sha256(candidate) !== hash) throw Error('SHA-256 кандидата не совпадает с указанной попыткой.');
    const manifest = parseManifest(original);
    const candidateVersion = parseManifest(candidate).version;
    if (compareVersions(manifest.version, candidateVersion) >= 0) {
      throw Error('Резерв не содержит предыдущую версию прерванной попытки.');
    }
    return {previous, backup, pending, original, manifest, candidateVersion};
  }

  requireVacant();
  const checked = verifiedPair();
  verifyPrevious(checked.manifest, checked.candidateVersion);
  const current = verifiedPair();
  if (current.previous.id !== checked.previous.id || current.backup.id !== checked.backup.id ||
      current.pending.id !== checked.pending.id || !current.original.equals(checked.original)) {
    throw Error('Резерв изменился за время проверки подписанного выпуска.');
  }
  confirmMain();
  requireVacant();
  restore(current.previous, current.original);
  return current.manifest.version;
}

function advanceChannel(github, channel, candidate, parseManifest, confirmMain, scratch, verifyBootstrap) {
  const {pendingName, previousPrefix, backupName, previousName} = attemptNames(sha256(candidate.bytes));
  const {assets, byName, bytesFor, verifyAsset, verifyPublic, rename, restore} = channelFiles(github, channel);
  function upload(name, expected) {
    let present = byName(name);
    if (present?.state === 'starter' && present.size === 0) {
      // GitHub may leave an empty placeholder after a 502. Only our exact
      // pending/backup name is eligible for removal here.
      try {
        github.deleteAsset(present.id);
      } catch (error) {
        if (byName(name)?.id === present.id) throw error;
      }
      present = byName(name);
    }
    if (present) return verifyAsset(present, expected);
    const file = path.join(scratch, name);
    fs.writeFileSync(file, expected);
    try {
      github.uploadChannelAsset(file);
    } catch (error) {
      const observed = byName(name);
      if (observed?.state !== 'uploaded') throw error;
      return verifyAsset(observed, expected);
    }
    return verifyAsset(byName(name), expected);
  }

  let current = byName(manifestName);
  const canBootstrap = () => assets().every(asset => asset.name === pendingName) && verifyBootstrap();
  const bootstrap = !current && canBootstrap();
  if (!current && !bootstrap) {
    // A terminated process can leave the old asset under its deterministic
    // name. Use it only with an independently verified copy of its bytes.
    const displaced = assets().filter(asset => asset.name.startsWith(previousPrefix));
    if (displaced.length !== 1) throw Error('Канонический манифест отсутствует. Проверенный резерв этой попытки не найден.');
    const previous = displaced[0];
    const bytes = bytesFor(previous);
    const version = parseManifest(bytes).version;
    if (previous.name !== previousName(previous, bytes) || compareVersions(version, candidate.version) >= 0) {
      throw Error('Не удалось подтвердить предыдущий манифест.');
    }
    verifyAsset(byName(backupName(bytes)), bytes);
    confirmMain();
    restore(previous, bytes);
    current = byName(manifestName);
  }
  const original = current && bytesFor(current);
  if (original) {
    const previous = parseManifest(original);
    const comparison = compareVersions(previous.version, candidate.version);
    if (comparison > 0) throw Error('Канал уже указывает на более новую версию.');
    if (comparison === 0) {
      if (previous.artifact.signature !== candidate.artifact.signature) {
        throw Error('Эта версия уже в канале с другой подписью.');
      }
      if (!original.equals(candidate.bytes)) {
        throw Error('Манифест этой версии уже в канале и отличается от проверенного кандидата.');
      }
      verifyPublic(candidate.bytes, manifestPromotionDelays);
      return false;
    }
    verifyPublic(original);
  }
  const pending = upload(pendingName, candidate.bytes);
  if (original) upload(backupName(original), original);
  if (bootstrap && !canBootstrap()) throw Error('Условия первого заполнения канала изменились. Продвижение остановлено.');
  confirmMain();
  const now = byName(manifestName);
  if (now?.id !== current?.id || (now && !bytesFor(now).equals(original))) {
    throw Error('Канал изменился после проверки. Продвижение остановлено.');
  }
  try {
    if (current) verifyAsset(rename(current, previousName(current, original)), original);
    verifyAsset(rename(pending, manifestName), candidate.bytes);
  } catch (error) {
    try {
      const canonical = byName(manifestName);
      if (canonical?.id === pending.id && bytesFor(canonical).equals(candidate.bytes)) {
        verifyPublic(candidate.bytes, manifestPromotionDelays);
        return true;
      }
      if (!canonical && original) {
        const backup = byName(backupName(original));
        verifyAsset(backup, original);
        const displaced = byName(previousName(current, original));
        restore(displaced?.id === current.id ? displaced : backup, original);
      } else if (canonical?.id === current?.id && original) {
        verifyAsset(canonical, original);
        verifyPublic(original);
      }
    } catch (recovery) {
      throw Error(`Продвижение не подтверждено (${error.message}). Проверьте сохранённые копии и продолжите с проверенного запуска. ${recovery.message}`);
    }
    throw error;
  }
  verifyPublic(candidate.bytes, manifestPromotionDelays);
  return true;
}

module.exports = {advanceChannel, channelTag, compareVersions, manifestName, restoreChannel, sha256};
