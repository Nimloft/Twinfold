// Overview's "needs attention" count. Run with: node --test scripts/status.test.mjs
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

// status.js is a plain browser script, so evaluate it rather than import it.
const source = readFileSync(new URL('../src/status.js', import.meta.url), 'utf8');
const { countAttention } = new Function(`${source}; return { countAttention };`)();

const pair = (id, ok) => ({ id, last_run: ok === undefined ? null : { ok } });
const healthy = { overdue: null, problem: null, warnings: [] };

test('a failed last run needs attention even when the schedule is healthy', () => {
  assert.equal(countAttention([pair('a', false)], { a: healthy }), 1);
  assert.equal(countAttention([pair('a', false)], {}), 1);
});

test('good runs and pairs that never ran are fine', () => {
  assert.equal(countAttention([pair('a', true), pair('b')], { a: healthy, b: healthy }), 0);
});

test('a pair with several problems counts once', () => {
  const health = { a: { ...healthy, overdue: { missed: 2 } }, b: { ...healthy, warnings: ['Drive nearly full'] } };
  assert.equal(countAttention([pair('a', false), pair('b', true), pair('c', true)], health), 2);
});
