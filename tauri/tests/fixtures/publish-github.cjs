'use strict';

const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const {repository} = require('./publish-signing.cjs');

function githubFixture(head) {
  let main = head;
  const apiRoot = `repos/${repository}`;
  const commands = [];
  const releases = new Map();
  const tags = new Map();
  const annotatedTags = new Map();
  const attempts = new Map();
  const faults = [];
  const writes = [];
  let nextId = 100;

  function addRelease(tag, sha = head) {
    if (releases.has(tag)) throw Error('release already exists');
    const release = {id: nextId++, tag_name: tag, draft: false, immutable: false, assets: new Map()};
    releases.set(tag, release);
    tags.set(tag, {type: 'commit', sha});
    return release;
  }

  function addAsset(release, name, bytes) {
    if (release.assets.has(name)) throw Error('name already in use');
    const asset = {id: nextId++, name, bytes, state: 'uploaded', size: bytes.length,
      browser_download_url: `https://github.com/${repository}/releases/download/${release.tag_name}/${name}`,
      digest: `sha256:${crypto.createHash('sha256').update(bytes).digest('hex')}`};
    release.assets.set(name, asset);
    return asset;
  }

  function addAttempt(id, run, jobs, bundle, artifacts) {
    attempts.set(String(id), {run, jobs, bundle, artifacts});
  }

  function perform(operation, identify, action) {
    const match = faults.findIndex(fault => fault.operation === operation && fault.identify(identify));
    const fault = match === -1 ? null : faults.splice(match, 1)[0];
    if (fault && !fault.applied) {
      if (fault.starter) {
        const release = releases.get(identify.tag);
        const asset = addAsset(release, identify.name, Buffer.alloc(0));
        asset.state = 'starter';
        asset.digest = null;
      }
      throw Error(fault.message);
    }
    const result = action();
    if (fault) throw Error(fault.message);
    return result;
  }

  const metadata = ({bytes, ...asset}) => asset;
  const serializeRelease = release => ({...release, assets: [...release.assets.values()].map(metadata)});
  function output(body = '') {
    return {status: 0, stdout: Buffer.isBuffer(body) ? body : typeof body === 'string' ? body : JSON.stringify(body), stderr: ''};
  }

  function api(args) {
    const route = args.find(arg => arg.startsWith(apiRoot));
    const endpoint = route.slice(apiRoot.length);
    if (endpoint === '/git/ref/heads/main') return output({object: {sha: main}});
    const matchTag = /^\/git\/matching-refs\/tags\/([^?]+)$/.exec(endpoint);
    if (matchTag) return output([...tags].filter(([tag]) => tag.startsWith(matchTag[1]))
      .map(([tag, object]) => ({ref: `refs/tags/${tag}`, object})));
    if (endpoint.startsWith('/git/tags/')) return output({object: annotatedTags.get(endpoint.split('/').pop())});
    if (endpoint === '/releases?per_page=100') return perform('list-releases', {}, () => {
      if (!args.includes('--paginate') || !args.includes('--slurp')) throw Error('expected all release pages');
      const records = [...releases.values()].map(serializeRelease);
      const pages = [];
      for (let start = 0; start < records.length; start += 100) pages.push(records.slice(start, start + 100));
      return output(pages.length ? pages : [[]]);
    });
    const list = /^\/releases\/(\d+)\/assets\?/.exec(endpoint);
    if (list) {
      const release = [...releases.values()].find(item => item.id === Number(list[1]));
      return output([[...release.assets.values()].map(metadata)]);
    }
    const assetRoute = /^\/releases\/assets\/(\d+)$/.exec(endpoint);
    if (assetRoute) {
      const id = Number(assetRoute[1]);
      const release = [...releases.values()].find(item => [...item.assets.values()].some(asset => asset.id === id));
      if (!release) throw Error('asset not found');
      const asset = [...release.assets.values()].find(item => item.id === id);
      if (args.includes('DELETE')) {
        release.assets.delete(asset.name);
        writes.push(['delete', release.tag_name, asset.name]);
        return output();
      }
      if (!args.includes('PATCH')) return output(asset.bytes);
      const newName = args.find(arg => arg.startsWith('name=')).slice(5);
      return perform('rename', {oldName: asset.name, newName}, () => {
        if (release.assets.has(newName)) throw Error('name already in use');
        writes.push(['rename', release.tag_name, asset.name, newName]);
        release.assets.delete(asset.name);
        asset.name = newName;
        asset.browser_download_url = `https://github.com/${repository}/releases/download/${release.tag_name}/${newName}`;
        release.assets.set(asset.name, asset);
        return output(metadata(asset));
      });
    }
    if (endpoint === '/actions/workflows/tauri-signed-release.yml') return output({id: 42});
    const attempt = /^\/actions\/runs\/(\d+)(.*)$/.exec(endpoint);
    if (attempt) {
      const {run, jobs, artifacts} = attempts.get(attempt[1]);
      if (attempt[2].includes('/jobs')) return output({jobs});
      if (attempt[2].includes('/artifacts')) return output({artifacts});
      return output(run);
    }
    throw Error(`unexpected API route ${endpoint}`);
  }

  function spawnSync(bin, args) {
    commands.push(args);
    try {
      if (bin === 'curl') {
        const expected = `https://github.com/${repository}/releases/download/tauri-updates/tauri-latest.json`;
        if (args.at(-1) !== expected) throw Error('unexpected updater endpoint');
        const asset = releases.get('tauri-updates')?.assets.get('tauri-latest.json');
        if (!asset) throw Error('no downloadable manifest');
        return perform('download-public', {asset}, () => output(asset.bytes));
      }
      if (bin !== 'gh') throw Error('fixture never executes an external program');
      if (args[0] === 'api') return api(args);
      if (args[0] === 'run' && args[1] === 'download') {
        return perform('download-run', {runId: args[2]}, () => {
          const {bundle} = attempts.get(args[2]);
          const destination = args[args.indexOf('--dir') + 1];
          for (const [leaf, bytes] of bundle) {
            const file = path.join(destination, leaf);
            fs.mkdirSync(path.dirname(file), {recursive: true});
            fs.writeFileSync(file, bytes);
          }
          return output();
        });
      }
      const [topic, operation, tag] = args;
      if (topic !== 'release') throw Error('unexpected command');
      if (operation === 'create') return perform('create', {tag}, () => {
        const release = addRelease(tag, args[args.indexOf('--target') + 1]);
        release.prerelease = args.includes('--prerelease');
        release.body = args.includes('--notes') ? args[args.indexOf('--notes') + 1] : '';
        writes.push(['create', tag]);
        for (const file of args.slice(3, args.indexOf('--repo'))) {
          addAsset(release, path.basename(file), fs.readFileSync(file));
        }
        return output();
      });
      const release = releases.get(tag);
      if (operation === 'upload') {
        const file = args[3];
        const name = path.basename(file);
        return perform('upload', {tag, name}, () => {
          writes.push(['upload', tag, name]);
          addAsset(release, name, fs.readFileSync(file));
          return output();
        });
      }
      if (operation === 'download') {
        return perform('download-release', {tag}, () => {
          const destination = args[args.indexOf('--dir') + 1];
          for (let i = 0; i < args.length; i++) if (args[i] === '--pattern') {
            const asset = release.assets.get(args[i + 1]);
            if (!asset) throw Error('asset not found');
            fs.writeFileSync(path.join(destination, asset.name), asset.bytes);
          }
          return output();
        });
      }
      throw Error(`unexpected command ${operation}`);
    } catch (error) {
      return {status: 1, stdout: '', stderr: error.message};
    }
  }

  return {addAsset, addRelease, addAttempt, advanceMain: sha => { main = sha; },
    faults, tags, annotatedTags, releases, commands, writes, spawnSync};
}

module.exports = {githubFixture};
