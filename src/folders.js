'use strict';
// Groups a preview's steps by folder. No page access here, so scripts/folders.test.mjs can test it.

/** Whether a step is inside `folder` ('' = the top). Windows paths ignore case. */
const inFolder = (o, folder) => !folder || o.rel.toLowerCase().startsWith(folder.toLowerCase() + '/');

/**
 * One row for each folder directly inside `folder`, plus one (path null) for the files there.
 * Folders being removed come first, then those with the most deletes.
 */
function groupByFolder(ops, excluded, folder = '') {
  const start = folder ? folder.length + 1 : 0;
  const groups = new Map();
  for (const o of ops) {
    if (!inFolder(o, folder)) continue;
    const rest = o.rel.slice(start);
    const cut = rest.indexOf('/');
    const isDir = o.action === 'mkdir' || o.action === 'rmdir';
    const name = cut >= 0 ? rest.slice(0, cut) : isDir ? rest : null;
    const key = name === null ? '' : name.toLowerCase();
    let g = groups.get(key);
    if (!g) groups.set(key, (g = { key, name, path: name === null ? null : o.rel.slice(0, start + name.length), ids: [], on: 0, copies: 0, renames: 0, deletes: 0, bytes: 0, gone: null }));
    g.ids.push(o.id);
    if (!excluded.has(o.id)) g.on++;
    if (o.action === 'copy') { g.copies++; g.bytes += o.size; }
    else if (o.action === 'rename') g.renames++;
    else if (o.action === 'delete') g.deletes++;
    // The folder itself is being removed because it's no longer on the other side.
    if (o.action === 'rmdir' && cut < 0) g.gone = o.target === 'right' ? 'left' : 'right';
  }
  return [...groups.values()].sort((a, b) => !!b.gone - !!a.gone || b.deletes - a.deletes || b.ids.length - a.ids.length || a.key.localeCompare(b.key));
}

/**
 * The large delete that's left once unticked steps are out, or null if it's within the limit
 * by now. `min` is MASS_DELETE_MIN in the engine.
 */
function remainingDelete(plan, excluded, limit, min = 50) {
  for (const [side, total] of [['left', plan.left_count], ['right', plan.right_count]]) {
    const ops = plan.ops.filter((o) => o.action === 'delete' && o.target === side && !excluded.has(o.id));
    if (ops.length < min || ops.length * 100 <= Math.max(total, 1) * limit) continue;
    return { side, count: ops.length, total, top: groupByFolder(ops, excluded).filter((g) => g.path !== null).slice(0, 3).map((g) => ({ name: g.name, deletes: g.deletes })) };
  }
  return null;
}
