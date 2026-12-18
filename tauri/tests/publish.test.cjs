'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {githubFixture} = require('./fixtures/publish-github.cjs');
const {signingFixture, installer, repository} = require('./fixtures/publish-signing.cjs');
const {manifestName, channelTag, sha256} = require('../release-channel.cjs');
const {verifyBundle} = require('../publish.cjs');

const sha = 'a'.repeat(40);
const version = '1.13.17';
const tag = `tauri-v${version}`;
const id = '152';
const endpoint = `https://github.com/${repository}/releases/download/${channelTag}/${manifestName}`;
const notes = '# Что изменилось\n- Исправлена обработка повторного ввода Excel.\n- Улучшена проверка резервного копирования.';
const timing = {started_at: '2026-12-06T10:00:00Z', completed_at: '2026-12-06T10:00:10Z'};

function fixture(t, options = {}) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'manifest-release-fixture-'));
  t.after(() => fs.rmSync(root, {recursive: true, force: true}));
  const {publicKey, signedBundle, writeBundle} = signingFixture();
  const bundle = signedBundle(version);
  const remote = githubFixture(sha);
  const channel = remote.addRelease(channelTag);
  const previousVersion = options.previous ?? '1.13.16';
  const previousBundle = signedBundle(previousVersion, 'previous fixture');
  const original = previousBundle.get(manifestName);
  remote.addAsset(channel, manifestName, original);
  const folder = path.join(root, 'release', tag);
  fs.mkdirSync(path.join(root, 'src-tauri'));
  fs.writeFileSync(path.join(root, 'src-tauri', 'tauri.conf.json'), JSON.stringify({
    version, plugins: {updater: {endpoints: [endpoint]}},
  }));
  fs.mkdirSync(path.join(root, 'release-notes'));
  if (!options.missingNotes) fs.writeFileSync(path.join(root, 'release-notes', `${version}.md`), options.notes ?? notes);
  writeBundle(folder, bundle);
  const waits = [];
  const env = {GITHUB_REPOSITORY: repository, GITHUB_REF: 'refs/heads/main', GITHUB_SHA: sha,
    EXPECTED_VERSION: version, ANALIZ_UPDATER_PUBLIC_KEY: publicKey};
  const module = {exports: {}};
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, '../publish.cjs'), 'utf8'), {
    module, __dirname: root, Buffer, process: {env}, console: {log() {}}, Atomics: {wait: (_, __, ___, ms) => waits.push(ms)},
    require(name) {
      if (name === 'node:child_process') return {spawnSync: remote.spawnSync};
      if (name === './release-channel.cjs') return require('../release-channel.cjs');
      return require(name);
    },
  });
  const {publish, preflight, restorePreviousManifest} = module.exports;
  function trustedRun({head = sha, windows = 'success', expired = false} = {}) {
    remote.addAttempt(id, {head_sha: head, head_branch: 'main', head_repository: {id: 56, full_name: repository},
      workflow_id: 42, event: 'workflow_dispatch', status: 'completed', conclusion: 'failure', run_attempt: 1},
    [{name: 'build-and-publish', head_sha: sha, steps: [
      {name: 'Sign release with the existing key', conclusion: 'success'},
      {name: 'Verify the signed installer and update manifest', conclusion: 'success'},
      {name: 'Install and launch the signed Windows installer', conclusion: windows},
      {name: 'Retain signed artifacts', conclusion: 'success', ...timing},
    ]}], new Map([...bundle].map(([leaf, bytes]) => [path.join('release', tag, leaf), bytes])),
    [{name: 'Tauri-signed-Windows', expired, created_at: '2026-12-06T10:00:05Z', workflow_run: {id: Number(id), head_sha: head, head_branch: 'main', head_repository_id: 56}}]);
  }
  function existing() {
    const release = remote.addRelease(tag);
    release.target_commitish = sha;
    remote.addAsset(release, installer, bundle.get(installer));
    remote.addAsset(release, `${installer}.sig`, bundle.get(`${installer}.sig`));
    return release;
  }
  if (options.existing) existing();
  trustedRun(options.run);
  function publishedPrevious() {
    const release = remote.addRelease(`tauri-v${previousVersion}`, 'c'.repeat(40));
    for (const name of [installer, `${installer}.sig`]) remote.addAsset(release, name, previousBundle.get(name));
    return release;
  }
  return {
    ...remote, publish, preflight, trustedRun, channel, original, bundle, folder, env, existing, signedBundle, publishedPrevious, waits,
    restore: (hash = sha256(bundle.get(manifestName))) => restorePreviousManifest(hash),
    resume: () => publish('resume-publish', id),
    downloadCanonical: () => remote.spawnSync('curl', ['--fail', endpoint]),
  };
}

function noVersionWrites(writes) {
  assert.ok(writes.every(([, affected]) => affected !== tag));
}

function assertCanonical(f, expected = f.bundle.get(manifestName)) {
  const response = f.downloadCanonical();
  assert.equal(response.status, 0);
  assert.deepEqual(response.stdout, expected);
}

function promotionFault(f, applied = false) {
  f.faults.push({operation: 'rename', applied, message: 'promotion response lost',
    identify: ({oldName, newName}) => oldName.includes('.pending-') && newName === manifestName});
}

function uploadFault(f, overrides = {}) {
  f.faults.push({operation: 'upload', message: '502 Bad Gateway',
    identify: ({name}) => name.includes('.pending-'), ...overrides});
}

test('another repository cannot publish or change the standalone channel', t => {
  const f = fixture(t);
  assert.equal(f.env.GITHUB_REPOSITORY, 'v2029944-ui/analiz');
  f.env.GITHUB_REPOSITORY = 'v2029944-ui/other-project';
  assert.throws(() => f.preflight('publish'), /main/);
  assert.throws(() => f.publish('publish', id), /main/);
  assert.deepEqual(f.writes, []);
});

test('new release publishes verified versioned files before advancing the channel', t => {
  const f = fixture(t);
  f.publish();
  assertCanonical(f);
  assert.deepEqual([...f.releases.get(tag).assets.keys()], [installer, `${installer}.sig`]);
  assert.deepEqual(f.writes[0], ['create', tag]);
  assert.ok(f.writes[1][2].includes('.pending-'));
  assert.ok(f.writes[2][2].includes('.backup-'));
  const create = f.commands.find(args => args[1] === 'create' && args[2] === tag);
  assert.ok(create.includes('--prerelease') && create.includes('--latest=false'));
  assert.match(create[create.indexOf('--notes-file') + 1], /release-notes[\\/]1\.13\.17\.md$/);
  assert.equal(create.includes('--notes'), false);
  assert.equal(f.commands.some(args => args.includes('--clobber')), false);
});

test('a retained sign-only bundle can publish a new version without rebuilding it', t => {
  const f = fixture(t);
  fs.rmSync(f.folder, {recursive: true});
  f.publish('publish', id);
  assert.deepEqual(f.writes[0], ['create', tag]);
  assertCanonical(f);
});

test('a failed archive download does not expose a signed redirect', t => {
  const f = fixture(t);
  f.faults.push({operation: 'download-run', identify: ({runId}) => runId === id,
    message: 'Get "https://artifacts.example.test/setup.zip?sig=fixture-value&expires=123": Forbidden'});
  assert.throws(() => f.publish('publish', id), error => {
    assert.match(error.message, /setup\.zip": Forbidden/);
    assert.doesNotMatch(error.message, /fixture-value|expires=/);
    return true;
  });
  assertCanonical(f, f.original);
  assert.deepEqual(f.writes, []);
});

test('installer publication failure keeps the canonical manifest', t => {
  const f = fixture(t);
  f.faults.push({operation: 'create', identify: ({tag: name}) => name === tag, message: 'Upload failed'});
  assert.throws(f.publish, /Upload failed/);
  assertCanonical(f, f.original);
  assert.deepEqual(f.writes, []);
});

test('manifest upload failure leaves old bytes and allows verified continuation of that release', t => {
  const f = fixture(t);
  uploadFault(f, {starter: true});
  assert.throws(f.publish, /502 Bad Gateway/);
  assertCanonical(f, f.original);
  const stranded = [...f.channel.assets.values()].find(asset => asset.state === 'starter');
  assert.equal(stranded.size, 0);
  assert.ok(stranded.name.includes('.pending-'));
  const retry = f.writes.length;
  f.resume();
  assertCanonical(f);
  noVersionWrites(f.writes.slice(retry));
  assert.deepEqual(f.writes.filter(([operation]) => operation === 'delete'), [['delete', channelTag, stranded.name]]);
});

test('a failed first manifest upload can resume on the verified initial channel', t => {
  for (const starter of [false, true]) {
    const f = fixture(t);
    f.releases.delete(channelTag);
    f.tags.delete(channelTag);
    uploadFault(f, {starter});
    assert.throws(f.publish, /502 Bad Gateway/);
    assert.match(f.downloadCanonical().stderr, /no downloadable manifest/);
    const writes = f.writes.length;
    f.resume();
    assertCanonical(f);
    noVersionWrites(f.writes.slice(writes));
  }
});

test('a vacant channel with no initial manifest proof still requires a verified backup', t => {
  const f = fixture(t, {existing: true});
  f.channel.assets.delete(manifestName);
  assert.throws(f.resume, /Проверенный резерв этой попытки не найден/);
  assert.deepEqual(f.writes, []);
});

test('an interrupted initial upload cannot promote a version after a newer Windows release', t => {
  const f = fixture(t);
  f.releases.delete(channelTag);
  f.tags.delete(channelTag);
  uploadFault(f);
  assert.throws(f.publish, /502 Bad Gateway/);
  f.addRelease('tauri-v1.13.18');
  const writes = f.writes.slice();
  assert.throws(f.resume, /более новый Windows-выпуск 1\.13\.18/);
  assert.deepEqual(f.writes, writes);
});

test('a first publication cannot reserve the channel after a newer Windows release', t => {
  const f = fixture(t);
  f.releases.delete(channelTag);
  f.tags.delete(channelTag);
  f.addRelease('tauri-v1.13.18');
  assert.throws(f.publish, /более новый Windows-выпуск 1\.13\.18/);
  assert.equal(f.releases.has(channelTag), false);
});

test('backup upload failure leaves the previous canonical asset and its bytes intact', t => {
  const f = fixture(t, {existing: true});
  const prior = f.channel.assets.get(manifestName).id;
  f.faults.push({operation: 'upload', identify: ({name}) => name.includes('.backup-'), message: 'Backup failed'});
  assert.throws(f.resume, /Backup failed/);
  assert.equal(f.channel.assets.get(manifestName).id, prior);
  assertCanonical(f, f.original);
  noVersionWrites(f.writes);
});

test('failure after vacating the canonical name restores the original bytes and allows retry', t => {
  const f = fixture(t, {existing: true});
  promotionFault(f);
  assert.throws(f.resume, /promotion response lost/);
  assertCanonical(f, f.original);
  const backup = [...f.channel.assets.values()].find(asset => asset.name.includes('.backup-'));
  assert.deepEqual(backup.bytes, f.original);
  f.resume();
  assertCanonical(f);
  noVersionWrites(f.writes);
});

test('retry reads already-applied promotion after lost reply and does not replace the manifest again', t => {
  const f = fixture(t, {existing: true});
  promotionFault(f, true);
  f.resume();
  assertCanonical(f);
  const writes = f.writes.slice();
  const initial = f.commands.length;
  f.resume();
  assert.deepEqual(f.writes, writes);
  assert.ok(f.commands.slice(initial).some(args => args.at(-1) === endpoint));
  assertCanonical(f);
});

test('canonical verification waits for propagation without promoting twice', t => {
  const f = fixture(t, {existing: true});
  const expected = f.bundle.get(manifestName);
  for (let i = 0; i < 3; i++) {
    f.faults.push({operation: 'download-public', identify: ({asset}) => asset.bytes.equals(expected),
      message: 'CDN still serves the previous manifest'});
  }
  f.resume();
  assert.deepEqual(f.waits, [1000, 2000, 4000]);
  assertCanonical(f);
  const writes = f.writes.slice();
  f.resume();
  assert.deepEqual(f.writes, writes);
});

test('verified publication tolerates propagation beyond the original retry window', t => {
  const f = fixture(t, {existing: true});
  const expected = f.bundle.get(manifestName);
  for (let i = 0; i < 6; i++) {
    f.faults.push({operation: 'download-public', identify: ({asset}) => asset.bytes.equals(expected),
      message: 'CDN still serves the previous manifest'});
  }
  f.resume();
  assert.deepEqual(f.waits, [1000, 2000, 4000, 8000, 15000, 30000]);
  assertCanonical(f);
  const writes = f.writes.slice();
  f.resume();
  assert.deepEqual(f.writes, writes);
});

test('resuming a published version requires the exact verified manifest bytes', t => {
  const f = fixture(t, {existing: true});
  const expected = f.bundle.get(manifestName);
  const different = Buffer.from(JSON.stringify(JSON.parse(expected), null, 4));
  assert.notDeepEqual(different, expected);
  f.channel.assets.delete(manifestName);
  f.addAsset(f.channel, manifestName, different);

  assert.throws(f.resume, /отличается от проверенного кандидата/);
  assert.deepEqual(f.writes, []);
  assertCanonical(f, different);
});

function interruptBetweenRenames(f) {
  promotionFault(f);
  f.faults.push({operation: 'rename', message: 'interruption during recovery',
    identify: ({oldName, newName}) => oldName.includes('.previous-') && newName === manifestName});
  assert.throws(f.resume, /Продвижение не подтверждено/);
  assert.match(f.downloadCanonical().stderr, /no downloadable manifest/);
}

test('interruption between renames is recoverable from verified durable assets', t => {
  const f = fixture(t, {existing: true});
  interruptBetweenRenames(f);
  const writes = f.writes.length;
  f.resume();
  assertCanonical(f);
  assert.ok(f.writes[writes][2].includes('.previous-'));
  assert.equal(f.writes[writes][3], manifestName);
});

test('advanced main blocks recovery after interruption even with both previous copies', t => {
  const f = fixture(t, {existing: true});
  interruptBetweenRenames(f);
  const inventory = [...f.channel.assets.entries()];
  for (const kind of ['backup', 'previous']) {
    const saved = inventory.find(([name]) => name.includes(`.${kind}-`))[1];
    assert.deepEqual(saved.bytes, f.original);
  }
  const writes = f.writes.slice();
  f.advanceMain('b'.repeat(40));
  assert.throws(() => f.preflight('resume-publish'), /текущего коммита main/);
  assert.throws(f.resume, /текущего коммита main/);
  assert.deepEqual(f.writes, writes);
  assert.deepEqual([...f.channel.assets.entries()], inventory);
  assert.match(f.downloadCanonical().stderr, /no downloadable manifest/);

  f.env.GITHUB_SHA = 'b'.repeat(40);
  assert.throws(() => f.preflight('resume-publish'), /фактический тег/);
  assert.throws(f.resume, /фактический тег/);
  assert.deepEqual(f.writes, writes);
  assert.match(f.downloadCanonical().stderr, /no downloadable manifest/);
});

test('stale attempt leaves an existing or newer canonical asset untouched after interruption', t => {
  for (const previousVersion of ['1.13.16', '1.13.18']) {
    const f = fixture(t, {existing: true});
    interruptBetweenRenames(f);
    const bytes = previousVersion === '1.13.16' ? f.original : f.signedBundle(previousVersion).get(manifestName);
    const canonical = f.addAsset(f.channel, manifestName, bytes);
    const writes = f.writes.slice();
    f.advanceMain('b'.repeat(40));
    assert.throws(f.resume, /текущего коммита main/);
    assert.equal(f.channel.assets.get(manifestName).id, canonical.id);
    assertCanonical(f, bytes);
    assert.deepEqual(f.writes, writes);
  }
});

function prepareRecovery(t) {
  const f = fixture(t, {existing: true});
  interruptBetweenRenames(f);
  f.advanceMain('d'.repeat(40));
  f.env.GITHUB_SHA = 'd'.repeat(40);
  return f;
}

test('current main can restore the verified previous manifest without advancing the old release', t => {
  const f = prepareRecovery(t);
  f.publishedPrevious();
  f.addRelease('tauri-v1.13.18').draft = true;
  const displaced = [...f.channel.assets.keys()].find(name => name.includes('.previous-'));
  const pending = [...f.channel.assets.keys()].find(name => name.includes('.pending-'));
  const writes = f.writes.length;
  assert.throws(() => f.publish('restore-channel'), /не публикует/);
  f.restore();
  assertCanonical(f, f.original);
  assert.deepEqual(f.writes.slice(writes), [['rename', channelTag, displaced, manifestName]]);
  assert.deepEqual(f.channel.assets.get(pending).bytes, f.bundle.get(manifestName));
  assert.throws(f.resume, /фактический тег/);
  assert.throws(f.publish, /уже существуют/);
  assert.throws(f.restore, /Канонический манифест уже существует/);
  assert.deepEqual(f.writes.slice(writes), [['rename', channelTag, displaced, manifestName]]);
});

test('restore refuses an ambiguous pair or a substituted file with plausible metadata', t => {
  const f = prepareRecovery(t);
  f.publishedPrevious();
  const backup = [...f.channel.assets.values()].find(asset => asset.name.includes('.backup-'));
  const extra = backup.name.replace(/-[a-f0-9]{64}\.json$/, `-${'0'.repeat(64)}.json`);
  f.addAsset(f.channel, extra, f.original);
  const writes = f.writes.slice();
  assert.throws(f.restore, /однозначная пара/);
  f.channel.assets.delete(extra);
  f.channel.assets.delete(backup.name);
  f.addAsset(f.channel, backup.name, f.signedBundle('1.13.10').get(manifestName));
  assert.throws(f.restore, /Содержимое служебного манифеста/);
  assert.deepEqual(f.writes, writes);
  assert.match(f.downloadCanonical().stderr, /no downloadable manifest/);
});

test('restore requires the full pending hash and an accessible, valid signed previous installer', t => {
  const f = prepareRecovery(t);
  const writes = f.writes.slice();
  assert.throws(() => f.restore('abcd'), /полный SHA-256/);
  const pending = [...f.channel.assets.values()].find(asset => asset.name.includes('.pending-'));
  f.channel.assets.delete(pending.name);
  f.addAsset(f.channel, pending.name, f.signedBundle('1.13.18').get(manifestName));
  assert.throws(f.restore, /SHA-256 кандидата/);
  f.channel.assets.set(pending.name, pending);
  assert.throws(f.restore, /Предыдущий подписанный Release/);
  const previous = f.publishedPrevious();
  previous.assets.delete(installer);
  assert.throws(f.restore, /asset not found/);
  f.addAsset(previous, installer, Buffer.from('different executable'));
  assert.throws(f.restore, /Подпись не подтверждает байты/);
  assert.deepEqual(f.writes, writes);
  assert.match(f.downloadCanonical().stderr, /no downloadable manifest/);
});

test('restore stops if an existing or newer canonical asset is present or appears during verification', t => {
  const f = prepareRecovery(t);
  const previous = f.publishedPrevious();
  const writes = f.writes.slice();
  const existing = f.addAsset(f.channel, manifestName, f.original);
  assert.throws(f.restore, /Канонический манифест уже существует/);
  assert.equal(f.channel.assets.get(manifestName).id, existing.id);
  assertCanonical(f, f.original);
  f.channel.assets.delete(manifestName);

  const newer = f.signedBundle('1.13.18').get(manifestName);
  let canonical;
  f.faults.push({operation: 'download-release', identify({tag: name}) {
    if (name === previous.tag_name) canonical = f.addAsset(f.channel, manifestName, newer);
    return false;
  }});
  assert.throws(f.restore, /Канонический манифест уже существует/);
  assert.equal(f.channel.assets.get(manifestName).id, canonical.id);
  assertCanonical(f, newer);
  assert.deepEqual(f.writes, writes);
});

test('restore refuses a stale interrupted attempt after a newer release was promoted', t => {
  const f = prepareRecovery(t);
  f.publishedPrevious();
  const attemptHash = sha256(f.bundle.get(manifestName));
  const interrupted = [...f.channel.assets].filter(([name]) => name.includes(attemptHash));
  assert.equal(interrupted.length, 3);

  // Stage a recovered canonical file while preserving the interrupted attempt.
  f.addAsset(f.channel, manifestName, f.original);
  const newerVersion = '1.13.18';
  const newerBundle = f.signedBundle(newerVersion);
  const root = path.dirname(path.dirname(f.folder));
  const configFile = path.join(root, 'src-tauri', 'tauri.conf.json');
  const config = JSON.parse(fs.readFileSync(configFile));
  fs.writeFileSync(configFile, JSON.stringify({...config, version: newerVersion}));
  fs.writeFileSync(path.join(root, 'release-notes', `${newerVersion}.md`), notes);
  const folder = path.join(root, 'release', `tauri-v${newerVersion}`);
  fs.mkdirSync(folder);
  for (const [name, bytes] of newerBundle) fs.writeFileSync(path.join(folder, name), bytes);
  f.env.EXPECTED_VERSION = newerVersion;

  // The blocking published prerelease is on the next page.
  for (let i = f.releases.size; i < 100; i++) f.addRelease(`archive-${i}`);
  f.publish('publish');
  assert.equal(f.releases.get(`tauri-v${newerVersion}`).prerelease, true);
  assertCanonical(f, newerBundle.get(manifestName));
  for (const [name, asset] of interrupted) assert.equal(f.channel.assets.get(name)?.id, asset.id);
  f.channel.assets.delete(manifestName);
  const inventory = [...f.channel.assets];
  const writes = f.writes.slice();

  assert.throws(f.restore, /более новый Windows-выпуск 1\.13\.18/);
  assert.deepEqual(f.writes, writes);
  assert.deepEqual([...f.channel.assets], inventory);
  assert.match(f.downloadCanonical().stderr, /no downloadable manifest/);
});

test('restore refuses to write if it cannot confirm the release list after signature verification', t => {
  const f = prepareRecovery(t);
  const previous = f.publishedPrevious();
  f.faults.push({operation: 'download-release', identify({tag: name}) {
    if (name === previous.tag_name) {
      f.faults.push({operation: 'list-releases', message: 'release pagination failed', identify: () => true});
    }
    return false;
  }});
  const inventory = [...f.channel.assets];
  const writes = f.writes.slice();

  assert.throws(f.restore, /Не удалось подтвердить полный список выпусков GitHub/);
  assert.deepEqual(f.writes, writes);
  assert.deepEqual([...f.channel.assets], inventory);
  assert.match(f.downloadCanonical().stderr, /no downloadable manifest/);
});

test('restore refuses incomplete release metadata even when the API request succeeds', t => {
  const f = prepareRecovery(t);
  f.publishedPrevious();
  const unknown = f.addRelease('tauri-v1.13.18');
  delete unknown.draft;
  const writes = f.writes.slice();

  assert.throws(f.restore, /Не удалось подтвердить полный список выпусков GitHub/);
  assert.deepEqual(f.writes, writes);
  assert.match(f.downloadCanonical().stderr, /no downloadable manifest/);
});

test('a previous backup from a completed promotion cannot restore an older manifest', t => {
  const f = fixture(t, {existing: true});
  f.publishedPrevious();
  f.resume();
  assertCanonical(f);
  f.channel.assets.delete(manifestName);
  const writes = f.writes.slice();
  assert.throws(f.restore, /Файл манифеста отсутствует/);
  assert.deepEqual(f.writes, writes);
  assert.match(f.downloadCanonical().stderr, /no downloadable manifest/);
});

test('refuses a downgrade and refuses to reuse a version with a different signature', t => {
  const higher = fixture(t, {existing: true, previous: '1.13.18'});
  assert.throws(higher.resume, /более новую версию/);
  assertCanonical(higher, higher.original);
  assert.deepEqual(higher.writes, []);
  const same = fixture(t, {existing: true, previous: version});
  assert.throws(same.resume, /другой подписью/);
  assertCanonical(same, same.original);
  assert.deepEqual(same.writes, []);
});

test('existing Release metadata is insufficient if the actual lightweight or annotated tag points elsewhere', t => {
  const f = fixture(t, {existing: true});
  f.tags.set(tag, {type: 'commit', sha: 'b'.repeat(40)});
  assert.throws(f.resume, /фактический тег/);
  const annotation = 'c'.repeat(40);
  f.tags.set(tag, {type: 'tag', sha: annotation});
  f.annotatedTags.set(annotation, {type: 'commit', sha: 'b'.repeat(40)});
  assert.throws(f.resume, /фактический тег/);
  assertCanonical(f, f.original);
  assert.deepEqual(f.writes, []);
  f.annotatedTags.set(annotation, {type: 'commit', sha});
  f.resume();
  assertCanonical(f);
});

test('continuation checks the published installer and SIG bytes independently', t => {
  const f = fixture(t, {existing: true});
  const assets = f.releases.get(tag).assets;
  assets.get(installer).bytes = Buffer.from('other executable');
  assert.throws(f.resume, /Опубликованные байты/);
  assets.get(installer).bytes = f.bundle.get(installer);
  assets.get(`${installer}.sig`).bytes = Buffer.from('other signature');
  assert.throws(f.resume, /Опубликованные байты.*\.sig/);
  assertCanonical(f, f.original);
  assert.deepEqual(f.writes, []);
});

test('rejects damaged local installer or SIG before publishing the version', t => {
  const f = fixture(t);
  fs.appendFileSync(path.join(f.folder, installer), 'damaged');
  assert.throws(f.publish, /Подпись не подтверждает/);
  fs.writeFileSync(path.join(f.folder, installer), f.bundle.get(installer));
  fs.appendFileSync(path.join(f.folder, `${installer}.sig`), 'invalid');
  assert.throws(f.publish, /SIG/);
  assert.deepEqual(f.writes, []);
});

test('changing the trusted comment invalidates a SIG even if the manifest repeats it', t => {
  const f = fixture(t);
  const signature = f.bundle.get(`${installer}.sig`).toString();
  const text = Buffer.from(signature, 'base64').toString('utf8');
  const tampered = Buffer.from(text.replace('timestamp:0', 'timestamp:1')).toString('base64');
  const manifest = JSON.parse(f.bundle.get(manifestName));
  manifest.platforms['windows-x86_64'].signature = tampered;
  fs.writeFileSync(path.join(f.folder, `${installer}.sig`), tampered);
  fs.writeFileSync(path.join(f.folder, manifestName), JSON.stringify(manifest));
  assert.throws(() => verifyBundle(f.folder, version, f.env.ANALIZ_UPDATER_PUBLIC_KEY), /доверенный комментарий/);
});

test('missing Release with an orphaned version tag stops both operations', t => {
  const f = fixture(t);
  f.tags.set(tag, {type: 'commit', sha});
  assert.throws(f.publish, /уже существуют/);
  assert.throws(f.resume, /опубликованный Release/);
  assertCanonical(f, f.original);
  assert.deepEqual(f.writes, []);
});

test('continuation requires a verified archive from the approved attempt and current main', t => {
  const f = fixture(t, {existing: true});
  f.trustedRun({head: 'b'.repeat(40)});
  assert.throws(f.resume, /точного коммита main/);
  f.trustedRun({windows: 'failure'});
  assert.throws(f.resume, /установленного запуска/);
  f.trustedRun({expired: true});
  assert.throws(f.resume, /отсутствует или истёк/);
  f.env.GITHUB_SHA = 'c'.repeat(40);
  assert.throws(f.resume, /текущего коммита main/);
  assert.deepEqual(f.writes, []);
  assertCanonical(f, f.original);
});

test('normal and sign-only modes refuse an existing version and sign-only cannot publish', t => {
  const f = fixture(t);
  f.preflight('sign-only');
  assert.throws(() => f.publish('sign-only'), /не публикует/);
  f.existing();
  assert.throws(() => f.preflight('sign-only'), /уже существуют/);
  assert.throws(f.publish, /уже существуют/);
  assertCanonical(f, f.original);
  assert.deepEqual(f.writes, []);
});

test('release publication refuses missing or placeholder notes before GitHub operations', t => {
  const missing = fixture(t, {missingNotes: true});
  assert.throws(missing.publish, /необходим tauri\/release-notes/);
  assert.deepEqual(missing.commands, []);
  const placeholder = fixture(t, {notes: '# TODO\n- заполнить'});
  assert.throws(placeholder.publish, /Release notes должны/);
  assert.deepEqual(placeholder.commands, []);
});
