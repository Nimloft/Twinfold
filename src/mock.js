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
    { action: 'copy', target: 'right', rel: 'Albums/family.xmp', size: 4_120, reason: 'conflict', note: 'Changed on both sides; the newer copy wins',
      conflict: { left: { size: 4_120, mtime: now - 2 * 3600e3 }, right: { size: 3_982, mtime: now - 5 * 3600e3 }, choice: 'left' } },
    { action: 'copy', target: 'right', rel: 'Budget/2027 plan.xlsx', size: 88_400, reason: 'conflict', note: 'Changed on both sides; choose which copy to keep',
      conflict: { left: { size: 88_400, mtime: now - 26 * 3600e3 }, right: { size: 91_220, mtime: now - 3 * 3600e3 }, choice: 'undecided' } },
    { action: 'rename', target: 'right', rel: '2025/Wedding/ceremony-001.jpg', from_rel: '2025/Wedding/DSC_0001.jpg', size: 6_220_100, reason: 'renamed' },
    { action: 'delete', target: 'right', rel: 'Screenshots/old-receipt.png', size: 220_121, reason: 'deleted' },
    { action: 'rmdir', target: 'right', rel: 'Screenshots/2019', size: 0, reason: 'deleted' },
  ].map((o, id) => ({ id, expect: null, ...o }));

  const settings = { close_to_tray: true, start_with_windows: false, task_exe: '' };
  const off = { enabled: false, repeat: 'daily', time: '02:00', days: [1, 2, 3, 4, 5], every_hours: 4, wake: false };
  pairs[0].schedule = { ...off, enabled: true, time: '01:30' };
  pairs[1].schedule = { ...off, enabled: true, repeat: 'weekly', days: [1, 3, 5], time: '18:00' };
  pairs[2].schedule = { ...off };
  pairs[0].auto = { on_connect: true, watch: false, watch_delay_secs: 60 };
  pairs[1].auto = { on_connect: false, watch: true, watch_delay_secs: 60 };
  pairs[2].auto = { on_connect: true, watch: false, watch_delay_secs: 60 };
  pairs[0].options.archive = true;
  const verifies = { p1: { finished_at: iso(4 * 86400e3), ok: true, summary: '18,111 files checked (412.6 GB)' } };
  const archiveFiles = [];
  const versions = [[2, 'Albums/2026/Iceland/IMG_4402.HEIC', 3_402_118], [2, 'Albums/family.xmp', 3_990], [9, 'Albums/family.xmp', 3_871],
    [9, 'Edits/cover-final.psd', 87_120_400], [16, 'Edits/cover-final.psd', 84_002_113], [23, 'Edits/cover-final.psd', 80_110_004],
    [16, 'Screenshots/old-receipt.png', 220_121], [30, 'Documents/Taxes 2025.pdf', 1_220_331]];
  for (const [d, rel, size] of versions) {
    const at = new Date(now - d * 86400e3); at.setHours(1, 30, 12, 0);
    const pad = (n) => String(n).padStart(2, '0');
    const version = `${at.getFullYear()}-${pad(at.getMonth() + 1)}-${pad(at.getDate())} 013012`;
    archiveFiles.push({ side: 'right', version, archived_at: `${version.slice(0, 10)}T01:30:12`, rel, size, mtime: at.getTime() - 3 * 86400e3 });
  }
  archiveFiles.sort((a, b) => b.archived_at.localeCompare(a.archived_at));
  // ?shot=overview|preview|review|restore|settings|history sets up a tidy example for screenshots.
  // Only review (a run held back by a large delete) and settings (notifications blocked) show a problem.
  // Without it, Photos backup is a daily schedule that stopped running a week ago.
  const shot = new URLSearchParams(location.search).get('shot');
  pairs[0].last_run.at = shot ? iso(10.5 * 3600e3) : iso(7 * 86400e3 + 11 * 3600e3);
  if (shot) pairs[1].last_run = { at: iso(26 * 3600e3), ok: true, summary: '12 copied (4.1 MB)' };
  const largeDelete = 'This run would delete 412 of the 1,240 files on the right (33%), more than this pair\'s limit of 25%. Deleted from: Old phone (380), Screenshots (32). No longer on the left: Old phone.';
  if (shot === 'review') pairs[0].last_run = { at: iso(10.5 * 3600e3), ok: false, summary: `New files only: 46 copied (168.4 MB). The rest needs your review. ${largeDelete}` };
  const many = (n, op) => Array.from({ length: n }, (_, i) => ({ expect: null, target: 'right', ...op(i + 1) }));
  const reviewOps = [
    ...many(6, (i) => ({ action: 'rename', rel: `2025/Wedding/ceremony-00${i}.jpg`, from_rel: `2025/Wedding/DSC_000${i}.jpg`, size: 6_220_100, reason: 'renamed' })),
    ...many(8, (i) => ({ action: 'copy', rel: `Edits/cover-${i}.psd`, size: 88_120_200, reason: 'changed' })),
    ...many(380, (i) => ({ action: 'delete', rel: `Old phone/IMG_${1000 + i}.jpg`, size: 3_100_000, reason: 'deleted' })),
    ...many(32, (i) => ({ action: 'delete', rel: `Screenshots/receipt-${i}.png`, size: 220_121, reason: 'deleted' })),
    { action: 'rmdir', target: 'right', rel: 'Old phone', size: 0, reason: 'deleted', expect: null },
  ].map((o, id) => ({ id, ...o }));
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
    p2: { pair_id: 'p2', pair_name: 'Work documents', overdue: null, problem: null, repairable: false,
      warnings: ['The drive holding \\\\nas\\home\\Work is almost full: 21.4 GB free of 1.8 TB (1%).'] },
    p1: { pair_id: 'p1', pair_name: 'Photos backup', overdue: { missed: 7, first_missed: missedDays[3], last_missed: missedDays.at(-1) },
      problem: 'The scheduled task starts C:\\Users\\you\\Projects\\Twinfold\\target\\release\\Twinfold.exe, which doesn\'t exist any more, so Windows can\'t run it.', repairable: true },
  };
  const updates = { current: '0.2.0', available: shot ? null : { version: '0.2.1', notes: '- Faster scanning of large folders\n- Fixes a crash when a drive is removed mid-sync', date: null },
    downloaded: false, cannot_install: null, last_checked: iso(3600e3), error: null, working: false };
  let whatsNew = shot ? null : { version: '0.2.0', notes: null };
  const emit = (ev, payload) => (listeners[ev] || []).forEach((cb) => cb({ payload }));
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  let cancelled = false;
  let paused = false;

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
    get_health: () => pairs.map((p) => ({ warnings: [], ...(health[p.id] || { pair_id: p.id, pair_name: p.name, overdue: null, problem: null, repairable: false }) })),
    overview: async () => { await wait(200); return pairs.map((p, i) => ({
      pair_id: p.id, left_available: true, right_available: i !== 2,
      size: p.last_run ? [{ files: 18_204, bytes: 443_123_456_789 / (i + 1) }, { files: 18_111, bytes: 441_998_765_432 / (i + 1) }] : null,
      last_success: i === 1 ? iso((shot ? 1 : 9) * 86400e3) : p.last_run?.ok ? p.last_run.at : null,
      runs_30_days: [28, 11, 0][i], failed_30_days: shot ? [1, 0, 0][i] : [1, 3, 0][i],
      destinations: (p.mode === 'synchronize' ? ['left', 'right'] : ['right']).map((side) => ({ side, root: p[side], available: i !== 2,
        space: i === 2 ? null : side === 'right' && i === 1 && !shot ? { free: 21_400_000_000, total: 1_800_000_000_000 } : { free: 612_000_000_000, total: 2_000_000_000_000 } })),
      verify: verifies[p.id] || null })); },
    list_archive: async () => { await wait(250); return { files: structuredClone(archiveFiles), truncated: false }; },
    restore_version: async ({ id, side, rel, toSide, toFolder }) => { await wait(300);
      const p = pairs.find((x) => x.id === id);
      return toFolder ? `${toFolder}\\${rel.split('/').pop()}` : `${p[toSide]}\\${rel.replaceAll('/', '\\')}`; },
    last_verify: ({ id }) => verifies[id] || null,
    verify_pair: async ({ id }) => {
      cancelled = false;
      const total = 1840, bytesTotal = 96_000_000_000;
      for (let n = 0; n <= total && !cancelled; n += 92) {
        emit('verify-progress', { pair_id: id, files_done: n, files_total: total, bytes_done: bytesTotal * n / total, bytes_total: bytesTotal, current: `Albums/2026/IMG_${4000 + n}.HEIC` });
        await wait(120);
      }
      const r = { pair_id: id, finished_at: new Date().toISOString(), duration_ms: 2400, checked: cancelled ? 600 : total, bytes: bytesTotal,
        different: cancelled || id !== 'p2' ? [] : ['Projects/brief.docx', 'Albums/2024/IMG_2231.HEIC'], unreadable: [], pending: 12, cancelled };
      if (!cancelled) verifies[id] = { finished_at: r.finished_at, ok: !r.different.length, summary: `${r.checked} files checked` };
      return r;
    },
    repair_pair: async ({ rels }) => { await wait(500); return { counts: { copied: rels.length, created: 0, renamed: 0, deleted: 0 }, errors: [], failure: null }; },
    choose_conflict: ({ id, opId, choice }) => {
      const op = structuredClone(ops.find((o) => o.id === opId));
      const c = op.conflict; c.choice = choice;
      const newer = c.left.mtime >= c.right.mtime ? 'left' : 'right';
      const sync = pairs.find((x) => x.id === id).mode === 'synchronize';
      const win = choice === 'left' ? 'left' : choice === 'right' && sync ? 'right' : sync ? newer : 'left';
      op.target = win === 'left' ? 'right' : 'left'; op.size = c[win].size;
      return op;
    },
    archive_folder: ({ id }) => `${pairs.find((x) => x.id === id).right}\\_Twinfold_Archive`,
    repair_schedule: ({ id }) => { health[id] = { ...health[id], problem: null, repairable: false }; return 'C:\\Users\\you\\AppData\\Local\\Twinfold\\scheduled\\Twinfold.exe'; },
    get_history: ({ id }) => (id === 'p1' ? { entries: structuredClone(history), missed: missedDays } : { entries: [], missed: [] }),
    scheduler_info: () => ({ task_exe: 'C:\\Users\\you\\AppData\\Local\\Twinfold\\scheduled\\Twinfold.exe', from_build_folder: true }),
    test_notification: () => {},
    notifications_blocked: () => (shot && shot !== 'settings' ? null : 'Notifications are turned off in Windows for every app.'),
    open_notification_settings: () => {},
    find_build_folders: async ({ path }) => { await wait(300); return /project|code/i.test(path) ? [['node_modules', 14], ['target', 3]] : []; },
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
    pause: ({ on }) => { paused = on; },
    export_settings: async () => { await wait(200); },
    import_settings: async () => { await wait(300); return { added: [], skipped: ['Photos backup'], settings: false, warnings: [] }; },
    synctoy_find: async () => { await wait(400); return { path: 'C:\\Users\\you\\AppData\\Local\\Microsoft\\SyncToy\\2.0\\SyncToyData.dat', pairs: [
      { name: 'Camera roll', left: 'C:\\Users\\you\\Pictures\\Camera Roll', right: 'E:\\Backup\\Camera Roll', mode: 'echo', mode_known: true, active: true, include: [], exclude: ['Thumbs.db'], left_exists: true, right_exists: true },
      { name: 'Thesis', left: 'C:\\Users\\you\\Documents\\Thesis', right: '\\\\nas\\home\\Thesis', mode: 'synchronize', mode_known: false, active: true, include: [], exclude: [], left_exists: true, right_exists: false },
    ] }; },
    import_synctoy: async ({ pairs: list }) => { await wait(200);
      const added = list.map((x, i) => ({ id: `st${Date.now()}${i}`, name: x.name, left: x.left, right: x.right, mode: x.mode, active: x.active, last_run: null,
        options: { include: x.include, exclude: x.exclude, skip_hidden: false, skip_system: true, skip_read_only: false, compare_contents: false, use_recycle_bin: true, parallel_copies: 4 },
        schedule: { ...off }, auto: { on_connect: false, watch: false, watch_delay_secs: 60 } }));
      pairs = [...pairs, ...added]; return added; },
    copy_in_use_as_admin: async ({ items }) => { await wait(900); return { counts: { copied: items.length, created: 0, renamed: 0, deleted: 0 }, errors: [], failure: null }; },
    preview: async ({ id }) => {
      await wait(500);
      if (shot === 'review') return { pair_id: id, mode: 'echo', left_root: '', right_root: '', created_at: new Date().toISOString(), has_history: true,
        left_count: 874, right_count: 1_240, ops: structuredClone(reviewOps), delete_alert: largeDelete, skipped: [], warnings: [], held: 0, notes: [] };
      const extra = id === 'p1' && !shot ? Array.from({ length: 240 }, (_, i) => ({ id: ops.length + i, expect: null, action: 'copy', target: 'right',
        rel: `Projects/site/${i % 3 ? 'node_modules' : 'target'}/pkg${i}/index.js`, size: 2_000 + i, reason: 'new' })) : [];
      return { pair_id: id, mode: pairs.find((p) => p.id === id).mode, left_root: '', right_root: '', created_at: new Date().toISOString(),
        has_history: id !== 'p3', left_count: 18_204, right_count: 18_111, ops: [...structuredClone(ops).filter((o) => shot !== 'preview' || o.conflict?.choice !== 'undecided'), ...extra],
        delete_alert: id === 'p2' && !shot ? 'This run would delete 6,412 of the 18,111 files on the right (35%), more than this pair\'s limit of 25%.' : null,
        skipped: [{ rel: 'Albums/notes.txt', note: 'Changed on the right only; Echo doesn\'t copy right to left' }],
        warnings: id === 'p2' && !shot ? ['Left: Couldn\'t read Private: Access is denied. (os error 5)'] : [],
        held: id === 'p1' ? 3 : 0,
        notes: id === 'p1' && !shot ? ['The drive "Backup" is now F: instead of E:, so the right folder is now F:\\Backup\\Pictures.', '3 files are left alone because of this pair\'s size or date limits.'] : [] };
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
        // Slow enough to show the speed, time left and Pause.
        for (let n = 0; n < total && !cancelled; n++) {
          for (let k = 0; k < 4 && !cancelled; k++) {
            while (paused && !cancelled) { emit('progress', { pairId: id, pairIndex: i, pairCount: ids.length, phase: 'copying', done: n, total, bytesDone, bytesTotal, current: ops[n].rel, paused: true }); await wait(300); }
            bytesDone += ops[n].size / 4;
            emit('progress', { pairId: id, pairIndex: i, pairCount: ids.length, phase: 'copying', done: n, total, bytesDone, bytesTotal, current: ops[n].rel, paused: false });
            await wait(250);
          }
        }
        paused = false;
        const inUse = id === 'p2' ? [{ rel: 'Mail/Outlook.pst', action: 'copy', target: 'right', message: 'It\'s open in another program, so Windows wouldn\'t let Twinfold read it. Close it and run again, or turn on "Copy files that are in use" in the pair\'s options.', in_use: true }] : [];
        const r = { pair_id: id, pair_name: p.name, started_at: new Date().toISOString(), duration_ms: 2400, planned: total,
          counts: { copied: 5, created: 1, renamed: 1, deleted: 2 }, bytes: bytesDone, skipped: [], errors: cancelled ? [] : inUse, warnings: [], failure: null, cancelled };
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
      if (shot === 'overview') click('#overviewBtn');
      if (shot === 'review') { click('[data-id=p1]'); click('[data-act=preview]'); }
      if (shot === 'restore') { click('[data-id=p1]'); click('[data-act=tab-restore]'); }
      if (shot === 'settings') click('#openSettings');
    }, 200));
  }

  window.TwinfoldMock = {
    invoke: async (cmd, args = {}) => handlers[cmd](args),
    listen: async (ev, cb) => { (listeners[ev] ||= []).push(cb); },
    pick: async () => prompt('Folder path (browser preview)') || null,
    pickFile: async () => prompt('File path (browser preview)', 'C:\\Users\\you\\Documents\\Twinfold settings.json') || null,
    saveFile: async (name) => prompt('Save as (browser preview)', `C:\\Users\\you\\Documents\\${name}`) || null,
  };
})();
