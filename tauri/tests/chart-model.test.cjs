'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const {axis, series} = require('../workspace/chart-model.ts');

for (const values of [
  [], [0], [0, 0], [1], [-1], [47, 47], [-47, -47], [-9, -1], [1, 9],
  [-2, 2], [-1000, 1], [-1, 1000], [0.1, 0.3], [-0.05, 0.15],
  [-1e-9, 4e-9], [1e14, 9e14], [-4, -3, -2, -1, 0, 1, 2, 3],
]) {
  test('chart axis covers zero and ' + JSON.stringify(values), () => {
    const {ticks, position} = axis(values);
    assert.ok(ticks.length >= 2 && ticks.length <= 7);
    assert.ok(ticks.includes(0));
    assert.ok(ticks[0] <= Math.min(0, ...values));
    assert.ok(ticks.at(-1) >= Math.max(0, ...values));
    const step = ticks[1] - ticks[0];
    const factor = step / 10 ** Math.floor(Math.log10(step));
    assert.ok([1, 2, 2.5, 5, 10].some(n => Math.abs(n - factor) < 1e-8));
    ticks.forEach((tick, i) => {
      assert.ok(Math.abs(position(tick) - i * 100 / (ticks.length - 1)) < 1e-8);
    });
    for (const value of [0, ...values]) {
      assert.ok(position(value) >= 0 && position(value) <= 100);
      assert.equal(Math.sign(position(value) - position(0)), Math.sign(value));
    }
  });
}

function row(org, amount, count, extra = {}) {
  return {org, complete: true, quantity_missing_rows: false, amount_missing_rows: false,
    available_total: {amount, count}, observed: {amount, count}, ...extra};
}

test('both metrics follow organization identity, partial flags and observed nulls', () => {
  const before = [
    row('Б', -20, 5, {amount_missing_rows: true}), row('А', null, 4, {total: {amount: 90}}),
    row('В', 0, null, {complete: false}),
  ];
  const organizations = [
    row('А', 0, null), row('Б', 80, 2, {quantity_missing_rows: true}),
    row('В', null, null, {complete: false}), row('Г', 10, 3),
  ];
  const data = {result: {organization_ranges: {before}}, organizations};
  function points(metric) {
    return series(data, metric).map(r => [r.name, ...r.values.map(v => [v.value, v.partial])]);
  }
  assert.deepEqual(points('amount'), [
    ['А', [null, false], [0, false]], ['Б', [-20, true], [80, false]],
    ['В', [0, true], [null, true]], ['Г', [null, true], [10, false]],
  ]);
  assert.deepEqual(points('count'), [
    ['А', [4, false], [null, false]], ['Б', [5, false], [2, true]],
    ['В', [null, true], [null, true]], ['Г', [null, true], [3, false]],
  ]);
});

test('absent available totals fall back to total as a whole, never fill individual nulls', () => {
  const before = [{org: 'А', complete: false, total: {amount: 12}}, {org: 'Б', complete: false}];
  const data = {result: {organization_ranges: {before}}, organizations: [
    row('А', null, 2, {total: {amount: 50}}), row('Б', 0, 3),
  ]};
  assert.deepEqual(series(data, 'amount').map(r => r.values.map(v => v.value)), [[12, null], [null, 0]]);
});
