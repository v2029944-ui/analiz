'use strict';

const crypto = require('node:crypto');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {spawnSync} = require('node:child_process');
const {advanceChannel, channelTag, compareVersions, manifestName, restoreChannel, sha256} = require('./release-channel.cjs');

const repo = 'v2029944-ui/HTML-test';
const apiRoot = `repos/${repo}`;
const installer = 'Analiz-rabot-Tauri-Windows-x64-setup.exe';
const signatureName = `${installer}.sig`;
const updateUrl = `https://github.com/${repo}/releases/download/${channelTag}/${manifestName}`;
const signedArchive = 'Tauri-signed-Windows';
const versionPattern = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;
const commitPattern = /^[a-f0-9]{40}$/;

// A GitHub Release must describe this exact version; generic default text is
// not acceptable. Read it before running any GitHub CLI operations.
function releaseNotesFile(version){
  if(!/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(version))
    throw Error('Некорректный номер версии для release notes.');
  const file=path.join(__dirname,'release-notes',version+'.md');
  let notes;
  try{notes=fs.readFileSync(file,'utf8');}
  catch{throw Error('Для выпуска '+version+' необходим tauri/release-notes/'+version+'.md с описанием изменений.');}
  const normalized=notes.replace(/\r\n/g,'\n').trim();
  if(normalized.length<55||!/^#{1,3}\s+.+/m.test(normalized)||
     !/^\s*[-*]\s+\S.+/m.test(normalized)||
     /\b(?:TODO|TBD)\b|ЗАПОЛНИТЬ|ОПИСАНИЕ ИЗМЕНЕНИЙ/i.test(normalized))
    throw Error('Release notes должны содержать заголовок и конкретный список изменений, без заглушек.');
  return file;
}
function githubClient() {
  function call(bin, args) {
    const result = spawnSync(bin, args, {windowsHide: true, timeout: 180_000, maxBuffer: 8 * 1024 * 1024});
    if (result.error) throw result.error;
    if (result.status !== 0) {
      // GitHub CLI may include a time-limited, signed download URL in stderr.
      const message = result.stderr?.toString().trim().replace(/(https?:\/\/[^\s"'<>?#]+)[?#][^\s"'<>]*/gi, '$1');
      throw Error(message || `Ошибка ${bin}`);
    }
    return Buffer.from(result.stdout ?? '');
  }
  const gh = args => call('gh', args);
  const json = (...args) => JSON.parse(gh(['api', ...args]));
  function pages(endpoint) {
    const result = json('--paginate', '--slurp', endpoint);
    if (!Array.isArray(result) || result.length === 0 || !result.every(Array.isArray)) {
      throw Error('GitHub вернул некорректные страницы списка.');
    }
    return result.flat();
  }
  const assetRoute = id => {
    if (!Number.isSafeInteger(id) || id < 1) throw Error('Некорректный ID файла GitHub.');
    return `${apiRoot}/releases/assets/${id}`;
  };
  return {
    json,
    gh,
    releases: () => pages(`${apiRoot}/releases?per_page=100`),
    channelAssets: id => pages(`${apiRoot}/releases/${id}/assets?per_page=100`),
    readAsset: id => gh(['api', '-H', 'Accept: application/octet-stream', assetRoute(id)]),
    uploadChannelAsset: file => gh(['release', 'upload', channelTag, file, '--repo', repo]),
    deleteAsset: id => gh(['api', '-X', 'DELETE', assetRoute(id)]),
    renameAsset: (id, name) => gh(['api', '-X', 'PATCH', assetRoute(id), '-f', `name=${name}`]),
    waitForManifest: milliseconds => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, milliseconds),
    publicManifest: () => call('curl', ['--fail', '--silent', '--show-error', '--location',
      '--max-time', '15', '--max-filesize', '1048576', '-H', 'Cache-Control: no-cache', updateUrl]),
  };
}

function requireMain(github, sha) {
  if (process.env.GITHUB_REPOSITORY !== repo || process.env.GITHUB_REF !== 'refs/heads/main' ||
      !commitPattern.test(sha ?? '') || github.json(`${apiRoot}/git/ref/heads/main`).object?.sha !== sha) {
    throw Error('Публикация разрешена только для проверяемого текущего коммита main.');
  }
}

function tagCommit(github, tag) {
  const refs = github.json(`${apiRoot}/git/matching-refs/tags/${tag}`);
  const exact = refs.find(ref => ref.ref === `refs/tags/${tag}`);
  if (!exact) return null;
  let object = exact.object;
  for (let depth = 0; depth < 8 && commitPattern.test(object?.sha ?? ''); depth++) {
    if (object.type === 'commit') return object.sha;
    if (object.type !== 'tag') break;
    object = github.json(`${apiRoot}/git/tags/${object.sha}`).object;
  }
  throw Error(`Не удалось разыменовать тег ${tag} до коммита.`);
}

function requireRelease(github, tag, sha, operation) {
  const release = github.releases().find(item => item.tag_name === tag);
  const tagged = tagCommit(github, tag);
  if (operation === 'resume-publish') {
    if (tagged !== sha || !release || release.draft) {
      throw Error(`Для продолжения нужен опубликованный Release и фактический тег ${tag} на одобренном SHA.`);
    }
  } else if (tagged || release) {
    throw Error(`Версия или тег ${tag} уже существуют. Продолжите публикацию с проверенного запуска.`);
  }
  return release;
}

function configVersion() {
  const config = JSON.parse(fs.readFileSync(path.join(__dirname, 'src-tauri/tauri.conf.json'), 'utf8'));
  if (!versionPattern.test(config.version ?? '') || config.version !== process.env.EXPECTED_VERSION ||
      config.plugins?.updater?.endpoints?.[0] !== updateUrl) throw Error('Версия или URL канала не соответствуют запросу.');
  return config.version;
}

function preflight(operation) {
  if (!['publish', 'sign-only', 'resume-publish'].includes(operation)) throw Error('Неизвестный режим выпуска.');
  const version = configVersion();
  const github = githubClient();
  const sha = process.env.GITHUB_SHA;
  requireMain(github, sha);
  requireRelease(github, `tauri-v${version}`, sha, operation);
}

function parseManifest(bytes) {
  const manifest = JSON.parse(bytes.toString('utf8'));
  const artifact = manifest.platforms?.['windows-x86_64'];
  if (!versionPattern.test(manifest.version ?? '') || !artifact?.signature || typeof artifact.signature !== 'string' ||
      artifact.url !== `https://github.com/${repo}/releases/download/tauri-v${manifest.version}/${installer}`) {
    throw Error('Манифест не соответствует версионированному установщику.');
  }
  return {version: manifest.version, artifact, bytes};
}

function verifyBundle(folder, version, publicKey = process.env.ANALIZ_UPDATER_PUBLIC_KEY) {
  const manifest = parseManifest(fs.readFileSync(path.join(folder, manifestName)));
  const signature = fs.readFileSync(path.join(folder, signatureName), 'utf8').trim();
  if (!publicKey || manifest.version !== version || manifest.artifact.signature !== signature) {
    throw Error('Манифест, версия или SIG не соответствуют подписанному комплекту.');
  }
  verifyInstaller(path.join(folder, installer), publicKey, signature);
  return manifest;
}

function verifyInstaller(filename, publicKey, signature) {
  const unpack = text => text.startsWith('untrusted comment:') ? text : Buffer.from(text, 'base64').toString('utf8');
  const rawKey = Buffer.from(publicKey.trim(), 'base64');
  const key = rawKey.length === 42 ? rawKey : Buffer.from(unpack(publicKey.trim()).trim().split(/\r?\n/)[1] ?? '', 'base64');
  const lines = unpack(signature).trimEnd().split(/\r?\n/);
  const sig = Buffer.from(lines[1] ?? '', 'base64');
  const global = Buffer.from(lines[3] ?? '', 'base64');
  const algorithm = sig.subarray(0, 2).toString();
  const commentPrefix = 'trusted comment: ';
  if (key.length !== 42 || key.subarray(0, 2).toString() !== 'Ed' || sig.length !== 74 || global.length !== 64 ||
      !['ED', 'Ed'].includes(algorithm) || !key.subarray(2, 10).equals(sig.subarray(2, 10)) ||
      !lines[0]?.startsWith('untrusted comment:') || !lines[2]?.startsWith(commentPrefix)) {
    throw Error('Некорректный формат подписи установщика.');
  }
  const bytes = fs.readFileSync(filename);
  const payload = algorithm === 'ED' ? crypto.createHash('blake2b512').update(bytes).digest() : bytes;
  const der = Buffer.concat([Buffer.from('302a300506032b6570032100', 'hex'), key.subarray(10)]);
  const publicDer = crypto.createPublicKey({key: der, format: 'der', type: 'spki'});
  const detached = sig.subarray(10);
  const trusted = Buffer.concat([detached, Buffer.from(lines[2].slice(commentPrefix.length))]);
  if (!bytes.length || !crypto.verify(null, payload, publicDer, detached) || !crypto.verify(null, trusted, publicDer, global)) {
    throw Error('Подпись не подтверждает байты установщика или доверенный комментарий.');
  }
}

function retainedBundle(github, runId, sha, scratch, tag) {
  if (!/^[1-9]\d*$/.test(runId ?? '') || !Number.isSafeInteger(Number(runId))) {
    throw Error('Укажите ID проверенного запуска подписанной сборки.');
  }
  const workflow = github.json(`${apiRoot}/actions/workflows/tauri-signed-release.yml`);
  const runPath = `${apiRoot}/actions/runs/${runId}`;
  const run = github.json(runPath);
  if (run.workflow_id !== workflow.id || run.head_repository?.full_name !== repo || run.head_branch !== 'main' ||
      run.head_sha !== sha || run.event !== 'workflow_dispatch' || run.status !== 'completed' ||
      !['success', 'failure', 'cancelled'].includes(run.conclusion) || !Number.isSafeInteger(run.run_attempt)) {
    throw Error('Запуск не подтверждает подписанный комплект точного коммита main.');
  }
  const jobs = github.json(`${runPath}/attempts/${run.run_attempt}/jobs?per_page=100`).jobs;
  const signing = jobs.find(job => job.name === 'build-and-publish' && job.head_sha === sha);
  const steps = signing?.steps ?? [];
  const retained = steps.find(step => step.name === 'Retain signed artifacts' && step.conclusion === 'success');
  if (!retained || !['Sign release with the existing key', 'Verify the signed installer and update manifest',
    'Install and launch the signed Windows installer'].every(name => steps.some(step => step.name === name && step.conclusion === 'success'))) {
    throw Error('В выбранном запуске нет пройденной проверки подписи и установленного запуска.');
  }
  const archives = github.json(`${runPath}/artifacts?name=${signedArchive}`).artifacts;
  const archive = archives[0];
  const source = archive?.workflow_run;
  if (archives.length !== 1 || archive.name !== signedArchive || archive.expired !== false ||
      source?.id !== Number(runId) || source.head_sha !== sha || source.head_branch !== 'main' ||
      !Number.isSafeInteger(run.head_repository.id) || source.head_repository_id !== run.head_repository.id ||
      !(Date.parse(archive.created_at) >= Date.parse(retained.started_at) &&
        Date.parse(archive.created_at) <= Date.parse(retained.completed_at))) {
    throw Error('Проверенный архив выбранной попытки отсутствует или истёк.');
  }
  const destination = path.join(scratch, 'retained');
  github.gh(['run', 'download', runId, '--name', signedArchive, '--dir', destination, '--repo', repo]);
  return path.join(destination, 'release', tag);
}

function downloadPublishedFiles(github, tag, scratch) {
  const remote = fs.mkdtempSync(path.join(scratch, 'public-'));
  github.gh(['release', 'download', tag, '--repo', repo, '--pattern', installer, '--pattern', signatureName, '--dir', remote]);
  return remote;
}

function verifyPublishedFiles(github, tag, folder, scratch) {
  const remote = downloadPublishedFiles(github, tag, scratch);
  for (const name of [installer, signatureName]) {
    if (!fs.readFileSync(path.join(remote, name)).equals(fs.readFileSync(path.join(folder, name)))) {
      throw Error(`Опубликованные байты ${name} не совпадают с проверенным комплектом.`);
    }
  }
}

const recoveryListError = 'Не удалось подтвердить полный список выпусков GitHub. Восстановление остановлено.';

function recoveryReleases(github) {
  try {
    const releases = github.releases();
    const tags = new Set();
    for (const release of releases) {
      if (!Number.isSafeInteger(release?.id) || release.id < 1 ||
          typeof release.tag_name !== 'string' || !release.tag_name ||
          typeof release.draft !== 'boolean' || tags.has(release.tag_name)) {
        throw Error('GitHub вернул неполные или повторяющиеся сведения о выпусках.');
      }
      tags.add(release.tag_name);
    }
    return releases;
  } catch (cause) {
    throw Error(recoveryListError, {cause});
  }
}

function newerWindowsRelease(releases, version) {
  const release = releases.find(({tag_name: tag, draft}) => {
    const publishedVersion = tag.slice('tauri-v'.length);
    return !draft && tag.startsWith('tauri-v') && versionPattern.test(publishedVersion)
      && compareVersions(publishedVersion, version) > 0;
  });
  return release?.tag_name.slice('tauri-v'.length);
}

function restorePreviousManifest(hash = process.env.RECOVERY_CANDIDATE_SHA256) {
  const github = githubClient();
  const sha = process.env.GITHUB_SHA;
  const confirmMain = () => requireMain(github, sha);
  confirmMain();
  const releases = recoveryReleases(github);
  const channel = releases.find(item => item.tag_name === channelTag);
  if (!channel) throw Error('Канал обновлений не найден. Восстановление остановлено.');
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'analiz-release-restore-'));
  try {
    const version = restoreChannel(github, channel, hash, parseManifest, (previous, candidateVersion) => {
      const tag = `tauri-v${previous.version}`;
      const release = releases.find(item => item.tag_name === tag);
      const commit = tagCommit(github, tag);
      if (!release || release.draft || !commit) throw Error('Предыдущий подписанный Release или его тег недоступен.');
      const folder = downloadPublishedFiles(github, tag, scratch);
      fs.writeFileSync(path.join(folder, manifestName), previous.bytes);
      verifyBundle(folder, previous.version);
      if (tagCommit(github, tag) !== commit) throw Error('Тег предыдущего выпуска изменился во время проверки.');

      const currentReleases = recoveryReleases(github);
      if (![channel, release].every(known => currentReleases.some(item =>
        item.id === known.id && item.tag_name === known.tag_name && !item.draft))) {
        throw Error(recoveryListError);
      }
      const newerVersion = newerWindowsRelease(currentReleases, candidateVersion);
      if (newerVersion) {
        throw Error(`Опубликован более новый Windows-выпуск ${newerVersion}. Восстановление по старой попытке остановлено.`);
      }
    }, confirmMain);
    console.log(`Канонический манифест восстановлен для предыдущей версии ${version}.`);
  } finally {
    fs.rmSync(scratch, {recursive: true, force: true});
  }
}

function publish(operation = 'publish', runId = process.env.SIGNED_RUN_ID) {
  if (!['publish', 'resume-publish'].includes(operation)) throw Error('Этот режим не публикует обновления.');
  const version = configVersion();
  const notes = releaseNotesFile(version);
  const tag = `tauri-v${version}`;
  const sha = process.env.GITHUB_SHA;
  const github = githubClient();
  requireMain(github, sha);
  requireRelease(github, tag, sha, operation);
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'analiz-release-check-'));
  try {
    const folder = operation === 'resume-publish' || runId ? retainedBundle(github, runId, sha, scratch, tag)
      : path.join(__dirname, 'release', tag);
    const manifest = verifyBundle(folder, version);
    requireMain(github, sha);
    if (operation === 'publish') {
      github.gh(['release', 'create', tag, path.join(folder, installer), path.join(folder, signatureName),
        '--repo', repo, '--target', sha, '--title', `Tauri ${version}`, '--notes-file', notes, '--prerelease', '--latest=false']);
    }
    requireRelease(github, tag, sha, 'resume-publish');
    verifyPublishedFiles(github, tag, folder, scratch);
    let channel = github.releases().find(item => item.tag_name === channelTag);
    const channelNotes = 'Signed update manifest for Tauri Windows builds.\n\n' +
      `Initial verified manifest SHA-256: ${sha256(manifest.bytes)}.`;
    if (!channel && operation === 'publish') {
      const newerVersion = newerWindowsRelease(recoveryReleases(github), version);
      if (newerVersion) throw Error(`Опубликован более новый Windows-выпуск ${newerVersion}. Создание канала остановлено.`);
      requireMain(github, sha);
      github.gh(['release', 'create', channelTag, '--repo', repo, '--target', sha,
        '--title', 'Tauri update channel', '--notes', channelNotes, '--prerelease', '--latest=false']);
      channel = github.releases().find(item => item.tag_name === channelTag);
    }
    if (!channel) throw Error('Канал обновлений не найден. Продвижение остановлено.');
    const verifyBootstrap = () => {
      const releases = recoveryReleases(github);
      const knownChannel = releases.find(item => item.tag_name === channelTag);
      if (knownChannel?.id !== channel.id || knownChannel.draft || knownChannel.immutable ||
          knownChannel.body?.trim() !== channelNotes || tagCommit(github, channelTag) !== sha) return false;
      const newerVersion = newerWindowsRelease(releases, version);
      if (newerVersion) throw Error(`Опубликован более новый Windows-выпуск ${newerVersion}. Продолжение остановлено.`);
      return true;
    };
    const advanced = advanceChannel(github, channel, manifest, parseManifest, () => {
      requireMain(github, sha);
      requireRelease(github, tag, sha, 'resume-publish');
    }, scratch, verifyBootstrap);
    console.log(advanced ? `Канал обновлений подтверждён для ${tag}.` : `Канал уже подтверждён для ${tag}.`);
  } finally {
    fs.rmSync(scratch, {recursive: true, force: true});
  }
}

if (require.main === module) {
  try {
    const operation = process.argv[2];
    if (operation === 'restore-channel') restorePreviousManifest();
    else publish(operation);
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}

module.exports = {preflight, publish, releaseNotesFile, restorePreviousManifest, verifyBundle, verifyInstaller};
