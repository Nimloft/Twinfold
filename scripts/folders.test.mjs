// The preview's folder view. Run with: node --test scripts/folders.test.mjs
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8');
const { groupByFolder, remainingDelete } = new Function(`${read('../src/folders.js')}; return { groupByFolder, remainingDelete };`)();

const steps = (list) => list.map(([action, rel, size = 0, target = 'right'], id) => ({ id, action, rel, size, target }));
const ops = steps([
  ['copy', 'Site/app.js', 10], ['copy', 'site/img/a.png', 5], ['mkdir', 'Site/img'], ['rename', 'Site/img/b.png'],
  ['delete', 'Old/a.txt'], ['delete', 'Old/sub/b.txt'], ['rmdir', 'Old/sub'], ['rmdir', 'Old'], ['copy', 'readme.txt', 1],
]);

test('groups the top level, with folders that are going first', () => {
  const g = groupByFolder(ops, new Set([0]));
  assert.deepEqual(g.map((x) => [x.name, x.ids.length, x.on, x.gone]), [['Old', 4, 4, 'left'], ['Site', 4, 3, null], [null, 1, 1, null]]);
  assert.deepEqual([g[1].copies, g[1].renames, g[1].bytes, g[0].deletes], [2, 1, 15, 2]);
});

test('every step is in exactly one group', () => {
  const ids = groupByFolder(ops, new Set()).flatMap((g) => g.ids).sort((a, b) => a - b);
  assert.deepEqual(ids, ops.map((o) => o.id));
});

test('goes into a folder, ignoring case and similar names', () => {
  const g = groupByFolder([...ops, ...steps([['copy', 'Site 2/x.js']])], new Set(), 'Site');
  assert.deepEqual(g.map((x) => [x.path, x.ids]), [['site/img', [1, 2, 3]], [null, [0]]]);
});

test('unticked deletes no longer count towards a large delete', () => {
  const plan = { left_count: 10, right_count: 200, ops: steps(Array.from({ length: 80 }, (_, i) => ['delete', `${i < 60 ? 'Old' : 'Tmp'}/${i}.txt`])) };
  const left = remainingDelete(plan, new Set(), 25);
  assert.deepEqual([left.side, left.count, left.top], ['right', 80, [{ name: 'Old', deletes: 60 }, { name: 'Tmp', deletes: 20 }]]);
  assert.equal(remainingDelete(plan, new Set(Array.from({ length: 60 }, (_, i) => i)), 25), null);
});

test('the app and the engine agree on build folders', () => {
  const names = (text, start) => [...text.slice(text.indexOf(start)).split(/\]/, 1 + start.split(']').length - 1).join(']').matchAll(/['"]([^'"]+)['"]/g)].map((m) => m[1]);
  const js = names(read('../src/app.js'), 'const BUILD_DIRS = [');
  const rust = names(read('../engine/src/build_dirs.rs'), 'pub const BUILD_DIRS: [&str; 14] = [');
  assert.ok(js.length > 5);
  assert.deepEqual(js, rust);
});
