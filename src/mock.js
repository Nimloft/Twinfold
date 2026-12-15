'use strict';
// Browser-only stand-in for the Rust backend, so the UI can be designed with
// `npm run preview`-style static serving. Not used inside the Tauri app.
(() => {
  if (window.__TAURI__) return;
  const listeners = {};
  const now = Date.now();
  const iso = (msAgo) => new Date(now - msAgo).toISOString();
  let pairs = [
    { id: 'p1', name: 'Photos backup', left: 'C:\\Users\\you\\Pictures', right: 'E:\\Backup\\Pictures', mode: 'echo', active: true,
      options: { include: [], exclude: ['*.tmp', 'Thumbs.db'], skip_hidden: false, skip_system: true, skip_read_only: false, compare_contents: false, use_recycle_bin: true },
      last_run: { at: iso(3 * 3600e3), ok: true, summary: '214 copied (1.2 GB), 3 deleted' } },
    { id: 'p2', name: 'Work documents', left: 'C:\\Users\\you\\Documents\\Work', right: '\\\\nas\\home\\Work', mode: 'synchronize', active: true,
      options: { include: [], exclude: [], skip_hidden: true, skip_system: true, skip_read_only: false, compare_contents: false, use_recycle_bin: true },
      last_run: { at: iso(26 * 3600e3), ok: false, summary: '12 copied (4.1 MB), 1 failed' } },
    { id: 'p3', name: 'Music to car USB', left: 'D:\\Music', right: 'F:\\', mode: 'contribute', active: false,
      options: { include: ['*.mp3', '*.flac'], exclude: [], skip_hidden: true, skip_system: true, skip_read_only: false, compare_contents: false, use_recycle_bin: false },
      last_run: null },
  ];
  const ops = [
    { action: 'mkdir', target: 'right', rel: '2026/Iceland', size: 0, reason: 'new' },
    { action: 'copy', target: 'right', rel: '2026/Iceland/IMG_4410.HEIC', size: 3_481_221, reason: 'new' },
    { action: 'copy', target: 'right', rel: '2026/Iceland/IMG_4411.HEIC', size: 3_912_004, reason: 'new' },
    { action: 'copy', target: 'right', rel: '2026/Iceland/clip-waterfall.MOV', size: 412_993_120, reason: 'new' },
    { action: 'copy', target: 'left', rel: 'Edits/cover-final.psd', size: 88_120_200, reason: 'changed' },
    { action: 'copy', target: 'right', rel: 'Albums/family.xmp', size: 4_120, reason: 'conflict', note: 'Changed on both sides; the newer copy wins' },
    { action: 'rename', target: 'right', rel: '2025/Wedding/ceremony-001.jpg', from_rel: '2025/Wedding/DSC_0001.jpg', size: 6_220_100, reason: 'renamed' },
    { action: 'delete', target: 'right', rel: 'Screenshots/old-receipt.png', size: 220_121, reason: 'deleted' },
    { action: 'rmdir', target: 'right', rel: 'Screenshots/2019', size: 0, reason: 'deleted' },
  ].map((o, id) => ({ id, expect: null, ...o }));

  const settings = { close_to_tray: true, start_with_windows: false, task_exe: '' };
  const off = { enabled: false, repeat: 'daily', time: '02:00', days: [1, 2, 3, 4, 5], every_hours: 4, wake: false };
  pairs[0].schedule = { ...off, enabled: true, time: '01:30' };
  pairs[1].schedule = { ...off, enabled: true, repeat: 'weekly', days: [1, 3, 5], time: '18:00' };
  pairs[2].schedule = { ...off };
  // ?shot=main|preview|history sets up a tidy, healthy example for README screenshots.
  // Without it, Photos backup is a daily schedule that stopped running a week ago.
  const shot = new URLSearchParams(location.search).get('shot');
  pairs[0].last_run.at = shot ? iso(10.5 * 3600e3) : iso(7 * 86400e3 + 11 * 3600e3);
  let seed = 7;
  const rnd = () => (seed = (seed * 16807) % 2147483647) / 2147483647;
  const day = (n, h = 0, m = 0) => { const d = new Date(now); d.setDate(d.getDate() - n); d.setHours(h, m, 12, 0); return d.toISOString(); };
  const history = [];
  for (let n = 30; n >= (shot ? 0 : 8); n--) {
    if (n === 19 || n === 20) continue; // missed
    const copied = Math.round(50 + rnd() * 3000);
    const failed = n === 24 ? 3 : 0;
    history.push({ at: day(n, 1, 30), ok: !failed, trigger: n === 15 ? 'app' : 'schedule', duration_ms: 20000 + copied * 30, copied, created: Math.round(copied / 9),
      renamed: 0, deleted: n === 25 && !shot ? 130609 : Math.round(rnd() * 20), skipped: 0, failed, bytes: copied * 3_500_000 * (n === 23 ? 12 : 1), cancelled: false, failure: null,
      summary: `${copied.toLocaleString()} copied (${(copied * 3.5 / 1024).toFixed(1)} GB)${failed ? `, ${failed} failed` : ''}` });
  }
  const missedDays = (shot ? [20, 19] : [20, 19, 7, 6, 5, 4, 3, 2, 1, 0]).map((n) => day(n, 1, 30).replace(/:12\.000Z$/, ':00.000Z'));
  const health = shot ? {} : {
    p1: { pair_id: 'p1', pair_name: 'Photos backup', overdue: { missed: 7, first_missed: missedDays[3], last_missed: missedDays.at(-1) },
      problem: 'The scheduled task starts C:\\Users\\you\\Projects\\Twinfold\\target\\release\\Twinfold.exe, which doesn\'t exist any more, so Windows can\'t run it.', repairable: true },
  };
  const updates = { current: '0.2.0', available: shot ? null : { version: '0.2.1', notes: '- Faster scanning of large folders\n- Fixes a crash when a drive is removed mid-sync', date: null },
    downloaded: false, cannot_install: null, last_checked: iso(3600e3), error: null, working: false };
  let whatsNew = shot ? null : { version: '0.2.0', notes: null };
  const emit = (ev, payload) => (listeners[ev] || []).forEach((cb) => cb({ payload }));
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  let cancelled = false;

  const handlers = {
    get_pairs: () => structuredClone(pairs),
    save_pair: ({ pair }) => {
      if (!pair.name.trim()) throw 'Give the folder pair a name.';
      if (!pair.left || !pair.right) throw 'Choose both folders.';
      if (!pair.id) pair.id = 'p' + Math.random().toString(16).slice(2);
      pairs = pairs.some((p) => p.id === pair.id) ? pairs.map((p) => (p.id === pair.id ? pair : p)) : [...pairs, pair];
      return { pair, warning: null };
    },
    get_settings: () => ({ ...settings }),
    save_settings: ({ settings: s }) => Object.assign(settings, s),
    run_scheduled_now: () => {},
    get_health: () => pairs.map((p) => health[p.id] || { pair_id: p.id, pair_name: p.name, overdue: null, problem: null, repairable: false }),
    repair_schedule: ({ id }) => { health[id] = { ...health[id], problem: null, repairable: false }; return 'C:\\Users\\you\\AppData\\Local\\Twinfold\\scheduled\\Twinfold.exe'; },
    get_history: ({ id }) => (id === 'p1' ? { entries: structuredClone(history), missed: missedDays } : { entries: [], missed: [] }),
    scheduler_info: () => ({ task_exe: 'C:\\Users\\you\\AppData\\Local\\Twinfold\\scheduled\\Twinfold.exe', from_build_folder: true }),
    test_notification: () => {},
    update_status: () => ({ ...updates }),
    whats_new: () => whatsNew,
    dismiss_whats_new: () => { whatsNew = null; },
    release_notes: async ({ version }) => { await wait(400); return { version: version || updates.current,
      notes: '- Release from GitHub Actions end to end\n- Shorter README with logo and screenshots\n- Show what\'s new after an update, and add Check for updates to the tray menu\n- CI fails on lint warnings' }; },
    check_for_update: async () => { await wait(400); updates.last_checked = new Date().toISOString(); return { ...updates }; },
    install_update: async () => {
      updates.working = true;
      for (let d = 0; d <= 6_000_000; d += 750_000) { emit('update-progress', { downloaded: d, total: 6_000_000 }); await wait(150); }
      updates.working = false;
      throw 'Mock: the real app would close here and the installer would update it.';
    },
    delete_pair: ({ id }) => { pairs = pairs.filter((p) => p.id !== id); },
    reset_history: () => {},
    open_folder: () => {},
    open_log: () => {},
    cancel: () => { cancelled = true; },
    preview: async ({ id }) => {
      await wait(500);
      const extra = id === 'p1' && !shot ? Array.from({ length: 240 }, (_, i) => ({ id: ops.length + i, expect: null, action: 'copy', target: 'right',
        rel: `Projects/site/${i % 3 ? 'node_modules' : 'target'}/pkg${i}/index.js`, size: 2_000 + i, reason: 'new' })) : [];
      return { pair_id: id, mode: pairs.find((p) => p.id === id).mode, left_root: '', right_root: '', created_at: new Date().toISOString(),
        has_history: id !== 'p3', left_count: 18_204, right_count: 18_111, ops: [...structuredClone(ops), ...extra],
        delete_alert: id === 'p2' && !shot ? 'This run would delete 6,412 of the 18,111 files on the right (35%), more than this pair\'s limit of 25%.' : null,
        skipped: [{ rel: 'Albums/notes.txt', note: 'Changed on the right only; Echo doesn\'t copy right to left' }],
        warnings: id === 'p2' && !shot ? ['Left: Couldn\'t read Private: Access is denied. (os error 5)'] : [] };
    },
    run: async ({ ids }) => {
      cancelled = false;
      const reports = [];
      for (const [i, id] of ids.entries()) {
        const p = pairs.find((x) => x.id === id);
        emit('progress', { pairId: id, pairIndex: i, pairCount: ids.length, phase: 'scanning', done: 0, total: 0, bytesDone: 0, bytesTotal: 0, current: '' });
        await wait(400);
        const total = ops.length, bytesTotal = ops.reduce((a, o) => a + o.size, 0);
        let bytesDone = 0;
        for (let n = 0; n < total && !cancelled; n++) {
          bytesDone += ops[n].size;
          emit('progress', { pairId: id, pairIndex: i, pairCount: ids.length, phase: 'copying', done: n, total, bytesDone, bytesTotal, current: ops[n].rel });
          await wait(220);
        }
        const r = { pair_id: id, pair_name: p.name, started_at: new Date().toISOString(), duration_ms: 2400, planned: total,
          counts: { copied: 5, created: 1, renamed: 1, deleted: 2 }, bytes: bytesDone, skipped: [], errors: [], warnings: [], failure: null, cancelled };
        p.last_run = { at: r.started_at, ok: !cancelled, summary: cancelled ? 'Cancelled' : `5 copied (${(bytesDone / 1048576).toFixed(1)} MB), 1 renamed, 2 deleted` };
        reports.push(r);
      }
      return reports;
    },
  };

  if (shot) {
    window.addEventListener('load', () => setTimeout(() => {
      const click = (sel) => document.querySelector(sel)?.click();
      if (shot === 'preview') { click('[data-id=p2]'); click('[data-act=preview]'); }
      if (shot === 'history') { click('[data-id=p1]'); click('[data-act=tab-history]'); }
    }, 200));
  }

  window.TwinfoldMock = {
    invoke: async (cmd, args = {}) => handlers[cmd](args),
    listen: async (ev, cb) => { (listeners[ev] ||= []).push(cb); },
    pick: async () => prompt('Folder path (browser preview)') || null,
  };
})();
