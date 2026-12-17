'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');

test('server rendering distinguishes missing, zero, partial and negative observations', t => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'analiz-chart-'));
  t.after(() => fs.rmSync(temp, {recursive: true, force: true}));
  const outfile = path.join(temp, 'render.cjs');
  require('esbuild').buildSync({
    stdin: {resolveDir: path.resolve(__dirname, '..'), loader: 'tsx', contents: [
      "import {renderToStaticMarkup} from 'react-dom/server';",
      "import {DivisionChart} from './workspace/division-chart';",
      'module.exports = props => renderToStaticMarkup(<DivisionChart {...props}/>);',
    ].join('\n')},
    bundle: true, platform: 'node', jsx: 'automatic', outfile,
  });
  const render = require(outfile);
  const before = [{org: 'А', complete: false, total: {amount: -20}}];
  const organizations = [{org: 'А', complete: true, observed: {amount: 0}},
    {org: 'Б', complete: false, observed: null}];
  const props = {organizations, result: {organization_ranges: {before}}, metric: 'amount',
    period: 'Сейчас', baseline: 'Ранее', format: String};
  const html = render(props);
  assert.match(html, /Ранее — -20 · частично\. Сейчас — 0/);
  assert.match(html, /Нет данных/);
  assert.match(html, /<span>—<\/span>/);
  assert.match(html, /<span>0<\/span>/);
  assert.match(html, /data-partial="true" data-down="true"/);
  assert.doesNotMatch(html, /NaN|Infinity/);
  assert.match(render({...props, organizations: organizations.slice(1)}), /нет данных по выбранному/);
  assert.equal(render({...props, organizations: []}), '');
});
