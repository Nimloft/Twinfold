'use strict';

// ---------- backend bridge (Tauri, or the browser mock for design work) ----------
const T = window.__TAURI__;
const api = T
  ? {
      invoke: T.core.invoke,
      listen: T.event.listen,
      pick: () => T.dialog.open({ directory: true, multiple: false }),
      pickFile: (name, extensions) => T.dialog.open({ multiple: false, directory: false, filters: [{ name, extensions }] }),
      saveFile: (defaultPath) => T.dialog.save({ defaultPath, filters: [{ name: 'Twinfold settings', extensions: ['json'] }] }),
    }
  : window.TwinfoldMock;

// ---------- state ----------
const S = {
  pairs: [],
  selected: null,       // pair id, or 'runall' for the Run-all results view
  views: {},            // per pair: { plan, excluded:Set, filter, search, limit, report, error, previewing }
  running: null,        // { ids, progress }
  runAllReports: null,
  menuOpen: false,
  health: {},           // pair id -> { overdue, problem, repairable, warnings }
  overview: null,       // per pair: sizes, free space, last success (Overview page)
  autoRun: null,        // pair id Twinfold is syncing by itself (drive connected, real-time)
};

// Folders that can be rebuilt or re-downloaded, so backups usually skip them.
// Keep in step with engine/src/build_dirs.rs.
const BUILD_DIRS = ['node_modules', 'target', 'dist', 'obj', '__pycache__', '.venv', 'venv', '.gradle', '.next', '.nuxt', '.turbo', '.parcel-cache', '.pytest_cache', '.mypy_cache'];
const JUNK_FILES = ['*.tmp', '~$*', 'Thumbs.db', 'desktop.ini', '.DS_Store'];
const PAGE = 400;

const $ = (sel, root = document) => root.querySelector(sel);
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const other = (side) => (side === 'left' ? 'right' : 'left');
const MODE = {
  synchronize: { label: 'Synchronize', glyph: '⇄', arrow: '⇄', desc: 'New, changed, renamed and deleted files go both ways.' },
  echo: { label: 'Echo', glyph: '→', arrow: '⟶', desc: 'Left to right, including renames and deletes. Files added only on the right are left alone.' },
  contribute: { label: 'Contribute', glyph: '⇢', arrow: '⇢', desc: 'Left to right, including renames. Nothing is ever deleted.' },
};

const DAY_NAMES = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];
function describeSchedule(s) {
  if (!s || !s.enabled) return '';
  switch (s.repeat) {
    case 'daily': return `Daily at ${s.time}`;
    case 'weekly': return `${[...s.days].sort((a, b) => ((a + 6) % 7) - ((b + 6) % 7)).map((d) => DAY_NAMES[d]).join(', ')} at ${s.time}`;
    case 'hourly': return `Every ${s.every_hours} h from ${s.time}`;
    case 'logon': return 'When you sign in';
  }
  return '';
}
const CLOCK = '<svg viewBox="0 0 16 16" aria-hidden="true"><circle cx="8" cy="8" r="6.2"/><path d="M8 4.6V8l2.3 1.5"/></svg>';

function view(id) {
  if (!S.views[id]) S.views[id] = { plan: null, excluded: new Set(), filter: 'all', search: '', limit: PAGE, byFolder: false, folder: '', report: null, error: null, previewing: false, tab: 'sync', history: null, archive: null, archiveQuery: '', archiveLimit: 100 };
  return S.views[id];
}
const current = () => S.pairs.find((p) => p.id === S.selected);

function bytes(n) {
  const u = ['B', 'KB', 'MB', 'GB', 'TB'];
  let i = 0;
  while (n >= 1024 && i < u.length - 1) { n /= 1024; i++; }
  return i === 0 ? `${n} B` : `${n.toFixed(n < 10 ? 1 : 0)} ${u[i]}`;
}

function ago(iso) {
  if (!iso) return '';
  const s = (Date.now() - new Date(iso).getTime()) / 1000;
  if (s < 60) return 'just now';
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  if (s < 86400) return `${Math.floor(s / 3600)} h ago`;
  if (s < 86400 * 7) return `${Math.floor(s / 86400)} d ago`;
  return new Date(iso).toLocaleDateString();
}

let toastTimer;
function toast(msg) {
  const el = $('#toast');
  el.textContent = msg;
  el.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (el.hidden = true), 4200);
}

function confirmBox(title, text, ok = 'OK') {
  const d = $('#confirmDialog');
  $('#confirmTitle').textContent = title;
  $('#confirmText').textContent = text;
  $('#confirmYes').textContent = ok;
  d.returnValue = '';
  d.showModal();
  return new Promise((res) => d.addEventListener('close', () => res(d.returnValue === 'yes'), { once: true }));
}

// ---------- data ----------
async function loadPairs() {
  try {
    S.pairs = await api.invoke('get_pairs');
  } catch (e) {
    S.pairs = [];
    toast(String(e));
  }
  if (S.selected !== 'runall' && S.selected !== 'overview' && !S.pairs.some((p) => p.id === S.selected)) S.selected = S.pairs[0]?.id ?? null;
  render();
  loadHealth();
  const p = current();
  if (p && view(p.id).tab === 'history') loadHistory(p.id);
  if (p && view(p.id).tab === 'restore') loadArchive(p.id);
  if (S.selected === 'overview') loadOverview();
}

// Asks Task Scheduler about each schedule; slower than the pairs, so it fills in after.
async function loadHealth() {
  try {
    setHealth(await api.invoke('get_health'));
  } catch (e) { /* keep what we had */ }
}

function setHealth(list) {
  const next = Object.fromEntries(list.map((h) => [h.pair_id, h]));
  if (JSON.stringify(next) === JSON.stringify(S.health)) return;
  S.health = next;
  if (S.running) renderSidebar(); else render();
}

async function loadHistory(id) {
  try {
    view(id).history = await api.invoke('get_history', { id });
  } catch (e) {
    view(id).history = { entries: [], missed: [], error: String(e) };
  }
  if (S.selected === id && !S.running) render();
}

// ---------- sidebar ----------
function profiles() {
  const names = new Map();
  for (const p of S.pairs) for (const name of p.options.profiles || []) names.set(name.toLowerCase(), name);
  return [...names.values()].sort((a, b) => a.localeCompare(b));
}
function profilePairs() {
  const name = $('#profilePick').value.toLowerCase();
  return S.pairs.filter(p => p.active && p.options.profiles?.some(n => n.toLowerCase() === name));
}
function updateProfileButton() {
  const count = profilePairs().length;
  $('#runProfile').disabled = !!S.running || !count;
  $('#runProfile').textContent = 'Run (' + count + ')';
}
function renderSidebar() {
  const list = $('#pairList');
  list.innerHTML = S.pairs.map((p) => {
    const busy = (S.running && S.running.progress?.pairId === p.id) || S.autoRun === p.id;
    const lr = p.last_run;
    const h = S.health[p.id];
    const late = h?.overdue;
    const dot = busy ? 'busy' : needsAttention(h) ? 'warn' : lr ? (lr.ok ? 'ok' : 'bad') : '';
    const meta = busy ? 'Running…'
      : late ? `Missed ${late.missed} scheduled run${late.missed === 1 ? '' : 's'}`
      : h?.problem ? 'Schedule problem'
      : h?.warnings?.length ? 'Needs attention'
      : lr ? `${ago(lr.at)} · ${lr.summary}` : 'Never run';
    return `<button class="pair-item ${p.id === S.selected ? 'selected' : ''} ${p.active ? '' : 'inactive'}" data-id="${esc(p.id)}" title="${esc(p.left)}  ${MODE[p.mode].glyph}  ${esc(p.right)}">
      <span class="glyph ${p.mode}">${MODE[p.mode].glyph}</span>
      <span style="min-width:0"><div class="name">${esc(p.name)}</div><div class="meta">${esc(meta)}</div></span>
      <span class="dot ${dot}"></span>
    </button>`;
  }).join('') || `<p class="pair-list-empty">No folder pairs yet</p>`;
  $('#runAll').disabled = !!S.running || !S.pairs.some((p) => p.active);
  const pick = $('#profilePick');
  const previous = pick.value;
  const names = profiles();
  $('#profileRow').hidden = !names.length;
  pick.replaceChildren(...names.map(name => new Option(name, name)));
  if (names.includes(previous)) pick.value = previous;
  updateProfileButton();
  renderOverviewButton();
}

// ---------- main ----------
function render() {
  renderSidebar();
  const main = $('#main');
  if (S.selected === 'runall') return (main.innerHTML = renderRunAll());
  if (S.selected === 'overview') return (main.innerHTML = renderOverview());
  const p = current();
  main.innerHTML = p ? renderPair(p) : renderEmpty();
  for (const box of main.querySelectorAll('[data-some]')) box.indeterminate = true;
}

function renderEmpty() {
  return `<div class="empty">
    <img src="logo.svg" width="72" height="72" alt="">
    <h1>Keep two folders in step</h1>
    <p>Create a folder pair — say your Pictures folder and a backup drive — then choose how changes should flow. You'll always see a preview before anything is copied or deleted.</p>
    <div class="mode-explainer">
      ${Object.values(MODE).map((m) => `<div><b>${m.glyph}&nbsp; ${m.label}</b><span>${m.desc}</span></div>`).join('')}
    </div>
    <button class="btn primary big" data-act="new">Create your first folder pair</button>
  </div>`;
}

function renderPair(p) {
  const v = view(p.id);
  const m = MODE[p.mode];
  const busyHere = S.running && S.running.ids.includes(p.id);
  const busy = !!S.running;
  const lr = p.last_run;
  const counts = v.plan ? { l: v.plan.left_count, r: v.plan.right_count } : null;
  return `
  <header class="pair-head">
    <div class="titles">
      <h1>${esc(p.name)}</h1>
      <div class="sub">${m.label}${p.schedule?.enabled ? ` · <span class="sched-badge">${CLOCK}${esc(describeSchedule(p.schedule))}</span>` : ''}${p.active ? '' : ' · not in Run all'}${lr ? ` · last run ${esc(ago(lr.at))}: ${esc(lr.summary)}` : ' · never run'}</div>
    </div>
    <div class="head-actions">
      <div class="seg" role="tablist" aria-label="View">
        <button role="tab" data-act="tab-sync" aria-selected="${v.tab === 'sync'}">Sync</button>
        <button role="tab" data-act="tab-history" aria-selected="${v.tab === 'history'}">History</button>
        <button role="tab" data-act="tab-restore" aria-selected="${v.tab === 'restore'}">Restore</button>
      </div>
      <button class="btn" data-act="edit" ${busy ? 'disabled' : ''}>Edit</button>
      <button class="icon-btn" data-act="menu" aria-label="More actions" aria-expanded="${S.menuOpen}">
        <svg viewBox="0 0 16 16"><circle cx="3.5" cy="8" r=".6"/><circle cx="8" cy="8" r=".6"/><circle cx="12.5" cy="8" r=".6"/></svg>
      </button>
      ${S.menuOpen ? `<div class="menu" role="menu">
        ${p.schedule?.enabled ? `<button data-act="test-schedule" ${busy ? 'disabled' : ''}>Run the scheduled task now</button>` : ''}
        <button data-act="verify" ${busy ? 'disabled' : ''}>Check backup contents…</button>
        <button data-act="forget" ${busy ? 'disabled' : ''}>Forget sync history…</button>
        <button data-act="delete" class="danger" ${busy ? 'disabled' : ''}>Delete folder pair…</button>
      </div>` : ''}
    </div>
  </header>

  ${renderHealth(p, busy)}
  ${v.tab === 'history' ? renderHistory(p, v) : v.tab === 'restore' ? renderRestore(p, v) : renderSyncTab(p, v, m, busy, busyHere, counts)}`;
}

function renderHealth(p, busy) {
  const h = S.health[p.id];
  if (!needsAttention(h)) return '';
  const o = h.overdue;
  const when = (iso) => new Date(iso).toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' });
  const title = o
    ? `Missed ${o.missed} scheduled run${o.missed === 1 ? '' : 's'}${o.missed > 1 ? `, since ${esc(when(o.first_missed))}` : ` (${esc(when(o.first_missed))})`}`
    : h.problem ? 'This pair\'s schedule has a problem' : 'This pair needs attention';
  return `<div class="banner error health" role="alert">
    <svg viewBox="0 0 16 16"><path d="M8 1.8 15 14H1z"/><path d="M8 6.3v3.4M8 11.6v.2"/></svg>
    <div class="grow">
      <b>${title}</b>
      ${h.problem ? `<div>${esc(h.problem)}</div>` : ''}
      ${h.warnings?.length ? h.warnings.map((w) => `<div>${esc(w)}</div>`).join('') : ''}
      <div class="banner-actions">
        ${h.repairable ? `<button class="btn primary" data-act="repair" ${busy ? 'disabled' : ''}>Repair schedule</button>` : ''}
        <button class="btn ${h.repairable ? '' : 'primary'}" data-act="run" ${busy ? 'disabled' : ''}>Run now</button>
        <button class="btn" data-act="tab-history">See history</button>
      </div>
    </div>
  </div>`;
}

function renderSyncTab(p, v, m, busy, busyHere, counts) {
  return `
  <section class="route">
    <div class="folder-card">
      <div class="label">Left <button class="link-btn" data-act="open" data-path="${esc(p.left)}">Open</button></div>
      <div class="path">${esc(p.left)}</div>
      ${counts ? `<div class="count">${counts.l.toLocaleString()} files</div>` : ''}
    </div>
    <div class="route-arrow ${p.mode}"><span class="arrow">${m.arrow}</span><span class="mode">${m.label}</span></div>
    <div class="folder-card">
      <div class="label">Right <button class="link-btn" data-act="open" data-path="${esc(p.right)}">Open</button></div>
      <div class="path">${esc(p.right)}</div>
      ${counts ? `<div class="count">${counts.r.toLocaleString()} files</div>` : ''}
    </div>
  </section>

  <div class="actions">
    <button class="btn big" data-act="preview" ${busy || v.previewing ? 'disabled' : ''}>
      <svg viewBox="0 0 16 16"><path d="M1.5 8s2.5-4.5 6.5-4.5S14.5 8 14.5 8 12 12.5 8 12.5 1.5 8 1.5 8z"/><circle cx="8" cy="8" r="2"/></svg>
      ${v.previewing ? 'Scanning…' : 'Preview'}
    </button>
    <button class="btn primary big" data-act="run" ${busy || v.previewing ? 'disabled' : ''}>
      <svg viewBox="0 0 16 16"><path d="M5 3.5v9l7-4.5z"/></svg>
      ${v.plan ? `Run ${selectedCount(v)} step${selectedCount(v) === 1 ? '' : 's'}` : 'Run'}
    </button>
    <span class="spacer"></span>
    <span class="muted">${esc(m.desc)}</span>
  </div>

  ${busyHere ? renderProgress() : v.error ? renderError(v.error) : v.report ? renderReport(v.report, p) : v.plan ? renderPlan(v) : renderHint(p)}`;
}

// ---------- history ----------
const TRIGGER = { app: 'From the app', schedule: 'Scheduled', cli: 'Command line', drive: 'Drive connected', watch: 'Files changed', '': '' };
const fmtWhen = (iso) => new Date(iso).toLocaleString([], { weekday: 'short', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });

function historyRows(h) {
  const rows = h.entries.map((e) => ({ kind: 'run', t: new Date(e.at).getTime(), e }))
    .concat(h.missed.map((at) => ({ kind: 'missed', t: new Date(at).getTime(), at })));
  return rows.sort((a, b) => a.t - b.t);
}

function renderHistory(p, v) {
  const h = v.history;
  if (!h) return `<div class="panel hint-panel">Loading history…</div>`;
  if (h.error) return renderError(h.error);
  if (!h.entries.length) return `<div class="panel hint-panel">No runs yet. Each run, from the app, the schedule or the command line, shows up here.</div>`;
  const rows = historyRows(h);
  const monthAgo = Date.now() - 30 * 86400e3;
  const recent = rows.filter((r) => r.t >= monthAgo);
  const runs = recent.filter((r) => r.kind === 'run');
  const failed = runs.filter((r) => !r.e.ok).length;
  const missed = recent.filter((r) => r.kind === 'missed').length;
  const copied = runs.reduce((a, r) => a + r.e.bytes, 0);

  // One bar per run (data copied), oldest on the left. Missed runs get a marker.
  const shown = rows.slice(-60);
  const max = Math.max(1, ...shown.map((r) => (r.kind === 'run' ? r.e.bytes : 0)));
  const bars = shown.map((r, i) => {
    if (r.kind === 'missed') {
      return `<div class="hbar missed" data-hidx="${i}" aria-label="Missed scheduled run, ${esc(fmtWhen(r.at))}"><span>×</span></div>`;
    }
    const e = r.e;
    // Square-root scale so small runs stay visible next to a 10 GB one.
    const pct = e.bytes ? Math.max(3, Math.sqrt(e.bytes / max) * 100) : 0;
    const cls = e.failure ? 'failed' : e.ok ? '' : 'problems';
    return `<div class="hbar ${cls}" data-hidx="${i}" aria-label="${esc(fmtWhen(e.at))}: ${esc(e.summary)}">
      <i style="height:${pct.toFixed(1)}%"></i>${cls ? '<span>!</span>' : ''}</div>`;
  }).join('');
  S.historyShown = shown;

  const list = rows.slice().reverse().slice(0, 200).map((r) => {
    if (r.kind === 'missed') {
      return `<tr class="missed-row"><td><span class="state missed">× Missed</span></td><td>${esc(fmtWhen(r.at))}</td><td>Scheduled</td><td class="why">Windows didn't start this scheduled run.</td><td></td></tr>`;
    }
    const e = r.e;
    const state = e.failure ? '<span class="state bad">! Didn\'t run</span>' : e.ok ? '<span class="state ok">✓ OK</span>' : '<span class="state bad">! Problems</span>';
    return `<tr><td>${state}</td><td>${esc(fmtWhen(e.at))}</td><td>${esc(TRIGGER[e.trigger] ?? e.trigger)}</td><td class="why">${esc(e.summary)}</td><td class="size">${e.duration_ms ? (e.duration_ms / 1000).toFixed(e.duration_ms < 10000 ? 1 : 0) + 's' : ''}</td></tr>`;
  }).join('');

  return `<div class="stats hstats">
      <div class="stat"><b>${runs.length}</b><span>runs in the last 30 days</span></div>
      <div class="stat"><b>${failed}</b><span>with problems</span></div>
      <div class="stat"><b>${missed}</b><span>scheduled runs missed</span></div>
      <div class="stat"><b>${bytes(copied)}</b><span>copied</span></div>
    </div>
    <div class="panel hchart-panel">
      <div class="hchart-head"><b>Data copied per run</b><span class="muted">Last ${shown.length} runs · hover a bar for details</span></div>
      <div class="hchart" id="hchart">${bars}</div>
      <div class="hchart-axis"><span>${esc(fmtWhen(shown[0].kind === 'run' ? shown[0].e.at : shown[0].at))}</span><span>${esc(fmtWhen(shown.at(-1).kind === 'run' ? shown.at(-1).e.at : shown.at(-1).at))}</span></div>
      <div class="hkey"><span><i class="k-run"></i>Run</span><span><i class="k-bad">!</i>Problems or didn't run</span><span><i class="k-missed">×</i>Missed scheduled run</span></div>
      <div class="htip" id="htip" hidden></div>
    </div>
    <div class="panel">
      <table class="ops hist"><colgroup><col style="width:120px"><col style="width:170px"><col style="width:120px"><col><col style="width:70px"></colgroup>
        <thead><tr><th>Result</th><th>When</th><th>Started by</th><th>What happened</th><th style="text-align:right">Time</th></tr></thead>
        <tbody>${list}</tbody>
      </table>
    </div>`;
}

function showHistoryTip(bar) {
  const tip = $('#htip');
  if (!tip) return;
  if (!bar) { tip.hidden = true; return; }
  const r = S.historyShown?.[+bar.dataset.hidx];
  if (!r) return;
  tip.innerHTML = r.kind === 'missed'
    ? `<b>${esc(fmtWhen(r.at))}</b><div>Missed scheduled run</div>`
    : `<b>${esc(fmtWhen(r.e.at))}</b><div>${esc(r.e.summary)}</div><div class="muted">${esc(TRIGGER[r.e.trigger] ?? '')}${r.e.duration_ms ? ` · ${(r.e.duration_ms / 1000).toFixed(1)}s` : ''}</div>`;
  tip.hidden = false;
  const panel = bar.closest('.hchart-panel').getBoundingClientRect();
  const b = bar.getBoundingClientRect();
  const fill = (bar.querySelector('i') || bar.querySelector('span') || bar).getBoundingClientRect();
  const x = Math.min(Math.max(b.left + b.width / 2 - panel.left, 120), panel.width - 120);
  tip.style.left = `${x}px`;
  tip.style.top = `${Math.max(fill.top - panel.top - 10, 46)}px`;
}

function renderHint(p) {
  return `<div class="panel hint-panel">
    <b>Preview</b> scans both folders and lists every copy, rename and delete before anything happens. Untick anything you don't want.
    ${p.last_run ? '' : '<br><br>The first run never deletes anything — Twinfold needs to see both folders once before it can tell a deleted file from a new one.'}
  </div>`;
}

function renderError(msg) {
  return `<div class="banner error"><svg viewBox="0 0 16 16"><circle cx="8" cy="8" r="6.5"/><path d="M8 4.8v3.8M8 11v.2"/></svg><div class="grow">${esc(msg)}</div></div>`;
}

// ---------- plan ----------
const isToRight = (o) => (o.action === 'copy' || o.action === 'mkdir') && o.target === 'right';
const isToLeft = (o) => (o.action === 'copy' || o.action === 'mkdir') && o.target === 'left';
const isDelete = (o) => o.action === 'delete' || o.action === 'rmdir';
const FILTERS = {
  all: { label: 'All', test: () => true },
  right: { label: '→ Right', test: isToRight },
  left: { label: '← Left', test: isToLeft },
  rename: { label: 'Renames', test: (o) => o.action === 'rename' },
  delete: { label: 'Deletes', test: isDelete },
  conflict: { label: 'Conflicts', test: (o) => o.reason === 'conflict' || o.reason === 'restored' },
};

const selectedCount = (v) => (v.plan ? v.plan.ops.length - v.excluded.size : 0);

function visibleOps(v) {
  const f = FILTERS[v.filter] || FILTERS.all;
  const q = v.search.trim().toLowerCase();
  return v.plan.ops.filter((o) => f.test(o) && inFolder(o, v.folder) && (!q || o.rel.toLowerCase().includes(q) || (o.from_rel || '').toLowerCase().includes(q)));
}

// A conflict that won't copy anything: undecided, or Echo/Contribute keeping the right copy.
const conflictIdle = (o, mode) => o.conflict && (o.conflict.choice === 'undecided' || (o.conflict.choice === 'right' && mode !== 'synchronize'));

function actionCell(o, mode) {
  if (o.conflict?.choice === 'undecided') return '<span class="act rename">Wait <span class="tag">for your choice</span></span>';
  if (conflictIdle(o, mode)) return '<span class="act rename">Keep <span class="tag">right copy</span></span>';
  const both = o.conflict?.choice === 'both' ? ' <span class="tag">+ keep other</span>' : '';
  const side = o.target;
  switch (o.action) {
    case 'copy': return `<span class="act copy">Copy <span class="tag">${side === 'right' ? '→ right' : '← left'}</span>${both}</span>`;
    case 'mkdir': return `<span class="act mkdir">New folder <span class="tag">${side === 'right' ? '→ right' : '← left'}</span></span>`;
    case 'rename': return `<span class="act rename">Rename <span class="tag">on ${side}</span></span>`;
    case 'delete': return `<span class="act delete">Delete <span class="tag">on ${side}</span></span>`;
    case 'rmdir': return `<span class="act rmdir">Delete folder <span class="tag">on ${side}</span></span>`;
  }
  return esc(o.action);
}

function whyCell(o) {
  const src = other(o.target);
  const base = {
    new: `New on the ${src}`,
    changed: `Changed on the ${src}`,
    conflict: '<span class="conflict">Conflict</span>',
    deleted: `Deleted on the ${src}`,
    renamed: `Renamed on the ${src}`,
    restored: '<span class="conflict">Kept</span>',
  }[o.reason] || esc(o.reason);
  return o.note ? `${base} — ${esc(o.note)}` : base;
}

function renderPlan(v) {
  const plan = v.plan;
  const ops = plan.ops;
  const banners = [];
  if (!plan.has_history) banners.push(`<div class="banner info"><svg viewBox="0 0 16 16"><circle cx="8" cy="8" r="6.5"/><path d="M8 7.2V11M8 5v.2"/></svg><div class="grow">First run for this pair: nothing will be deleted. From the next run on, Twinfold remembers what both folders looked like and can follow deletes and renames.</div></div>`);
  for (const n of plan.notes || []) banners.push(`<div class="banner info"><svg viewBox="0 0 16 16"><circle cx="8" cy="8" r="6.5"/><path d="M8 7.2V11M8 5v.2"/></svg><div class="grow">${esc(n)}</div></div>`);
  if (plan.change_alert) banners.push(`<div class="banner error"><div class="grow"><b>Sync paused.</b> ${esc(plan.change_alert)}</div></div>`);
  if (plan.delete_alert) banners.push(`<div class="banner error"><svg viewBox="0 0 16 16"><path d="M8 1.8 15 14H1z"/><path d="M8 6.3v3.4M8 11.6v.2"/></svg><div class="grow"><b>Large delete.</b> ${esc(plan.delete_alert)} Check the Deletes below before running. Until you've run it from here, scheduled runs of this pair only copy new files.</div></div>`);
  const build = buildFolderSteps(plan.ops, current());
  if (build) banners.push(`<div class="banner info"><svg viewBox="0 0 16 16"><circle cx="8" cy="8" r="6.5"/><path d="M8 7.2V11M8 5v.2"/></svg><div class="grow"><b>${build.count.toLocaleString()} of these steps are inside build or dependency folders</b> (${build.names.map((n) => `<code>${esc(n)}</code>`).join(', ')}). They can be rebuilt or re-downloaded, so backups usually skip them. Copies already on the other side are left alone.
    <div class="banner-actions"><button class="btn" data-act="exclude-build" data-names="${esc(build.names.join('|'))}">Exclude these folders and preview again</button></div></div></div>`);
  const undecided = ops.filter((o) => o.conflict?.choice === 'undecided').length;
  if (undecided) banners.push(`<div class="banner warn"><svg viewBox="0 0 16 16"><path d="M8 1.8 15 14H1z"/><path d="M8 6.3v3.4M8 11.6v.2"/></svg><div class="grow"><b>${undecided} file${undecided === 1 ? '' : 's'} changed on both sides.</b> Choose which copy to keep for each one under Conflicts. Undecided files are left alone.
    <div class="banner-actions"><button class="btn" data-filter="conflict">Show conflicts</button></div></div></div>`);
  if (plan.warnings.length) banners.push(`<div class="banner warn"><svg viewBox="0 0 16 16"><path d="M8 1.8 15 14H1z"/><path d="M8 6.3v3.4M8 11.6v.2"/></svg><div class="grow">${plan.warnings.length} item${plan.warnings.length === 1 ? '' : 's'} couldn't be read and will be left alone:<ul>${plan.warnings.slice(0, 8).map((w) => `<li>${esc(w)}</li>`).join('')}${plan.warnings.length > 8 ? `<li>…and ${plan.warnings.length - 8} more</li>` : ''}</ul></div></div>`);

  if (!ops.length) {
    return `${banners.join('')}<div class="banner ok"><svg viewBox="0 0 16 16"><path d="m3.5 8.5 3 3 6-7"/></svg><div class="grow"><b>Already in sync.</b> ${plan.left_count.toLocaleString()} files checked on each side${plan.skipped.length ? `, ${plan.skipped.length} left alone (below)` : ''}.</div></div>
      ${plan.skipped.length ? `<div class="panel">${renderSkips(plan.skipped)}</div>` : ''}`;
  }

  const shown = visibleOps(v);
  const groups = v.byFolder ? groupByFolder(shown, v.excluded, v.folder) : [];
  const page = v.byFolder ? groups.slice(0, v.limit) : shown.slice(0, v.limit);
  const rows = v.byFolder ? groups.length : shown.length;
  const allOn = shown.length > 0 && shown.every((o) => !v.excluded.has(o.id));
  const chip = (key) => {
    const n = key === 'all' ? ops.length : ops.filter(FILTERS[key].test).length;
    if (!n && key !== 'all') return '';
    return `<button class="chip ${v.filter === key ? 'on' : ''}" data-filter="${key}">${FILTERS[key].label} <b>${n.toLocaleString()}</b></button>`;
  };
  const copyBytes = ops.filter((o) => o.action === 'copy' && !v.excluded.has(o.id) && !conflictIdle(o, plan.mode)).reduce((a, o) => a + o.size, 0);

  return `${banners.join('')}
  <div class="panel">
    <div class="chips">${Object.keys(FILTERS).map(chip).join('')}
      ${plan.skipped.length ? `<button class="chip ${v.filter === 'skipped' ? 'on' : ''}" data-filter="skipped">Left alone <b>${plan.skipped.length}</b></button>` : ''}
    </div>
    ${v.filter === 'skipped' ? renderSkips(plan.skipped) : `
    <div class="toolbar">
      <input type="search" id="opSearch" placeholder="Filter by path…" value="${esc(v.search)}" spellcheck="false">
      <div class="seg" role="group" aria-label="Show">
        <button data-act="by-folder" aria-pressed="${v.byFolder}" aria-selected="${v.byFolder}">Folders</button>
        <button data-act="by-step" aria-pressed="${!v.byFolder}" aria-selected="${!v.byFolder}">Steps</button>
      </div>
      <span class="sel">${selectedCount(v).toLocaleString()} of ${ops.length.toLocaleString()} steps selected · ${bytes(copyBytes)} to copy</span>
    </div>
    ${v.folder ? `<nav class="crumbs" aria-label="Folder">${crumbs(v.folder)}</nav>` : ''}
    ${v.byFolder ? renderGroups(page, allOn) : `<table class="ops">
      <colgroup><col class="c-check"><col class="c-act"><col><col class="c-size"><col class="c-why"></colgroup>
      <thead><tr>
        <th><input type="checkbox" id="toggleAll" ${allOn ? 'checked' : ''} aria-label="Select all shown"></th>
        <th>Action</th><th>Path</th><th style="text-align:right">Size</th><th>Why</th>
      </tr></thead>
      <tbody>
        ${page.map((o) => `<tr class="${v.excluded.has(o.id) ? 'off' : ''}">
          <td><input type="checkbox" data-op="${o.id}" ${v.excluded.has(o.id) ? '' : 'checked'} aria-label="Include this step"></td>
          <td>${actionCell(o, plan.mode)}</td>
          <td class="rel">${o.action === 'rename' ? `<span class="from">${esc(o.from_rel)} →</span>` : ''}${esc(o.rel)}</td>
          <td class="size">${o.action === 'copy' ? bytes(o.size) : ''}</td>
          <td class="why">${o.conflict ? conflictCell(o, plan.mode) : whyCell(o)}</td>
        </tr>`).join('')}
      </tbody>
    </table>`}
    ${rows > page.length ? `<div class="more">Showing ${page.length.toLocaleString()} of ${rows.toLocaleString()} · <button class="link-btn" data-act="more">Show more</button></div>` : ''}
    ${!shown.length ? `<div class="more">Nothing matches.</div>` : ''}`}
  </div>`;
}

// Links back up from the folder being looked at.
function crumbs(folder) {
  const parts = folder.split('/');
  return [`<button class="link-btn" data-folder="">All folders</button>`, ...parts.map((name, i) => i === parts.length - 1
    ? `<b>${esc(name)}</b>` : `<button class="link-btn" data-folder="${esc(parts.slice(0, i + 1).join('/'))}">${esc(name)}</button>`)].join('<span aria-hidden="true">›</span>');
}

function renderGroups(groups, allOn) {
  const n = (x) => (x ? x.toLocaleString() : '');
  return `<table class="ops folders">
      <colgroup><col class="c-check"><col><col class="c-num"><col class="c-num"><col class="c-num"><col class="c-size"></colgroup>
      <thead><tr>
        <th><input type="checkbox" id="toggleAll" ${allOn ? 'checked' : ''} aria-label="Select all shown"></th>
        <th>Folder</th><th class="num">Copies</th><th class="num">Renames</th><th class="num">Deletes</th><th class="num">To copy</th>
      </tr></thead>
      <tbody>
        ${groups.map((g) => `<tr class="${g.on ? '' : 'off'}">
          <td><input type="checkbox" data-group="${esc(g.key)}" ${g.on === g.ids.length ? 'checked' : ''} ${g.on && g.on < g.ids.length ? 'data-some' : ''} aria-label="Include ${esc(g.name ?? 'files directly in this folder')}"></td>
          <td class="rel">${g.path === null ? '<span class="muted">Files directly in this folder</span>' : `<button class="link-btn" data-folder="${esc(g.path)}">${esc(g.name)}</button>`}${g.gone ? ` <span class="pill bad">No longer on the ${g.gone}</span>` : ''}</td>
          <td class="num">${n(g.copies)}</td><td class="num">${n(g.renames)}</td><td class="num ${g.deletes ? 'bad-text' : ''}">${n(g.deletes)}</td>
          <td class="size">${g.bytes ? bytes(g.bytes) : ''}</td>
        </tr>`).join('')}
      </tbody>
    </table>`;
}

// Steps inside folders like node_modules or target that the pair doesn't exclude yet.
function buildFolderSteps(ops, p) {
  if (!p) return null;
  const excluded = new Set(p.options.exclude.map((x) => x.toLowerCase()));
  const wanted = new Set(BUILD_DIRS.filter((d) => !excluded.has(d)));
  const found = new Map();
  let count = 0;
  for (const o of ops) {
    const hit = o.rel.split('/').find((seg) => wanted.has(seg.toLowerCase()));
    if (hit) { count++; found.set(hit.toLowerCase(), (found.get(hit.toLowerCase()) || 0) + 1); }
  }
  if (count < 100) return null;
  const names = [...found.entries()].sort((a, b) => b[1] - a[1]).map(([n]) => n);
  return { count, names };
}

function renderSkips(skips) {
  return `<ul class="skips">${skips.slice(0, 500).map((s) => `<li><span class="rel">${esc(s.rel)}</span> — <span class="why">${esc(s.note)}</span></li>`).join('')}</ul>`;
}

// ---------- progress & reports ----------
// Copy speed over the last few seconds, from progress samples.
function noteSpeed(pr) {
  const r = S.running;
  const now = performance.now();
  if (!r.samples || r.samplesPair !== pr.pairId || pr.phase !== 'copying' || pr.paused) {
    r.samples = [];
    r.samplesPair = pr.pairId;
    if (pr.phase !== 'copying' || pr.paused) return;
  }
  r.samples.push({ t: now, b: pr.bytesDone });
  while (r.samples.length > 2 && now - r.samples[0].t > 6000) r.samples.shift();
}

function speedLine(pr) {
  const sm = S.running.samples || [];
  if (sm.length < 2 || !pr.bytesTotal) return '';
  const dt = (sm.at(-1).t - sm[0].t) / 1000;
  if (dt < 1.5) return '';
  const rate = (sm.at(-1).b - sm[0].b) / dt;
  if (rate <= 0) return '';
  const left = (pr.bytesTotal - pr.bytesDone) / rate;
  const eta = left < 60 ? 'less than a minute left' : left < 3600 ? `about ${Math.round(left / 60)} min left` : `about ${(left / 3600).toFixed(1)} h left`;
  return `${bytes(rate)}/s · ${eta}`;
}

function renderProgress() {
  const pr = S.running.progress;
  const pair = pr && S.pairs.find((p) => p.id === pr.pairId);
  const multi = S.running.ids.length > 1;
  const paused = !!(pr?.paused || S.running.paused);
  let pct = 0;
  let line = pr?.phase === 'before' ? 'Running the before-sync command…' : pr?.phase === 'after' ? 'Running the after-sync command…' : 'Scanning folders…';
  let indeterminate = true;
  if (pr && pr.phase === 'copying' && pr.total > 0) {
    indeterminate = false;
    pct = pr.bytesTotal > 0 ? (pr.bytesDone / pr.bytesTotal) * 100 : (pr.done / pr.total) * 100;
    line = `${pr.done.toLocaleString()} of ${pr.total.toLocaleString()} steps${pr.bytesTotal ? ` · ${bytes(pr.bytesDone)} of ${bytes(pr.bytesTotal)}` : ''}`;
  }
  const speed = !paused && pr ? speedLine(pr) : '';
  const canPause = pr && pr.phase === 'copying';
  return `<div class="panel progress-panel ${paused ? 'paused' : ''}">
    <div class="top"><b>${multi && pair ? `${esc(pair.name)} (${pr.pairIndex + 1} of ${pr.pairCount})` : paused ? 'Paused' : 'Syncing'}</b><span class="muted">${line}</span></div>
    <div class="bar ${indeterminate ? 'indeterminate' : ''}"><i style="width:${indeterminate ? '' : Math.min(100, pct).toFixed(1) + '%'}"></i></div>
    <div class="current">${paused ? 'Paused. Copying carries on from where it stopped when you resume.' : esc(pr?.current || '')}</div>
    ${speed ? `<div class="muted speed">${esc(speed)}</div>` : ''}
    <div class="progress-actions">
      ${canPause ? `<button class="btn" data-act="${paused ? 'resume' : 'pause'}">${paused ? 'Resume' : 'Pause'}</button>` : ''}
      <button class="btn" data-act="cancel">Cancel</button>
    </div>
  </div>`;
}

function renderReport(r, p) {
  const ok = !r.failure && !r.held && !r.errors.length && !r.cancelled;
  const icon = ok
    ? '<svg viewBox="0 0 16 16" style="color:var(--ok)"><path d="m3.5 8.5 3 3 6-7"/></svg>'
    : '<svg viewBox="0 0 16 16" style="color:var(--danger)"><circle cx="8" cy="8" r="6.5"/><path d="M8 4.8v3.8M8 11v.2"/></svg>';
  if (r.failure) return renderError(r.failure);
  const c = r.counts;
  const secs = (r.duration_ms / 1000).toFixed(1);
  return `<div class="panel report">
    <h3>${icon}${r.cancelled ? 'Cancelled' : ok ? 'Done' : r.held ? 'Only new files were copied' : 'Finished with problems'}</h3>
    <div class="muted" style="color:var(--muted)">${esc(p ? p.last_run?.summary ?? '' : '')} · ${secs}s</div>
    <div class="stats">
      <div class="stat"><b>${c.copied.toLocaleString()}</b><span>copied · ${bytes(r.bytes)}</span></div>
      <div class="stat"><b>${c.renamed.toLocaleString()}</b><span>renamed</span></div>
      <div class="stat"><b>${c.deleted.toLocaleString()}</b><span>deleted</span></div>
      <div class="stat"><b>${(r.errors.length + r.skipped.length).toLocaleString()}</b><span>failed or left alone</span></div>
    </div>
    ${r.held ? `<div class="banner error"><div class="grow"><b>The rest needs your review.</b> ${esc(r.held)}
      <div class="banner-actions"><button class="btn" data-act="preview" ${S.running ? 'disabled' : ''}>Preview what's left</button></div></div></div>` : ''}
    ${inUse(r).length ? `<div class="banner warn"><svg viewBox="0 0 16 16"><path d="M8 1.8 15 14H1z"/><path d="M8 6.3v3.4M8 11.6v.2"/></svg><div class="grow"><b>${inUse(r).length} file${inUse(r).length === 1 ? ' was' : 's were'} open in another program.</b> Twinfold can copy ${inUse(r).length === 1 ? 'it' : 'them'} from a shadow copy of the drive. Windows asks for administrator permission first.
      <div class="banner-actions"><button class="btn" data-act="copy-in-use" ${S.running ? 'disabled' : ''}>Copy files in use as administrator</button></div></div></div>` : ''}
    ${r.errors.length ? `<h4>Failed</h4><ul>${r.errors.slice(0, 200).map((e) => `<li><span class="rel">${esc(e.rel)}</span> — <span class="err">${esc(e.message)}</span></li>`).join('')}</ul>` : ''}
    ${r.skipped.length ? `<h4>Left alone</h4><ul>${r.skipped.slice(0, 200).map((s) => `<li><span class="rel">${esc(s.rel)}</span> — ${esc(s.note)}</li>`).join('')}</ul>` : ''}
    ${r.warnings.length ? `<h4>Warnings</h4><ul>${r.warnings.slice(0, 50).map((w) => `<li>${esc(w)}</li>`).join('')}</ul>` : ''}
  </div>`;
}

const inUse = (r) => (r?.errors || []).filter((e) => e.in_use && e.action === 'copy');

async function copyInUse(p) {
  const v = view(p.id);
  const items = inUse(v.report).map((e) => ({ rel: e.rel, target: e.target }));
  if (!items.length) return;
  S.running = { ids: [p.id], progress: null };
  render();
  try {
    const r = await api.invoke('copy_in_use_as_admin', { id: p.id, items });
    const still = r.errors.length;
    v.report = { ...v.report, errors: v.report.errors.filter((e) => !(e.in_use && e.action === 'copy')).concat(r.errors) };
    toast(r.failure ? r.failure : still ? `Copied ${r.counts.copied}; ${still} still couldn't be copied` : `Copied ${r.counts.copied} file${r.counts.copied === 1 ? '' : 's'} that ${r.counts.copied === 1 ? 'was' : 'were'} in use`);
  } catch (err) {
    toast(String(err));
  }
  S.running = null;
  await loadPairs();
}

function renderRunAll() {
  if (S.running) return `<header class="pair-head"><div class="titles"><h1>Syncing selected pairs</h1></div></header>${renderProgress()}`;
  const reps = S.runAllReports || [];
  return `<header class="pair-head"><div class="titles"><h1>Sync results</h1><div class="sub">${reps.length} folder pair${reps.length === 1 ? '' : 's'}</div></div></header>
    <div class="panel">
      <table class="ops"><colgroup><col style="width:34px"><col style="width:28%"><col><col style="width:80px"></colgroup>
      <tbody>${reps.map((r) => {
        const ok = !r.failure && !r.held && !r.errors.length && !r.cancelled;
        const p = S.pairs.find((x) => x.id === r.pair_id);
        return `<tr><td><span class="dot ${ok ? 'ok' : 'bad'}" style="display:inline-block;margin-top:6px"></span></td>
          <td><button class="link-btn" style="font-weight:600;color:var(--text);padding:0" data-id="${esc(r.pair_id)}">${esc(r.pair_name)}</button></td>
          <td class="why">${esc(p?.last_run?.summary || r.failure || '')}</td>
          <td class="size">${(r.duration_ms / 1000).toFixed(1)}s</td></tr>`;
      }).join('')}</tbody></table>
    </div>`;
}

// ---------- actions ----------
async function doPreview(p) {
  const v = view(p.id);
  v.previewing = true; v.error = null; v.report = null;
  render();
  try {
    v.plan = await api.invoke('preview', { id: p.id });
    v.excluded = new Set(); v.filter = 'all'; v.search = ''; v.limit = PAGE; v.folder = '';
    // A long list is easier to check one folder at a time.
    v.byFolder = v.plan.ops.length > 100;
  } catch (e) {
    v.plan = null; v.error = String(e);
  }
  v.previewing = false;
  render();
}

async function doRun(ids) {
  const approved = {};
  for (const id of ids) {
    const v = view(id);
    const o = S.pairs.find((p) => p.id === id)?.options || {};
    const where = o.archive ? 'into the pair\'s _Twinfold_Archive folder' : o.use_recycle_bin ? 'to the Recycle Bin' : 'away permanently';
    if (v.plan?.change_alert) {
      const plan = v.plan;
      if (!(await confirmBox('Approve unusual changes?', plan.change_alert, 'Approve this run'))) return;
      approved[id] = plan.created_at;
    }
    if (v.plan?.delete_alert) {
      let text = v.plan.delete_alert;
      if (v.excluded.size) {
        // Some steps are unticked, so describe what's left of the delete.
        const d = remainingDelete(v.plan, v.excluded, o.max_delete_percent ?? 25);
        text = d && `This run would delete ${d.count.toLocaleString()} of the ${d.total.toLocaleString()} files on the ${d.side}. Deleted from: ${d.top.map((g) => `${g.name} (${g.deletes.toLocaleString()})`).join(', ')}.`;
      }
      if (text && !(await confirmBox('Run this large delete?', `${text} Deleted files go ${where}.`, 'Run anyway'))) return;
    }
  }
  const excluded = {};
  for (const id of ids) {
    const v = view(id);
    if (v.plan) excluded[id] = [...v.excluded];
    v.error = null; v.report = null;
  }
  S.running = { ids, progress: null };
  S.menuOpen = false;
  render();
  let reports = [];
  try {
    reports = await api.invoke('run', { ids, excluded, approved });
  } catch (e) {
    toast(String(e));
  }
  S.running = null;
  for (const r of reports) {
    const v = view(r.pair_id);
    v.plan = null; v.excluded = new Set();
    if (r.failure) v.error = r.failure; else v.report = r;
  }
  if (ids.length > 1) S.runAllReports = reports;
  await loadPairs();
  if (ids.length > 1) {
    const bad = reports.filter((r) => r.failure || r.held || r.errors.length).length;
    toast(bad ? `${bad} of ${reports.length} pairs had problems` : `All ${reports.length} pairs synced`);
  }
}

// ---------- pair dialog ----------
const form = $('#pairForm');
let editingId = '';

function openPairDialog(p) {
  editingId = p?.id || '';
  $('#pairDialogTitle').textContent = p ? `Edit “${p.name}”` : 'New folder pair';
  const o = { include: [], exclude: [], skip_hidden: false, skip_system: true, skip_read_only: false, compare_contents: false, use_recycle_bin: true, archive: false, archive_keep_days: 30, max_delete_percent: 25, ...(p?.options || {}) };
  form.name.value = p?.name || '';
  form.left.value = p?.left || '';
  form.right.value = p?.right || '';
  form.mode.value = p?.mode || 'synchronize';
  form.include.value = o.include.join('\n');
  form.exclude.value = o.exclude.join('\n');
  for (const k of ['skip_hidden', 'skip_system', 'skip_read_only', 'compare_contents', 'use_recycle_bin', 'archive']) form[k].checked = !!o[k];
  form.profiles.value = (o.profiles || []).join(', ');
  $('#knownProfiles').replaceChildren(...profiles().map(name => new Option(name, name)));
  form.guard_changes.checked = o.guard_changes !== false;
  form.restore_points.checked = !!o.restore_points;
  form.require_ac.checked = !!o.require_ac;
  form.network.value = o.network || '';
  for (const k of ['archive_daily','archive_weekly','archive_monthly','limit_mib','limit_start','limit_end','idle_minutes']) form[k].value = o[k] || 0;
  form.archive_keep_days.value = o.archive_keep_days;
  form.max_delete_percent.value = o.max_delete_percent;
  form.on_conflict.value = o.on_conflict || 'newer';
  form.max_size_mb.value = o.max_size ? Math.round(o.max_size / 1048576) : '';
  form.min_size_kb.value = o.min_size ? Math.round(o.min_size / 1024) : '';
  form.max_age_days.value = o.max_age_days || '';
  form.parallel_copies.value = String([1, 2, 4, 8].includes(o.parallel_copies) ? o.parallel_copies : 4);
  form.copy_in_use.checked = !!o.copy_in_use;
  form.before_run.value = o.before_run || '';
  form.after_run.value = o.after_run || '';
  form.stop_if_before_fails.checked = o.stop_if_before_fails !== false;
  $('#hooksSection').open = !!(o.before_run || o.after_run);
  updateHooksSummary();
  const auto = { on_connect: false, watch: false, watch_delay_secs: 60, ...(p?.auto || {}) };
  form.auto_connect.checked = auto.on_connect;
  form.auto_watch.checked = auto.watch;
  form.auto_delay.value = auto.watch_delay_secs;
  $('#autoSection').open = auto.on_connect || auto.watch || !!(o.network || o.idle_minutes || o.require_ac);
  updateAutoFields();
  form.active.checked = p ? p.active : true;
  const s = { enabled: false, repeat: 'daily', time: '02:00', days: [1, 2, 3, 4, 5], every_hours: 4, wake: false, only_on_ac: false, needs_network: false, ...(p?.schedule || {}) };
  form.sched_ac.checked = !!s.only_on_ac;
  form.sched_net.checked = !!s.needs_network;
  form.sched_enabled.checked = s.enabled;
  form.sched_repeat.value = s.repeat;
  form.sched_time.value = s.time;
  form.sched_every.value = String(s.every_hours);
  form.sched_wake.checked = s.wake;
  for (const box of form.querySelectorAll('[name=sched_day]')) box.checked = s.days.includes(+box.value);
  $('#scheduleSection').open = s.enabled;
  updateScheduleFields();
  updateArchiveFields();
  $('.advanced:not(#scheduleSection):not(#autoSection):not(#hooksSection)').open = !!(o.include.length || o.exclude.length || o.archive || o.limit_mib || o.max_size || o.min_size || o.max_age_days || o.copy_in_use);
  $('#pairError').hidden = true;
  buildCheck++;
  $('#buildHint').hidden = true;
  $('#pairDialog').showModal();
  form.name.focus();
}

const lines = (s) => s.split(/\r?\n|,/).map((x) => x.trim()).filter(Boolean);

function formSchedule() {
  return {
    enabled: form.sched_enabled.checked,
    repeat: form.sched_repeat.value,
    time: form.sched_time.value || '02:00',
    days: [...form.querySelectorAll('[name=sched_day]:checked')].map((b) => +b.value),
    every_hours: +form.sched_every.value,
    wake: form.sched_wake.checked,
    only_on_ac: form.sched_ac.checked,
    needs_network: form.sched_net.checked,
  };
}

function updateAutoFields() {
  $('[data-watch]').hidden = !form.auto_watch.checked;
  const on = [form.auto_connect.checked && 'when the drive is connected', form.auto_watch.checked && 'when files change'].filter(Boolean);
  $('#autoSummary').textContent = on.length ? `· ${on.join(', ')}` : '· off';
}

function updateHooksSummary() {
  const on = [form.before_run.value.trim() && 'before', form.after_run.value.trim() && 'after'].filter(Boolean);
  $('#hooksSummary').textContent = on.length ? `· ${on.join(' and ')} each sync` : '· none';
}

function updateArchiveFields() {
  $('[data-archive]').hidden = !form.archive.checked;
}

// Offers to leave out node_modules and the like while a new pair is being set up.
let buildCheck = 0;
async function checkBuildFolders() {
  const hint = $('#buildHint');
  const turn = ++buildCheck;
  hint.hidden = true;
  if (editingId) return;
  const paths = [form.left.value, form.mode.value === 'synchronize' && form.right.value].filter((x) => x && x.trim());
  const found = new Map();
  for (const path of paths) {
    const list = await api.invoke('find_build_folders', { path: path.trim() }).catch(() => []);
    for (const [name, n] of list) found.set(name, (found.get(name) || 0) + n);
  }
  // The folder changed or the dialog moved on while this was looking.
  if (turn !== buildCheck || !$('#pairDialog').open) return;
  const have = new Set(lines(form.exclude.value).map((x) => x.toLowerCase()));
  const names = [...found.keys()].filter((x) => !have.has(x));
  if (!names.length) return;
  const count = names.reduce((a, x) => a + found.get(x), 0);
  hint.innerHTML = `<div class="grow"><b>Found ${count.toLocaleString()} build or dependency folder${count === 1 ? '' : 's'}</b> (${names.map((x) => `<code>${esc(x)}</code>`).join(', ')}). They can be rebuilt or re-downloaded, so backups usually skip them.
    <div class="banner-actions"><button class="btn" type="button" data-skip-build="${esc(names.join('|'))}">Exclude ${names.length === 1 ? 'it' : 'them'}</button></div></div>`;
  hint.hidden = false;
}

// Adds a preset's patterns to the Exclude box, skipping ones already there.
function addPreset(kind) {
  const have = lines(form.exclude.value);
  const lower = new Set(have.map((x) => x.toLowerCase()));
  const add = (kind === 'build' ? BUILD_DIRS : JUNK_FILES).filter((x) => !lower.has(x.toLowerCase()));
  form.exclude.value = [...have, ...add].join('\n');
  toast(add.length ? `Added ${add.length} pattern${add.length === 1 ? '' : 's'} to Exclude` : 'Those patterns are already there');
}

const clampInt = (v, lo, hi, dflt) => {
  const n = Math.round(+v);
  return Number.isFinite(n) && v !== '' ? Math.min(hi, Math.max(lo, n)) : dflt;
};

function updateScheduleFields() {
  const s = formSchedule();
  $('#schedFields').hidden = !s.enabled;
  for (const el of form.querySelectorAll('[data-for]')) el.hidden = !el.dataset.for.split(' ').includes(s.repeat);
  const timeLabel = form.querySelector('[data-label-hourly]');
  timeLabel.textContent = s.repeat === 'hourly' ? timeLabel.dataset.labelHourly : 'At';
  $('#scheduleSummary').textContent = s.enabled ? `· ${describeSchedule(s)}` : '· off';
}
form.addEventListener('change', (e) => {
  if (e.target.name?.startsWith('sched_')) updateScheduleFields();
  if (e.target.name === 'archive') updateArchiveFields();
  if (['left', 'right', 'mode'].includes(e.target.name)) checkBuildFolders();
  if (e.target.name?.startsWith('auto_')) updateAutoFields();
});
form.addEventListener('input', (e) => {
  if (e.target.name === 'sched_time') updateScheduleFields();
  if (e.target.name === 'before_run' || e.target.name === 'after_run') updateHooksSummary();
});

form.addEventListener('submit', async (e) => {
  if (e.submitter?.value !== 'save') return;
  e.preventDefault();
  const old = S.pairs.find((p) => p.id === editingId);
  const pair = {
    id: editingId,
    name: form.name.value,
    left: form.left.value,
    right: form.right.value,
    mode: form.mode.value,
    active: form.active.checked,
    last_run: old?.last_run ?? null,
    schedule: formSchedule(),
    schedule_since: old?.schedule_since ?? null,
    auto: {
      on_connect: form.auto_connect.checked,
      watch: form.auto_watch.checked,
      watch_delay_secs: clampInt(form.auto_delay.value, 5, 3600, 60),
    },
    options: {
      include: lines(form.include.value),
      exclude: lines(form.exclude.value),
      skip_hidden: form.skip_hidden.checked,
      skip_system: form.skip_system.checked,
      skip_read_only: form.skip_read_only.checked,
      compare_contents: form.compare_contents.checked,
      use_recycle_bin: form.use_recycle_bin.checked,
      profiles: [...new Set(form.profiles.value.split(',').map(s => s.trim()).filter(Boolean))],
      guard_changes: form.guard_changes.checked,
      require_ac: form.require_ac.checked,
      network: form.network.value.trim(),
      idle_minutes: +form.idle_minutes.value,
      limit_mib: +form.limit_mib.value,
      limit_start: +form.limit_start.value,
      limit_end: +form.limit_end.value,
      archive: form.archive.checked,
      restore_points: form.restore_points.checked,
      archive_daily: +form.archive_daily.value,
      archive_weekly: +form.archive_weekly.value,
      archive_monthly: +form.archive_monthly.value,
      archive_keep_days: clampInt(form.archive_keep_days.value, 0, 3650, 30),
      max_delete_percent: clampInt(form.max_delete_percent.value, 0, 100, 25),
      on_conflict: form.on_conflict.value || 'newer',
      max_size: clampInt(form.max_size_mb.value, 0, 1e9, 0) * 1048576,
      min_size: clampInt(form.min_size_kb.value, 0, 1e9, 0) * 1024,
      max_age_days: clampInt(form.max_age_days.value, 0, 36500, 0),
      parallel_copies: +form.parallel_copies.value || 4,
      copy_in_use: form.copy_in_use.checked,
      before_run: form.before_run.value.trim(),
      after_run: form.after_run.value.trim(),
      stop_if_before_fails: form.stop_if_before_fails.checked,
    },
    drives: old?.drives ?? {},
  };
  const btn = $('#pairSave');
  btn.disabled = true;
  try {
    const { pair: saved, warning } = await api.invoke('save_pair', { pair });
    $('#pairDialog').close();
    S.selected = saved.id;
    const v = view(saved.id);
    v.plan = null; v.report = null; v.error = null;
    await loadPairs();
    if (warning) toast(warning);
    else if (saved.schedule.enabled && JSON.stringify(saved.schedule) !== JSON.stringify(old?.schedule)) toast(`Scheduled: ${describeSchedule(saved.schedule)}`);
  } catch (err) {
    const el = $('#pairError');
    el.textContent = String(err);
    el.hidden = false;
  } finally {
    btn.disabled = false;
  }
});

form.addEventListener('click', async (e) => {
  const preset = e.target.closest('[data-preset]')?.dataset.preset;
  if (preset) return addPreset(preset);
  const skip = e.target.closest('[data-skip-build]')?.dataset.skipBuild;
  if (skip) {
    form.exclude.value = [...lines(form.exclude.value), ...skip.split('|')].join('\n');
    $('#buildHint').innerHTML = '<div class="grow">Those folders will be left out. You can change this under Filters and options.</div>';
    return;
  }
  const side = e.target.closest('[data-browse]')?.dataset.browse;
  if (!side) return;
  try {
    const picked = await api.pick();
    if (picked) {
      form[side].value = picked;
      if (!form.name.value && side === 'left') form.name.value = picked.split(/[\\/]/).filter(Boolean).pop() || '';
      checkBuildFolders();
    }
  } catch (err) {
    toast(String(err));
  }
});

// ---------- events ----------
$('#newPair').addEventListener('click', () => openPairDialog(null));
$('#profilePick').addEventListener('change', updateProfileButton);
$('#runProfile').addEventListener('click', async () => {
  const pairs = profilePairs();
  if (!pairs.length || S.running || !(await confirmBox('Run ' + $('#profilePick').value + '?', pairs.map(p => p.name).join(', '), 'Sync profile'))) return;
  S.selected = pairs.length === 1 ? pairs[0].id : 'runall';
  if (pairs.length === 1) view(pairs[0].id).tab = 'sync';
  S.runAllReports = null;
  doRun(pairs.map(p => p.id));
});
$('#runAll').addEventListener('click', () => {
  const ids = S.pairs.filter((p) => p.active).map((p) => p.id);
  if (!ids.length) return;
  S.selected = 'runall';
  S.runAllReports = null;
  doRun(ids);
});
$('#openLog').addEventListener('click', () => api.invoke('open_log').catch((e) => toast(String(e))));

// ---------- settings ----------
const settingsForm = $('#settingsForm');
// Let the browser mock follow normal links. In the app, use the default browser.
$('#about').addEventListener('click', (event) => {
  const link = event.target.closest('a');
  if (!T || !link) return;
  event.preventDefault();
  api.invoke('open_about_link', { url: link.href }).catch((err) => {
    $('#settingsError').textContent = String(err);
    $('#settingsError').hidden = false;
  });
});

$('#openSettings').addEventListener('click', async () => {
  try {
    const s = await api.invoke('get_settings');
    settingsForm.close_to_tray.checked = !!s.close_to_tray;
    settingsForm.start_with_windows.checked = !!s.start_with_windows;
    settingsForm.notify_problems.checked = s.notify_problems !== false;
    settingsForm.notify_success.checked = !!s.notify_success;
    settingsForm.updates.value = s.updates || 'ask';
    settingsForm.stale_days.value = s.stale_days ?? 7;
    settingsForm.low_space_percent.value = s.low_space_percent ?? 10;
    renderVersionInfo();
    const info = await api.invoke('scheduler_info');
    $('#schedulerInfo').innerHTML = `Scheduled tasks run <code>${esc(info.task_exe)}</code>.${info.from_build_folder ? ' This copy of Twinfold runs from a build folder, so the tasks use a separate copy of it that cleaning or rebuilding the project can\'t delete.' : ''}`;
  } catch (e) {
    return toast(String(e));
  }
  $('#settingsError').hidden = true;
  await checkNotifications();
  $('#settingsDialog').showModal();
});
settingsForm.addEventListener('submit', async (e) => {
  if (e.submitter?.value !== 'save') return;
  e.preventDefault();
  try {
    await api.invoke('save_settings', {
      settings: {
        close_to_tray: settingsForm.close_to_tray.checked,
        start_with_windows: settingsForm.start_with_windows.checked,
        notify_problems: settingsForm.notify_problems.checked,
        notify_success: settingsForm.notify_success.checked,
        updates: settingsForm.updates.value,
        stale_days: clampInt(settingsForm.stale_days.value, 0, 365, 7),
        low_space_percent: clampInt(settingsForm.low_space_percent.value, 0, 50, 10),
      },
    });
    $('#settingsDialog').close();
    toast('Settings saved');
    loadHealth();
  } catch (err) {
    $('#settingsError').textContent = String(err);
    $('#settingsError').hidden = false;
  }
});

// ---------- export, import, SyncToy ----------
const importDialog = $('#importDialog');
let synctoy = null; // { path, pairs, chosen: [{ on, name, mode }] } or { error }

$('#exportSettings').addEventListener('click', async () => {
  try {
    const stamp = new Date().toISOString().slice(0, 10);
    const path = await api.saveFile(`Twinfold settings ${stamp}.json`);
    if (!path) return;
    await api.invoke('export_settings', { path });
    toast(`Saved to ${path}`);
  } catch (e) {
    toast(String(e));
  }
});

$('#importSettings').addEventListener('click', async () => {
  let path;
  try {
    path = await api.pickFile('Twinfold settings', ['json']);
  } catch (e) {
    return toast(String(e));
  }
  if (!path) return;
  $('#importTitle').textContent = 'Import settings';
  $('#importBody').innerHTML = `<p>Adds the folder pairs saved in <b>${esc(path.split(/[\\/]/).pop())}</b>. Pairs with the same name as one you already have are skipped, and nothing in your folders changes until you run a pair.</p>
    <label class="toggle"><input type="checkbox" id="importWithSettings"> Also use its settings (notifications, updates, warnings, starting with Windows)</label>`;
  $('#importFoot').innerHTML = '<button class="btn" value="cancel">Cancel</button><button class="btn primary" type="button" data-import="settings">Import</button>';
  importDialog.dataset.path = path;
  importDialog.showModal();
});

async function openSyncToy(path = null) {
  $('#importTitle').textContent = 'Import from SyncToy';
  $('#importBody').innerHTML = '<p>Looking for SyncToy’s folder pairs…</p>';
  $('#importFoot').innerHTML = '<button class="btn" value="cancel">Cancel</button>';
  if (!importDialog.open) importDialog.showModal();
  try {
    const found = await api.invoke('synctoy_find', { path });
    synctoy = found && { ...found, chosen: found.pairs.map((p) => ({ on: true, name: p.name, mode: p.mode })) };
  } catch (e) {
    synctoy = { error: String(e) };
  }
  renderSyncToy();
}

function renderSyncToy() {
  const body = $('#importBody');
  const foot = $('#importFoot');
  const browse = '<button class="btn" type="button" data-import="synctoy-browse">Choose a file…</button>';
  if (!synctoy || synctoy.error) {
    body.innerHTML = synctoy?.error
      ? `<p class="form-error">${esc(synctoy.error)}</p>`
      : '<p>SyncToy’s folder pairs weren’t found on this PC. SyncToy keeps them in <code>SyncToyData.dat</code>, in <code>%LOCALAPPDATA%\\Microsoft\\SyncToy\\2.0</code>. If you copied that file from another PC, choose it.</p>';
    foot.innerHTML = `<button class="btn" value="cancel">Close</button>${browse}`;
    return;
  }
  const n = synctoy.chosen.filter((c) => c.on).length;
  const guessed = synctoy.pairs.some((p) => !p.mode_known);
  const pathLine = (label, v, ok) => `<div>${label}: ${esc(v)}${ok ? '' : ' <span class="missing">(not found on this PC right now)</span>'}</div>`;
  body.innerHTML = `<p>Found ${synctoy.pairs.length} folder pair${synctoy.pairs.length === 1 ? '' : 's'} in <code>${esc(synctoy.path)}</code>. Check each one’s name and action, then import. Nothing is copied until you run a pair, and the first run of each never deletes anything.${guessed ? ' <b>Some actions couldn’t be read, so check them.</b>' : ''}</p>
    <div class="import-list">${synctoy.pairs.map((p, i) => {
      const c = synctoy.chosen[i];
      return `<div class="import-row ${c.on ? '' : 'off'}">
        <input type="checkbox" data-st-on="${i}" ${c.on ? 'checked' : ''} aria-label="Import this pair">
        <div><input type="text" data-st-name="${i}" value="${esc(c.name)}" aria-label="Name">
          <div class="paths">${pathLine('Left', p.left, p.left_exists)}${pathLine('Right', p.right, p.right_exists)}${p.exclude.length ? `<div>Excludes ${esc(p.exclude.join(', '))}</div>` : ''}</div></div>
        <div><select data-st-mode="${i}" aria-label="Action">${Object.entries(MODE).map(([k, m]) => `<option value="${k}" ${c.mode === k ? 'selected' : ''}>${m.label}</option>`).join('')}</select>
          ${p.mode_known ? '' : '<span class="guess">Couldn’t read it; check</span>'}</div>
      </div>`;
    }).join('')}</div>`;
  foot.innerHTML = `<button class="btn" value="cancel">Cancel</button>${browse}<button class="btn primary" type="button" data-import="synctoy" ${n ? '' : 'disabled'}>Import ${n} pair${n === 1 ? '' : 's'}</button>`;
}

$('#importSyncToy').addEventListener('click', () => { $('#settingsDialog').close(); openSyncToy(); });

importDialog.addEventListener('change', (e) => {
  const t = e.target;
  if (!synctoy?.chosen) return;
  if (t.dataset.stOn !== undefined) { synctoy.chosen[+t.dataset.stOn].on = t.checked; renderSyncToy(); }
  if (t.dataset.stMode !== undefined) synctoy.chosen[+t.dataset.stMode].mode = t.value;
});
importDialog.addEventListener('input', (e) => {
  if (synctoy?.chosen && e.target.dataset.stName !== undefined) synctoy.chosen[+e.target.dataset.stName].name = e.target.value;
});

importDialog.addEventListener('click', async (e) => {
  const btn = e.target.closest('[data-import]');
  if (!btn) return;
  const act = btn.dataset.import;
  if (act === 'synctoy-browse') {
    const path = await api.pickFile('SyncToy data', ['dat']).catch(() => null);
    if (path) openSyncToy(path);
    return;
  }
  btn.disabled = true;
  try {
    if (act === 'settings') {
      const r = await api.invoke('import_settings', { path: importDialog.dataset.path, withSettings: $('#importWithSettings').checked });
      importDialog.close();
      $('#settingsDialog').close();
      const parts = [`Added ${r.added.length} folder pair${r.added.length === 1 ? '' : 's'}`];
      if (r.skipped.length) parts.push(`skipped ${r.skipped.join(', ')} (already here)`);
      if (r.settings) parts.push('settings imported');
      toast(parts.join('; ') + (r.warnings.length ? `. ${r.warnings.join(' ')}` : ''));
      if (r.added[0]) S.selected = r.added[0].id;
    } else if (act === 'synctoy') {
      const pairs = synctoy.pairs.map((p, i) => ({ ...p, ...synctoy.chosen[i] })).filter((p) => p.on)
        .map((p) => ({ name: p.name, left: p.left, right: p.right, mode: p.mode, active: p.active, include: p.include, exclude: p.exclude }));
      const added = await api.invoke('import_synctoy', { pairs });
      importDialog.close();
      toast(`Imported ${added.length} folder pair${added.length === 1 ? '' : 's'} from SyncToy. Preview each one before its first run.`);
      if (added[0]) S.selected = added[0].id;
    }
    await loadPairs();
  } catch (err) {
    toast(String(err));
    btn.disabled = false;
  }
});

// ---------- updates ----------
let updateStatus = null;
let updateProgress = null;   // { downloaded, total } while downloading
let updateDismissed = '';    // version hidden with "Later" this session

function renderUpdateCard() {
  const card = $('#updateCard');
  const u = updateStatus;
  const a = u?.available;
  if (!a || updateDismissed === a.version) { card.hidden = true; return; }
  card.hidden = false;
  const pct = updateProgress?.total ? Math.round((updateProgress.downloaded / updateProgress.total) * 100) : null;
  const notes = a.notes ? `<details><summary>What's new</summary><div class="notes">${notesHtml(a.notes)}</div></details>` : '';
  if (u.cannot_install) {
    card.innerHTML = `<b>Twinfold ${esc(a.version)} is available</b><small>${esc(u.cannot_install)}</small>${notes}`;
    return;
  }
  const working = u.working || updateProgress;
  card.innerHTML = `<b>Twinfold ${esc(a.version)} is available</b>
    <small>You have ${esc(u.current)}. ${u.downloaded ? 'It\'s downloaded and ready.' : ''} Updating restarts Twinfold; your folder pairs and schedules stay as they are.</small>
    ${notes}
    ${working && pct !== null ? `<div class="bar"><i style="width:${pct}%"></i></div><small>Downloading… ${pct}%</small>` : ''}
    <div class="update-actions">
      <button class="btn primary" type="button" data-update="install" ${working || S.running ? 'disabled' : ''}>${working ? 'Updating…' : 'Update now'}</button>
      <button class="link-btn" type="button" data-update="later">Later</button>
    </div>`;
}

function setUpdateStatus(s) {
  updateStatus = s;
  if (!s.working) updateProgress = null;
  renderUpdateCard();
  renderVersionInfo();
}

function renderVersionInfo() {
  const el = $('#versionInfo');
  const u = updateStatus;
  if (!el || !u) return;
  const checked = u.last_checked ? ` Last checked ${ago(u.last_checked)}.` : '';
  el.textContent = u.error ? `Twinfold ${u.current}. ${u.error}`
    : u.available ? `Twinfold ${u.current}. Version ${u.available.version} is available.`
    : `Twinfold ${u.current}.${u.last_checked ? ' You have the latest version.' : ''}${checked}`;
}

$('#updateCard').addEventListener('click', async (e) => {
  const act = e.target.closest('[data-update]')?.dataset.update;
  if (act === 'later') { updateDismissed = updateStatus?.available?.version || ''; return renderUpdateCard(); }
  if (act !== 'install') return;
  updateProgress = { downloaded: 0, total: null };
  renderUpdateCard();
  try {
    await api.invoke('install_update'); // on success Twinfold closes and the installer takes over
  } catch (err) {
    updateProgress = null;
    toast(String(err));
    setUpdateStatus(await api.invoke('update_status'));
  }
});

$('#checkUpdates').addEventListener('click', async () => {
  $('#versionInfo').textContent = 'Checking…';
  try {
    const s = await api.invoke('check_for_update');
    updateDismissed = '';
    setUpdateStatus(s);
  } catch (err) {
    setUpdateStatus(await api.invoke('update_status'));
  }
});

api.listen('update-status', (ev) => setUpdateStatus(ev.payload));
api.listen('update-progress', (ev) => { updateProgress = ev.payload; renderUpdateCard(); });
api.invoke('update_status').then(setUpdateStatus).catch(() => {});

// Release notes are a "- change" line per change; shown as a list.
function notesHtml(text) {
  let html = '', list = false;
  for (const raw of String(text).split(/\r?\n/)) {
    const line = raw.trim();
    if (!line) continue;
    const item = /^[-*•]\s+(.*)$/.exec(line);
    if (item && !list) { html += '<ul>'; list = true; }
    if (!item && list) { html += '</ul>'; list = false; }
    html += item ? `<li>${esc(item[1])}</li>` : `<p>${esc(line.replace(/\*\*/g, ''))}</p>`;
  }
  return list ? html + '</ul>' : html;
}

// Release notes in a dialog: saved with the update, or fetched from that release.
async function showReleaseNotes(version) {
  const d = $('#notesDialog');
  $('#notesTitle').textContent = version ? `What's new in Twinfold ${version}` : "What's new in Twinfold";
  $('#notesBody').innerHTML = '<p>Loading…</p>';
  if (!d.open) d.showModal();
  try {
    const r = await api.invoke('release_notes', { version: version || null });
    $('#notesTitle').textContent = `What's new in Twinfold ${r.version}`;
    $('#notesBody').innerHTML = r.notes ? notesHtml(r.notes) : '<p>This version has no release notes.</p>';
  } catch (err) {
    $('#notesBody').innerHTML = `<p>${esc(String(err))}</p>`;
  }
}
$('#showNotes').addEventListener('click', () => showReleaseNotes(null));

// "What's new", once, after Twinfold has updated itself.
function renderWhatsNew(w) {
  const card = $('#whatsNewCard');
  if (!w) { card.hidden = true; return; }
  card.hidden = false;
  card.innerHTML = `<b>Updated to Twinfold ${esc(w.version)}</b>
    ${w.notes ? `<details open><summary>What's new</summary><div class="notes">${notesHtml(w.notes)}</div></details>`
      : '<small>Your folder pairs and schedules are as you left them.</small>'}
    <div class="update-actions">
      <button class="btn" type="button" data-whatsnew="ok">OK</button>
      <button class="link-btn" type="button" data-whatsnew="notes" data-version="${esc(w.version)}">Release notes</button>
    </div>`;
}
$('#whatsNewCard').addEventListener('click', (e) => {
  const btn = e.target.closest('[data-whatsnew]');
  if (!btn) return;
  if (btn.dataset.whatsnew === 'notes') {
    showReleaseNotes(btn.dataset.version);
    return;
  }
  api.invoke('dismiss_whats_new').catch(() => {});
  renderWhatsNew(null);
});
api.invoke('whats_new').then(renderWhatsNew).catch(() => {});

// Windows drops blocked notifications without an error, so Settings has to say so.
async function checkNotifications() {
  const why = await api.invoke('notifications_blocked').catch(() => null);
  $('#notifyBlocked').hidden = !why;
  $('#notifyBlockedWhy').textContent = why || '';
  return why;
}
$('#openNotifySettings').addEventListener('click', () => api.invoke('open_notification_settings').catch((e) => toast(String(e))));
// Back from Windows Settings: they may be on now.
window.addEventListener('focus', () => { if ($('#settingsDialog').open) checkNotifications(); });

$('#testNotify').addEventListener('click', async () => {
  // The warning above the button explains it.
  if (await checkNotifications()) return $('#notifyBlocked').scrollIntoView({ block: 'nearest' });
  api.invoke('test_notification').then(() => toast('Sent. If nothing appeared, check Windows Settings → System → Notifications.')).catch((e) => toast(String(e)));
});

// Scheduled runs happen in a separate process; pick up their results.
function watchForResult(id, before) {
  let tries = 0;
  const timer = setInterval(async () => {
    tries++;
    if (S.running) return;
    await loadPairs();
    const p = S.pairs.find((x) => x.id === id);
    if ((p && p.last_run?.at !== before) || tries > 600) clearInterval(timer);
  }, 2000);
}
window.addEventListener('focus', () => { if (!S.running) loadPairs(); });
api.listen('tray-run-all', () => { if (!S.running) $('#runAll').click(); });
api.listen('health', (ev) => setHealth(ev.payload));

$('#pairList').addEventListener('click', (e) => {
  const id = e.target.closest('[data-id]')?.dataset.id;
  if (!id) return;
  S.selected = id;
  S.menuOpen = false;
  render();
});

const main = $('#main');
main.addEventListener('click', async (e) => {
  const p = current();
  const jump = e.target.closest('[data-id]');
  if (jump && S.selected === 'runall') { S.selected = jump.dataset.id; return render(); }
  const go = e.target.closest('[data-goto]')?.dataset.goto;
  if (go) { S.selected = go; S.menuOpen = false; return render(); }

  const filter = e.target.closest('[data-filter]')?.dataset.filter;
  if (filter && p) { const v = view(p.id); v.filter = filter; v.limit = PAGE; return render(); }

  const folder = e.target.closest('[data-folder]')?.dataset.folder;
  if (folder !== undefined && p) { const v = view(p.id); v.folder = folder; v.limit = PAGE; return render(); }

  const act = e.target.closest('[data-act]')?.dataset.act;
  if (!act) {
    if (S.menuOpen) { S.menuOpen = false; render(); }
    return;
  }
  if (act !== 'menu') S.menuOpen = false;
  switch (act) {
    case 'new': return openPairDialog(null);
    case 'edit': return p && openPairDialog(p);
    case 'menu': S.menuOpen = !S.menuOpen; return render();
    case 'open': return api.invoke('open_folder', { path: e.target.closest('[data-path]').dataset.path }).catch((err) => toast(String(err)));
    case 'preview': return p && doPreview(p);
    case 'run': return p && doRun([p.id]);
    case 'cancel': return api.invoke('cancel');
    case 'pause':
    case 'resume':
      if (!S.running) return;
      S.running.paused = act === 'pause';
      await api.invoke('pause', { on: S.running.paused }).catch((err) => toast(String(err)));
      if (S.running.progress) S.running.progress.paused = S.running.paused;
      return render();
    case 'copy-in-use': return p && copyInUse(p);
    case 'tab-sync':
    case 'tab-history':
    case 'tab-restore': {
      const v = view(p.id);
      v.tab = act.slice(4);
      render();
      if (v.tab === 'history') loadHistory(p.id);
      if (v.tab === 'restore') loadArchive(p.id);
      return;
    }
    case 'verify': {
      const pair = S.pairs.find((x) => x.id === (e.target.closest('[data-pair]')?.dataset.pair || p?.id));
      if (pair) { if (!e.target.closest('[data-pair]')) render(); openVerify(pair); }
      return;
    }
    case 'refresh-overview': loadHealth(); return loadOverview();
    case 'recover': return recoverPoint(p);
    case 'restore':
    case 'restore-to':
      return p && doRestore(p, +e.target.closest('[data-i]').dataset.i, act === 'restore-to');
    case 'more-archive': { const v = view(p.id); v.archiveLimit += 100; return render(); }
    case 'repair':
      try {
        const exe = await api.invoke('repair_schedule', { id: p.id });
        toast(`Schedule repaired. It now runs ${exe}. Use Run now to catch up.`);
        await loadHealth();
      } catch (err) {
        toast(String(err));
      }
      return;
    case 'exclude-build': {
      const names = e.target.closest('[data-names]').dataset.names.split('|');
      const have = new Set(p.options.exclude.map((x) => x.toLowerCase()));
      const pair = { ...p, options: { ...p.options, exclude: [...p.options.exclude, ...names.filter((n) => !have.has(n))] } };
      try {
        await api.invoke('save_pair', { pair });
        await loadPairs();
        toast(`Excluded ${names.join(', ')}`);
        return doPreview(current());
      } catch (err) {
        return toast(String(err));
      }
    }
    case 'test-schedule':
      render();
      try {
        await api.invoke('run_scheduled_now', { id: p.id });
        toast('Task Scheduler started the sync in the background. The result shows here when it finishes.');
        watchForResult(p.id, p.last_run?.at);
      } catch (err) {
        toast(String(err));
      }
      return;
    case 'by-folder':
    case 'by-step': { const v = view(p.id); v.byFolder = act === 'by-folder'; v.limit = PAGE; return render(); }
    case 'more': { const v = view(p.id); v.limit += PAGE; return render(); }
    case 'forget':
      render();
      if (p && await confirmBox('Forget sync history?', `Twinfold will treat the next run of “${p.name}” like a first run: it merges both folders and deletes nothing. Use this after restoring a backup or moving the folders somewhere new. (A drive that comes back under another letter is followed automatically.)`, 'Forget history')) {
        await api.invoke('reset_history', { id: p.id }).catch((err) => toast(String(err)));
        Object.assign(view(p.id), { plan: null, report: null, error: null });
        toast('Sync history forgotten');
        render();
      }
      return;
    case 'delete':
      render();
      if (p && await confirmBox(`Delete “${p.name}”?`, 'This removes the folder pair from Twinfold. Your files in both folders stay exactly where they are.', 'Delete pair')) {
        await api.invoke('delete_pair', { id: p.id }).catch((err) => toast(String(err)));
        delete S.views[p.id];
        S.selected = null;
        await loadPairs();
      }
      return;
  }
});

main.addEventListener('mouseover', (e) => showHistoryTip(e.target.closest('.hbar')));
main.addEventListener('mouseleave', () => showHistoryTip(null));

main.addEventListener('change', (e) => {
  const p = current();
  if (!p) return;
  const v = view(p.id);
  if (e.target.dataset.choice !== undefined) {
    const opId = +e.target.dataset.choice;
    api.invoke('choose_conflict', { id: p.id, opId, choice: e.target.value })
      .then((op) => { const i = v.plan.ops.findIndex((o) => o.id === opId); if (i >= 0) v.plan.ops[i] = op; render(); })
      .catch((err) => { toast(String(err)); render(); });
    return;
  }
  if (e.target.id === 'toggleAll') {
    for (const o of visibleOps(v)) e.target.checked ? v.excluded.delete(o.id) : v.excluded.add(o.id);
    return render();
  }
  if (e.target.dataset.group !== undefined) {
    const g = groupByFolder(visibleOps(v), v.excluded, v.folder).find((x) => x.key === e.target.dataset.group);
    for (const id of g?.ids || []) e.target.checked ? v.excluded.delete(id) : v.excluded.add(id);
    return render();
  }
  const id = e.target.dataset.op;
  if (id !== undefined) {
    e.target.checked ? v.excluded.delete(+id) : v.excluded.add(+id);
    render();
  }
});

main.addEventListener('input', (e) => {
  if (e.target.id === 'archiveSearch') {
    const v = view(current().id);
    v.archiveQuery = e.target.value;
    v.archiveLimit = 100;
    const pos = e.target.selectionStart;
    render();
    const box = $('#archiveSearch');
    box.focus();
    box.setSelectionRange(pos, pos);
    return;
  }
  if (e.target.id !== 'opSearch') return;
  const v = view(current().id);
  v.search = e.target.value;
  v.limit = PAGE;
  const pos = e.target.selectionStart;
  render();
  const box = $('#opSearch');
  box.focus();
  box.setSelectionRange(pos, pos);
});

document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && S.menuOpen) { S.menuOpen = false; render(); }
  if (e.key === 'F5' && current() && !S.running) { e.preventDefault(); doPreview(current()); }
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'n' && !S.running) { e.preventDefault(); openPairDialog(null); }
});

api.listen('progress', (ev) => {
  if (!S.running) return;
  S.running.progress = ev.payload;
  noteSpeed(ev.payload);
  // Repaint just the bits that change, not the whole page.
  const sel = S.selected;
  if (sel === 'runall' || S.running.ids.includes(sel)) {
    const panel = $('.progress-panel');
    if (panel) panel.outerHTML = renderProgress();
    else render();
  }
  renderSidebar();
});

// ---------- overview ----------
async function loadOverview() {
  try {
    S.overview = await api.invoke('overview');
  } catch (e) {
    S.overview = { error: String(e) };
  }
  if (S.selected === 'overview' && !S.running) render();
  renderOverviewButton();
}

function renderOverviewButton() {
  const btn = $('#overviewBtn');
  btn.classList.toggle('selected', S.selected === 'overview');
  const bad = countAttention(S.pairs, S.health);
  $('#overviewDot').className = `dot ${bad ? 'warn' : S.pairs.length ? 'ok' : ''}`;
  $('#overviewMeta').textContent = !S.pairs.length ? 'Every pair at a glance' : bad ? `${bad} need${bad === 1 ? 's' : ''} attention` : 'Everything looks fine';
}

function spaceBar(d) {
  if (!d.available || !d.space) return `<div class="space"><span class="muted">${d.available ? 'Free space unknown' : 'Not connected'}</span></div>`;
  const used = 1 - d.space.free / d.space.total;
  const low = d.space.free / d.space.total < 0.1;
  return `<div class="space ${low ? 'low' : ''}">
    <div class="space-bar" role="img" aria-label="${Math.round(used * 100)}% used"><i style="width:${(used * 100).toFixed(1)}%"></i></div>
    <span>${bytes(d.space.free)} free of ${bytes(d.space.total)}</span>
  </div>`;
}

function renderOverview() {
  if (!S.pairs.length) return renderEmpty();
  const o = S.overview;
  if (o?.error) return renderError(o.error);
  const byId = Object.fromEntries((Array.isArray(o) ? o : []).map((x) => [x.pair_id, x]));
  const bad = countAttention(S.pairs, S.health);
  const cards = S.pairs.map((p) => {
    const x = byId[p.id];
    const h = S.health[p.id];
    const busy = S.autoRun === p.id || (S.running && S.running.ids.includes(p.id));
    const state = busy ? ['busy', 'Syncing…'] : needsAttention(h) ? ['warn', 'Needs attention'] : !p.last_run ? ['', 'Never run'] : p.last_run.ok ? ['ok', 'OK'] : ['bad', 'Last run had problems'];
    const auto = [p.schedule?.enabled && describeSchedule(p.schedule), p.auto?.on_connect && 'When the drive is connected', p.auto?.watch && 'Real-time'].filter(Boolean);
    const issues = [h?.overdue && `Missed ${h.overdue.missed} scheduled run${h.overdue.missed === 1 ? '' : 's'}`, h?.problem, ...(h?.warnings || []), !busy && lastRunFailed(p) && p.last_run.summary].filter(Boolean);
    const dest = x?.size ? x.size[p.mode === 'synchronize' ? 0 : 1] : null;
    return `<article class="ov-card ${state[0]}">
      <header>
        <span class="glyph ${p.mode}">${MODE[p.mode].glyph}</span>
        <button class="ov-name link-btn" data-goto="${esc(p.id)}">${esc(p.name)}</button>
        <span class="pill ${state[0]}">${state[1]}</span>
      </header>
      ${issues.length ? `<ul class="ov-issues">${issues.map((i) => `<li>${esc(i)}</li>`).join('')}</ul>` : ''}
      <dl class="ov-facts">
        <div><dt>Last successful sync</dt><dd>${x ? (x.last_success ? esc(ago(x.last_success)) : 'Never') : '…'}</dd></div>
        <div><dt>Backed up</dt><dd>${dest ? `${bytes(dest.bytes)} · ${dest.files.toLocaleString()} files` : x ? 'Not yet' : '…'}</dd></div>
        <div><dt>Last 30 days</dt><dd>${x ? `${x.runs_30_days} run${x.runs_30_days === 1 ? '' : 's'}${x.failed_30_days ? `, <span class="bad-text">${x.failed_30_days} with problems</span>` : ''}` : '…'}</dd></div>
        <div><dt>Contents checked</dt><dd>${x?.verify ? `<span class="${x.verify.ok ? '' : 'bad-text'}">${esc(ago(x.verify.finished_at))}${x.verify.ok ? '' : ': problems found'}</span>` : 'Never'} · <button class="link-btn" data-act="verify" data-pair="${esc(p.id)}" ${S.running ? 'disabled' : ''}>Check now</button></dd></div>
      </dl>
      ${x ? x.destinations.map((d) => `<div class="ov-dest"><div class="ov-root" title="${esc(d.root)}">${esc(d.root)}</div>${spaceBar(d)}${d.forecast ? `<div class="hint">${esc(d.forecast)}</div>` : ''}</div>`).join('') : ''}
      <footer>${auto.length ? auto.map((a) => `<span class="badge">${esc(a)}</span>`).join('') : '<span class="muted">Runs when you start it</span>'}</footer>
    </article>`;
  }).join('');
  return `<header class="pair-head">
      <div class="titles"><h1>Overview</h1>
        <div class="sub">${S.pairs.length} folder pair${S.pairs.length === 1 ? '' : 's'} · ${bad ? `${bad} need${bad === 1 ? 's' : ''} attention` : 'everything looks fine'}</div></div>
      <div class="head-actions"><button class="btn" data-act="refresh-overview">Refresh</button></div>
    </header>
    <section class="ov-grid">${cards}</section>`;
}

// ---------- restore ----------
async function loadArchive(id) {
  try {
    const [archive, points] = await Promise.all([api.invoke('list_archive', { id }), T ? api.invoke('list_points', { id }) : []]);
    view(id).archive = { ...archive, points };
  } catch (e) {
    view(id).archive = { files: [], truncated: false, error: String(e) };
  }
  if (S.selected === id && !S.running) render();
}

// Echo and Contribute restore into the left folder, so the next run backs the file up again.
const restoreSide = (p, f) => (p.mode === 'synchronize' ? f.side : 'left');

function renderRestore(p, v) {
  const points = v.archive?.points || [];
  const content = renderVersions(p, v);
  if (!points.length && !(p.options.archive && p.options.restore_points)) return content;
  return `<section class="panel pad point-card">
    <strong>Folder restore points</strong>
    <p class="hint">Recover the included files as they were before a sync. Both current folders stay untouched.</p>
    ${points.length ? `<div class="inline-field"><select id="pointPick" aria-label="Restore point">${points.map((point,i) =>
      `<option value="${i}">${esc(fmtWhen(point.at))} · ${esc(point.side)} folder</option>`).join('')}</select>
      <button class="btn" data-act="recover" ${v.recovering || S.running ? 'disabled' : ''}>${v.recovering ? 'Restoring…' : 'Restore to new folder…'}</button></div>` : '<small>Points appear after the next sync that changes a folder.</small>'}
    ${v.recovery ? `<p class="hint">${esc(v.recovery)}</p>` : ''}
  </section>` + content;
}

async function recoverPoint(p) {
  const v = view(p.id);
  const point = v.archive.points[+$('#pointPick').value];
  const parent = await api.pick().catch(() => null);
  if (!parent || !point) return;
  v.recovering = true;
  v.recovery = '';
  render();
  try {
    const path = await api.invoke('recover_point', { id: p.id, side: point.side, version: point.version, parent });
    v.recovery = 'Recovered to ' + path;
  } catch (e) { v.recovery = String(e); }
  v.recovering = false;
  render();
}

function renderVersions(p, v) {
  const a = v.archive;
  const off = !p.options.archive ? `<div class="banner info"><svg viewBox="0 0 16 16"><circle cx="8" cy="8" r="6.5"/><path d="M8 7.2V11M8 5v.2"/></svg><div class="grow"><b>Keep old versions is off for this pair.</b> Replaced and deleted files ${p.options.use_recycle_bin ? 'go to the Recycle Bin, where you can restore them from' : 'are deleted for good'}. Turn it on to keep every version in a dated archive you can restore from here, including on USB and network drives.
    <div class="banner-actions"><button class="btn" data-act="edit">Turn it on in the pair's options</button></div></div></div>` : '';
  if (!a) return `${off}<div class="panel pad muted">Looking in the archive…</div>`;
  if (a.error) return off + renderError(a.error);
  if (!a.files.length) return `${off}<div class="empty small"><h2>Nothing archived yet</h2><p>When a run replaces or deletes a file, the old version shows up here, ready to restore.</p></div>`;
  const q = v.archiveQuery.trim().toLowerCase();
  const groups = new Map();
  a.files.forEach((f, i) => {
    if (q && !f.rel.toLowerCase().includes(q)) return;
    const key = `${f.side}|${f.rel.toLowerCase()}`;
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(i);
  });
  const list = [...groups.values()];
  const shown = list.slice(0, v.archiveLimit);
  const dest = (f) => (restoreSide(p, f) === f.side ? `back on the ${f.side}` : 'back into the left folder');
  return `${off}
  <div class="panel">
    <div class="toolbar">
      <input type="search" id="archiveSearch" placeholder="Find a file…" value="${esc(v.archiveQuery)}" spellcheck="false">
      <span class="sel">${groups.size.toLocaleString()} file${groups.size === 1 ? '' : 's'} · ${a.files.length.toLocaleString()} version${a.files.length === 1 ? '' : 's'}${a.truncated ? ' (the first 50,000)' : ''}</span>
    </div>
    <div class="restore-list">
      ${shown.map((idx) => {
        const first = a.files[idx[0]];
        return `<section class="rgroup">
          <div class="rhead"><span class="rel">${esc(first.rel)}</span><span class="tag">${first.side}</span><span class="muted">${idx.length} version${idx.length === 1 ? '' : 's'}</span></div>
          ${idx.map((i) => {
            const f = a.files[i];
            return `<div class="rrow">
              <span class="when">${esc(fmtWhen(f.archived_at))}</span>
              <span class="muted">edited ${esc(fmtWhen(new Date(f.mtime).toISOString()))}</span>
              <span class="size">${bytes(f.size)}</span>
              <span class="ractions">
                <button class="btn small" data-act="restore" data-i="${i}" title="Put this version ${dest(f)}">Restore</button>
                <button class="link-btn" data-act="restore-to" data-i="${i}">Save a copy…</button>
              </span>
            </div>`;
          }).join('')}
        </section>`;
      }).join('')}
      ${!shown.length ? '<div class="more">Nothing matches.</div>' : ''}
      ${list.length > shown.length ? `<div class="more">Showing ${shown.length} of ${list.length.toLocaleString()} files · <button class="link-btn" data-act="more-archive">Show more</button></div>` : ''}
    </div>
  </div>
  <p class="hint">Restoring never loses anything: if there's a file in the way, it's archived first. ${p.mode === 'synchronize' ? 'The next run copies the restored file to the other side.' : 'Files go back into the left folder, and the next run copies them to the backup again.'}</p>`;
}

async function doRestore(p, i, toFolder) {
  const v = view(p.id);
  const f = v.archive.files[i];
  const name = f.rel.split('/').pop();
  const toSide = restoreSide(p, f);
  let folder = null;
  if (toFolder) {
    folder = await api.pick().catch(() => null);
    if (!folder) return;
  } else {
    const root = toSide === 'left' ? p.left : p.right;
    const ok = await confirmBox(`Restore “${name}”?`, `The version archived on ${fmtWhen(f.archived_at)} goes back to ${root}\\${f.rel.replaceAll('/', '\\')}. If there's a file there now, it's moved to the archive first.`, 'Restore');
    if (!ok) return;
  }
  try {
    const to = await api.invoke('restore_version', { id: p.id, side: f.side, version: f.version, rel: f.rel, toSide, toFolder: folder });
    toast(`Restored to ${to}`);
    loadArchive(p.id);
  } catch (e) {
    toast(String(e));
  }
}

// ---------- conflicts ----------
function conflictCell(o, mode) {
  const c = o.conflict;
  const when = (s) => new Date(s.mtime).toLocaleString([], { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
  const newer = c.left.mtime >= c.right.mtime ? 'left' : 'right';
  const side = (name, s) => `<span class="cv ${newer === name ? 'newer' : ''}"><b>${name === 'left' ? 'Left' : 'Right'}</b> ${bytes(s.size)}, ${esc(when(s))}${newer === name ? ' · newer' : ''}</span>`;
  const sync = mode === 'synchronize';
  const opts = [
    ['undecided', 'Decide later'],
    ['left', sync ? 'Keep the left copy' : 'Use the left copy'],
    ['right', 'Keep the right copy'],
    ['both', 'Keep both'],
  ];
  return `<div class="conflict-cell">
    <span class="conflict">${c.choice === 'undecided' ? 'Changed on both sides' : 'Conflict'}</span>
    <div class="cvs">${side('left', c.left)}${side('right', c.right)}</div>
    <select data-choice="${o.id}" aria-label="Which copy to keep">${opts.map(([v, l]) => `<option value="${v}" ${c.choice === v ? 'selected' : ''}>${l}</option>`).join('')}</select>
  </div>`;
}

// ---------- verify ----------
let verifyState = null;

async function openVerify(p) {
  verifyState = { id: p.id, name: p.name, mode: p.mode, running: true, progress: null, report: null, error: null, repair: null };
  renderVerify();
  $('#verifyDialog').showModal();
  try {
    verifyState.report = await api.invoke('verify_pair', { id: p.id });
  } catch (e) {
    verifyState.error = String(e);
  }
  verifyState.running = false;
  renderVerify();
  if (S.selected === 'overview') loadOverview();
}

function renderVerify() {
  const s = verifyState;
  if (!s) return;
  $('#verifyTitle').textContent = `Check “${s.name}”`;
  const body = $('#verifyBody');
  const foot = $('#verifyFoot');
  if (s.running) {
    const pr = s.progress;
    const pct = pr?.bytes_total ? Math.round((pr.bytes_done / pr.bytes_total) * 100) : 0;
    body.innerHTML = `<p>Reading every file on both sides and comparing them byte for byte. This catches corruption and failing drives that dates and sizes can't. Large backups take a while.</p>
      <div class="bar"><i style="width:${pct}%"></i></div>
      <p class="muted small">${pr ? `${pr.files_done.toLocaleString()} of ${pr.files_total.toLocaleString()} files · ${bytes(pr.bytes_done)} of ${bytes(pr.bytes_total)}` : 'Scanning both folders…'}</p>
      ${pr?.current ? `<p class="muted small ellipsis">${esc(pr.current)}</p>` : ''}`;
    foot.innerHTML = '<button class="btn" type="button" data-v="cancel">Stop</button>';
    return;
  }
  if (s.error) {
    body.innerHTML = `<p class="form-error">${esc(s.error)}</p>`;
    foot.innerHTML = '<button class="btn primary" value="close">Close</button>';
    return;
  }
  const r = s.report;
  const pending = r.pending ? `<p class="muted">${r.pending.toLocaleString()} file${r.pending === 1 ? '' : 's'} differ in size or date, so the next run syncs them anyway; they weren't checked.</p>` : '';
  if (r.cancelled) {
    body.innerHTML = `<p>Stopped after checking ${r.checked.toLocaleString()} files. Nothing was saved.</p>`;
  } else if (!r.different.length && !r.unreadable.length) {
    body.innerHTML = s.repair
      ? `<div class="banner ok"><svg viewBox="0 0 16 16"><path d="m3.5 8.5 3 3 6-7"/></svg><div class="grow"><b>Repaired.</b> ${esc(s.repair)}</div></div>`
      : `<div class="banner ok"><svg viewBox="0 0 16 16"><path d="m3.5 8.5 3 3 6-7"/></svg><div class="grow"><b>Everything matches.</b> ${r.checked.toLocaleString()} files (${bytes(r.bytes)}) are identical on both sides.</div></div>${pending}`;
  } else {
    body.innerHTML = `${r.different.length ? `<div class="banner error"><svg viewBox="0 0 16 16"><path d="M8 1.8 15 14H1z"/><path d="M8 6.3v3.4M8 11.6v.2"/></svg><div class="grow"><b>${r.different.length.toLocaleString()} file${r.different.length === 1 ? ' doesn\'t' : 's don\'t'} match</b>, even though the size and date do. One copy is damaged.
      <ul class="file-list">${r.different.slice(0, 50).map((x) => `<li>${esc(x)}</li>`).join('')}${r.different.length > 50 ? `<li>…and ${r.different.length - 50} more</li>` : ''}</ul></div></div>` : ''}
      ${r.unreadable.length ? `<div class="banner warn"><svg viewBox="0 0 16 16"><path d="M8 1.8 15 14H1z"/><path d="M8 6.3v3.4M8 11.6v.2"/></svg><div class="grow"><b>${r.unreadable.length} file${r.unreadable.length === 1 ? '' : 's'} couldn't be read</b>, which can mean a failing drive.<ul class="file-list">${r.unreadable.slice(0, 20).map((x) => `<li>${esc(x)}</li>`).join('')}</ul></div></div>` : ''}
      <p class="muted">${r.checked.toLocaleString()} files checked (${bytes(r.bytes)}).</p>${pending}
      ${s.repair ? `<p>${esc(s.repair)}</p>` : ''}`;
  }
  const fix = r.different.length && !r.cancelled;
  foot.innerHTML = `${fix ? `<button class="btn" type="button" data-v="left">Copy the left versions over the right</button>` : ''}
    ${fix && s.mode === 'synchronize' ? `<button class="btn" type="button" data-v="right">Copy the right versions over the left</button>` : ''}
    <button class="btn primary" value="close">Close</button>`;
}

$('#verifyFoot').addEventListener('click', async (e) => {
  const act = e.target.closest('[data-v]')?.dataset.v;
  if (!act || !verifyState) return;
  if (act === 'cancel') return api.invoke('cancel');
  const s = verifyState;
  const from = act;
  const ok = await confirmBox('Replace the damaged copies?', `The ${from} versions of ${s.report.different.length} file${s.report.different.length === 1 ? '' : 's'} are copied over the ${other(from)} ones. Only choose this if you know the ${from} side is the good one.${S.pairs.find((p) => p.id === s.id)?.options.archive ? ' The replaced copies go to the archive.' : ''}`, 'Copy them');
  if (!ok) return;
  try {
    const r = await api.invoke('repair_pair', { id: s.id, rels: s.report.different, from });
    s.repair = r.errors.length || r.failure ? `Some files couldn't be copied: ${r.failure || r.errors.map((x) => x.rel).join(', ')}` : `Copied ${r.counts.copied} file${r.counts.copied === 1 ? '' : 's'} from the ${from}. Check again to confirm.`;
    if (!r.errors.length && !r.failure) s.report.different = [];
  } catch (err) {
    s.repair = String(err);
  }
  renderVerify();
  loadPairs();
});
$('#verifyDialog').addEventListener('cancel', (e) => { if (verifyState?.running) e.preventDefault(); });
api.listen('verify-progress', (ev) => {
  if (!verifyState?.running) return;
  verifyState.progress = ev.payload;
  renderVerify();
});

// ---------- runs Twinfold starts by itself ----------
api.listen('auto-run', (ev) => {
  const e = ev.payload;
  S.autoRun = e.done ? null : e.pair_id;
  if (e.done) {
    loadPairs();
    if (S.selected === 'overview') loadOverview();
  } else {
    renderSidebar();
  }
});

$('#overviewBtn').addEventListener('click', () => {
  S.selected = 'overview';
  S.menuOpen = false;
  render();
  loadOverview();
});

loadPairs();
// Keep "5 min ago" fresh and pick up scheduled runs that finished while we were open.
setInterval(() => (S.running ? renderSidebar() : loadPairs()), 60_000);
