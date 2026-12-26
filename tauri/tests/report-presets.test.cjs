'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');
const fs = require('node:fs');
const path = require('node:path');

function profile() {
  const values = new Map();
  const localStorage = {
    getItem(key) { return values.get(key) ?? null; },
    setItem(key, value) { values.set(key, value); }
  };
  let previous = Promise.resolve();
  const navigator = {locks:{request(name, callback) {
    const job = previous.then(callback);
    previous = job.catch(() => {});
    return job;
  }}};
  const window = {localStorage, navigator};
  for (const file of ['reference-calendar.js','report-presets.js']) {
    vm.runInNewContext(fs.readFileSync(path.resolve(__dirname,'..',file),'utf8'),
      {window, navigator, crypto, structuredClone, document:{}, console});
  }
  return {values, localStorage, model:window.reportPresets};
}
const first = 'a'.repeat(64), second = 'b'.repeat(64);
const copy = (item, name) => ({...structuredClone(item),id:crypto.randomUUID(),rev:1,name});

test('report presets adopt legacy order once and isolate databases and profiles', async () => {
  const {model, values} = profile();
  values.set('analiz.summary.order','chart');
  const session = await model.open('not-a-stable-scope');
  assert.equal(session.durable,false);
  assert.equal(values.size,1);
  const a = await model.open(first);
  assert.equal(a.durable,true);
  assert.equal(a.items[0].blocks[0].id,'chart');
  assert.equal((await model.open(second)).items[0].blocks[0].id,'table');
  values.set('analiz.summary.order','table');
  assert.equal((await model.open(first)).items[0].blocks[0].id,'chart');
  assert.equal((await profile().model.open(first)).items[0].blocks[0].id,'table');
});

test('report presets reject stale saves and keep the last verified revision on errors', async () => {
  const {model,localStorage} = profile();
  const a = await model.open(first), b = await model.open(first);
  const item = copy(a.items[0],'Копия');
  const results = await Promise.allSettled([
    a.save([...a.items,item]), b.save([...b.items,copy(b.items[0],'Другая')])
  ]);
  assert.equal(results[0].status,'fulfilled');
  assert.equal(results[1].status,'rejected');
  assert.match(results[1].reason.message,/изменены/);
  const prior = JSON.stringify(a.items);
  localStorage.setItem = () => { throw Error('disk full'); };
  await assert.rejects(a.save([...a.items,copy(item,'Ещё')]),/сохранить/);
  assert.equal(JSON.stringify(a.items),prior);
  assert.equal(JSON.stringify((await model.open(first)).items),prior);
});

test('report presets guard malformed blocks, filters and foreign definitions', async () => {
  const {model,values} = profile();
  const a = await model.open(first);
  const prior = JSON.stringify(a.items);
  for (const mutate of [
    p => { p.blocks.forEach(block => block.visible=false); p.metrics=false; },
    p => { p.blocks[0].id='script'; },
    p => { p.filters.organizations=[]; },
    p => { p.filters.keys=['group:test']; p.filters.works='all'; },
    p => { p.filters.sourceId=''; },
    p => { p.filters.period='fixed'; p.filters.from='2026-02-30'; },
    p => { delete p.filters.rule; },
    p => { p.definition=7; },
    p => { p.filters.unknown=true; },
    p => { p.name=' '; }
  ]) {
    const candidate = structuredClone(a.items);
    mutate(candidate[0]);
    await assert.rejects(a.save(candidate));
    assert.equal(JSON.stringify(a.items),prior);
  }
  await a.save([...a.items,copy(a.items[0],'Вариант')]);
  const key = [...values.keys()].find(name=>name.endsWith(first));
  values.set(key,'{"version":9}');
  const fallback = await model.open(first);
  assert.equal(fallback.durable,false);
  assert.match(fallback.warning,/проверить/);
  assert.equal(values.get(key),'{"version":9}');
});

test('report presets resolve relative dates within the selected calendar', () => {
  const {model} = profile(), filters = model.standard().filters;
  const range = (period,today,latest) => [...model.dates({...filters,period},today,latest)];
  assert.deepEqual(range('month','2026-01-31'),['2026-01-01','2026-01-31']);
  assert.deepEqual(range('month','2026-02-01'),['2026-02-01','2026-02-28']);
  assert.deepEqual(range('previousWeek','2026-02-01'),['2026-01-19','2026-01-25']);
  assert.deepEqual(range('lastDay','2026-02-01','2026-01-29'),['2026-01-29','2026-01-29']);
  assert.throws(()=>range('lastDay','2026-02-01',null),/нет данных/i);
  const fixed = {...filters,period:'fixed',from:'2026-01-02',to:'2026-01-09'};
  assert.deepEqual([...model.dates(fixed,'2026-02-01')],[fixed.from,fixed.to]);
});

test('report presets reverse the table and chart for every custom block order', () => {
  const {model} = profile();
  const table = ['table','chart','changes'];
  assert.deepEqual(Array.from(model.switchOrder(table)),['chart','changes','table']);
  for (const first of table) {
    const rest = table.filter(id => id !== first);
    for (const tail of [rest,[...rest].reverse()]) {
      const order = Object.freeze([first,...tail]);
      const next = model.switchOrder(order);
      assert.notEqual(next.indexOf('table') < next.indexOf('chart'),
        order.indexOf('table') < order.indexOf('chart'));
      assert.deepEqual(Array.from(model.switchOrder(next)),order);
      if (first === 'changes') assert.equal(next[0],first);
    }
  }
});
