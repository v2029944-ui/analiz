'use strict';
const fs = require('node:fs');
const path = require('node:path');
const {isDeepStrictEqual} = require('node:util');

const resolve = name => path.resolve(__dirname, '..', name);
const read = name => fs.readFileSync(resolve(name), 'utf8');

function updateJson(name, source, version) {
  const expected = JSON.parse(source);
  const entries = [expected];
  if (name === 'package-lock.json') entries.push(expected.packages['']);
  for (const entry of entries) {
    if (typeof entry?.version !== 'string') throw Error('Отсутствует версия в ' + name);
    entry.version = version;
  }
  // Keep formatting, and refuse to touch a dependency if the lockfile layout changes.
  let index = 0;
  const result = source.replace(/("version"\s*:\s*")[^"]*"/g,
    (match, prefix) => index++ < entries.length ? prefix + version + '"' : match);
  if (!isDeepStrictEqual(JSON.parse(result), expected)) throw Error('Неоднозначная версия в ' + name);
  return result;
}

function updateCargo(name, source, version) {
  const header = name.endsWith('.lock') ? '[[package]]' : '[package]';
  const sections = source.split(/(?=^\[)/m);
  const matches = sections.filter(section => section.startsWith(header) &&
    /^name\s*=\s*"analiz-rabot-tauri"\s*$/m.test(section));
  const field = /^(version\s*=\s*")[^"]+"/gm;
  if (matches.length !== 1 || matches[0].match(field)?.length !== 1) {
    throw Error('Не найдена единственная версия analiz-rabot-tauri в ' + name);
  }
  return source.replace(matches[0], () => matches[0].replace(field, (_, prefix) => prefix + version + '"'));
}

function main(args) {
  if (args.length && (args.length !== 1 || args[0] !== '--check')) {
    throw Error('node scripts/sync-version.cjs [--check]');
  }
  const {version} = JSON.parse(read('src-tauri/tauri.conf.json'));
  if (typeof version !== 'string' || !/^\d+\.\d+\.\d+(?:-[\da-zA-Z-]+(?:\.[\da-zA-Z-]+)*)?$/.test(version)) {
    throw Error('Некорректная версия в src-tauri/tauri.conf.json');
  }
  const changes = new Map();
  for (const name of ['package.json', 'package-lock.json', 'src-tauri/tauri.preview.conf.json',
    'src-tauri/Cargo.toml', 'src-tauri/Cargo.lock']) {
    const source = read(name);
    const update = name.endsWith('.json') ? updateJson : updateCargo;
    const result = update(name, source, version);
    if (result !== source) changes.set(name, result);
  }
  if (args[0] === '--check' && changes.size) {
    throw Error('Версия отличается от ' + version + ' в ' + [...changes.keys()].join(', '));
  }
  for (const [name, content] of changes) fs.writeFileSync(resolve(name), content);
  console.log('Версия приложения ' + version);
}

try {
  main(process.argv.slice(2));
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
