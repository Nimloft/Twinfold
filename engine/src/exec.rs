//! Carries out a plan.
//!
//! Order: new folders (shallow first), renames, copies, file deletes, folder deletes
//! (deep first). Every overwrite or delete first checks that the target still looks the way
//! it did at preview time; if someone changed it since, that step is skipped.
//! Copies go to a temporary file next to the target and are renamed into place, so an
//! interrupted copy never leaves a half-written file under the real name. A big
//! interrupted copy is kept under its temporary name, and the next run carries on from
//! where it stopped. Copies run several at a time; the rest run one by one.

use crate::model::*;
use crate::scan::{abs, stamp_of, TMP_SUFFIX};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize)]
pub struct Progress {
    pub pair_id: String,
    pub done: usize,
    pub total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub current: String,
    /// The run is paused (see [`set_paused`]).
    pub paused: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpError {
    pub rel: String,
    pub action: Action,
    pub target: Side,
    pub message: String,
    /// The source was open in another program.
    #[serde(default)]
    pub in_use: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Counts {
    pub copied: usize,
    pub created: usize,
    pub renamed: usize,
    pub deleted: usize,
}

/// Starts the summary of a run that only copied new files.
pub const HELD_PREFIX: &str = "New files only: ";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunReport {
    pub pair_id: String,
    pub pair_name: String,
    pub started_at: String,
    pub duration_ms: u64,
    pub planned: usize,
    pub counts: Counts,
    pub bytes: u64,
    pub skipped: Vec<Skip>,
    pub errors: Vec<OpError>,
    pub warnings: Vec<String>,
    /// Set when the run couldn't start at all (missing folder, bad filter...).
    pub failure: Option<String>,
    /// Set when a safety check blocked the run, so only new files were copied.
    #[serde(default)]
    pub held: Option<String>,
    pub cancelled: bool,
}

impl RunReport {
    fn new(pair_id: &str, pair_name: &str) -> RunReport {
        RunReport {
            pair_id: pair_id.to_string(),
            pair_name: pair_name.to_string(),
            started_at: chrono::Local::now().to_rfc3339(),
            duration_ms: 0,
            planned: 0,
            counts: Counts::default(),
            bytes: 0,
            skipped: vec![],
            errors: vec![],
            warnings: vec![],
            failure: None,
            held: None,
            cancelled: false,
        }
    }

    pub fn failed(pair_id: &str, pair_name: &str, message: impl Into<String>) -> RunReport {
        let mut r = RunReport::new(pair_id, pair_name);
        r.failure = Some(message.into());
        r
    }

    pub fn ok(&self) -> bool {
        self.failure.is_none() && self.held.is_none() && self.errors.is_empty() && !self.cancelled
    }

    pub fn summary(&self) -> String {
        if let Some(f) = &self.failure {
            return format!("Didn't run: {f}");
        }
        let c = &self.counts;
        let mut parts = vec![];
        if c.copied > 0 {
            parts.push(format!("{} copied ({})", count(c.copied), human_bytes(self.bytes)));
        }
        if c.created > 0 {
            parts.push(format!("{} folder{} created", count(c.created), if c.created == 1 { "" } else { "s" }));
        }
        if c.renamed > 0 {
            parts.push(format!("{} renamed", count(c.renamed)));
        }
        if c.deleted > 0 {
            parts.push(format!("{} deleted", count(c.deleted)));
        }
        if !self.skipped.is_empty() {
            parts.push(format!("{} skipped", count(self.skipped.len())));
        }
        if !self.errors.is_empty() {
            parts.push(format!("{} failed", count(self.errors.len())));
        }
        let mut s = if parts.is_empty() { "Already in sync".to_string() } else { parts.join(", ") };
        if self.cancelled {
            s = format!("Cancelled — {s}");
        }
        if let Some(why) = &self.held {
            s = format!("{HELD_PREFIX}{s}. The rest needs your review. {why}");
        }
        s
    }
}


enum Outcome {
    /// Done; for a copy, the size of the file now in place.
    Done(u64),
    Skipped(String),
}

/// Why a step failed. `in_use` marks a source file another program has open, which a
/// shadow copy of the drive can still read.
struct Failure {
    message: String,
    in_use: bool,
}

impl From<String> for Failure {
    fn from(message: String) -> Failure {
        Failure { message, in_use: false }
    }
}

/// Windows refuses to read a file another program has open without sharing it
/// (ERROR_SHARING_VIOLATION) or has locked part of (ERROR_LOCK_VIOLATION).
fn is_in_use(e: &std::io::Error) -> bool {
    matches!(e.raw_os_error(), Some(32) | Some(33))
}

fn source_error(what: &str, e: std::io::Error) -> Failure {
    if is_in_use(&e) {
        Failure { message: IN_USE.into(), in_use: true }
    } else {
        Failure { message: format!("{what}: {e}"), in_use: false }
    }
}

/// The message for a file another program has open.
pub const IN_USE: &str = "It's open in another program, so Windows wouldn't let Twinfold read it";

/// Name format of one run's folder inside `_Twinfold_Archive`.
pub const ARCHIVE_STAMP: &str = "%Y-%m-%d %H%M%S";

/// Partial copies at least this big are kept when a copy stops, so the next run
/// carries on from where it got to instead of starting again.
pub const RESUME_MIN: u64 = 4 << 20;

/// Pausing holds every run in this process: copies stop between chunks until resumed.
static PAUSED: AtomicBool = AtomicBool::new(false);

/// Pauses or resumes the run in progress.
pub fn set_paused(on: bool) {
    PAUSED.store(on, Ordering::SeqCst);
}

pub fn is_paused() -> bool {
    PAUSED.load(Ordering::SeqCst)
}

/// What every worker shares while a plan runs.
struct Ctx<'a> {
    cancel: &'a AtomicBool,
    bytes_done: AtomicU64,
    /// The file most recently started, for the progress line.
    current: Mutex<String>,
    recycle: bool,
    /// This run's archive folder name, when the pair keeps old versions.
    archive: Option<String>,
    limiter: crate::protection::Limiter,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn clear_read_only(p: &Path) {
    if let Ok(md) = fs::metadata(p) {
        let mut perms = md.permissions();
        if perms.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = fs::set_permissions(p, perms);
        }
    }
}

/// How far a kept partial copy got, if it can be continued: it was left by a copy of
/// exactly this version of the source (same modified time, no bigger), and its last
/// bytes still match the source.
fn resumable(tmp: &Path, src: &Path, src_md: &fs::Metadata) -> Option<u64> {
    let md = fs::metadata(tmp).ok()?;
    let len = md.len();
    if len < RESUME_MIN || len > src_md.len() || crate::scan::mtime_ms(&md) != crate::scan::mtime_ms(src_md) {
        return None;
    }
    const TAIL: u64 = 64 << 10;
    let read_tail = |p: &Path| -> Option<Vec<u8>> {
        let mut f = File::open(p).ok()?;
        f.seek(SeekFrom::Start(len - TAIL)).ok()?;
        let mut buf = vec![0u8; TAIL as usize];
        f.read_exact(&mut buf).ok()?;
        Some(buf)
    };
    (read_tail(tmp)? == read_tail(src)?).then_some(len)
}

impl Ctx<'_> {
    /// Waits while the run is paused. Fails if it's cancelled meanwhile.
    fn hold_while_paused(&self) -> Result<(), String> {
        while is_paused() {
            if self.cancel.load(Ordering::Relaxed) {
                return Err("Cancelled".into());
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        Ok(())
    }

    /// Moves `root/rel` into this run's archive folder on the same side.
    fn archive_file(&self, stamp: &str, root: &Path, rel: &str) -> Result<(), String> {
        let from = abs(root, rel);
        let to = abs(&root.join(ARCHIVE_DIR).join(stamp), rel);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Couldn't create the archive folder: {e}"))?;
        }
        fs::rename(&from, &to).map_err(|e| format!("Couldn't move it to the archive: {e}"))
    }

    /// Gets rid of a file or (empty) folder the plan deletes: archive, Recycle Bin or delete.
    fn discard(&self, root: &Path, rel: &str, dir: bool) -> Result<(), String> {
        let p = abs(root, rel);
        match &self.archive {
            Some(_) if dir => fs::remove_dir(&p).map_err(err),
            Some(stamp) => self.archive_file(stamp, root, rel),
            None => self.remove_path(&p, dir),
        }
    }

    fn remove_path(&self, p: &Path, dir: bool) -> Result<(), String> {
        if self.recycle {
            trash::delete(p).map_err(|e| format!("Couldn't move it to the Recycle Bin: {e}"))
        } else if dir {
            fs::remove_dir(p).map_err(err)
        } else {
            clear_read_only(p);
            fs::remove_file(p).map_err(err)
        }
    }

    /// Copies `src` to `root/rel` by way of a temporary file. `src` may be inside a
    /// shadow copy of the drive.
    fn copy(&self, src: &Path, root: &Path, rel: &str, expect: Option<Stamp>, keep_both: bool) -> Result<Outcome, Failure> {
        let dst = &abs(root, rel);
        match (fs::metadata(dst), expect) {
            (Ok(md), Some(e)) if md.is_dir() || stamp_of(&md) != e => {
                return Ok(Outcome::Skipped("Changed since the preview, so it wasn't overwritten".into()))
            }
            (Ok(_), None) => {
                return Ok(Outcome::Skipped("Appeared since the preview, so it wasn't overwritten".into()))
            }
            _ => {}
        }
        let src_md = fs::metadata(src).map_err(|e| source_error("Can't read the source", e))?;
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).map_err(err)?;
        }
        let name = dst.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let tmp = dst.with_file_name(format!("{name}{TMP_SUFFIX}"));
        let from = resumable(&tmp, src, &src_md).unwrap_or(0);
        let result = self.stream(src, &tmp, from).and_then(|_| {
            let t = filetime::FileTime::from_last_modification_time(&src_md);
            filetime::set_file_mtime(&tmp, t).map_err(err)?;
            if src_md.permissions().readonly() {
                let mut perms = fs::metadata(&tmp).map_err(err)?.permissions();
                perms.set_readonly(true);
                fs::set_permissions(&tmp, perms).map_err(err)?;
            }
            // "Keep both": the version being replaced stays, under a new name.
            if keep_both && expect.is_some() {
                fs::copy(dst, conflict_copy_name(dst)).map_err(|e| format!("Couldn't keep the other copy: {e}"))?;
            }
            // Keep the version being replaced, if the pair archives old versions.
            if let (Some(stamp), Some(_)) = (&self.archive, expect) {
                self.archive_file(stamp, root, rel)?;
            } else {
                clear_read_only(dst);
            }
            fs::rename(&tmp, dst).map_err(err).map_err(Failure::from)
        });
        if result.is_err() {
            clear_read_only(&tmp);
            // A big partial copy is kept, stamped with the source's time, for the next run
            // to finish. Anything else is thrown away.
            let keep = fs::metadata(&tmp).is_ok_and(|m| m.len() >= RESUME_MIN)
                && filetime::set_file_mtime(&tmp, filetime::FileTime::from_last_modification_time(&src_md)).is_ok();
            if !keep {
                let _ = fs::remove_file(&tmp);
            }
        }
        result.map(|_| Outcome::Done(src_md.len()))
    }

    /// Copies `src` into `dst`, carrying on from byte `from` of a kept partial copy.
    fn stream(&self, src: &Path, dst: &Path, from: u64) -> Result<(), Failure> {
        let mut r = File::open(src).map_err(|e| source_error("Can't open the source", e))?;
        let mut w = if from > 0 {
            r.seek(SeekFrom::Start(from)).map_err(err)?;
            let mut w = OpenOptions::new().write(true).open(dst).map_err(err)?;
            w.set_len(from).map_err(err)?;
            w.seek(SeekFrom::Start(from)).map_err(err)?;
            self.bytes_done.fetch_add(from, Ordering::Relaxed);
            w
        } else {
            File::create(dst).map_err(err)?
        };
        let mut buf = vec![0u8; 1 << 20];
        loop {
            if self.cancel.load(Ordering::Relaxed) {
                return Err("Cancelled".to_string().into());
            }
            self.hold_while_paused()?;
            let n = r.read(&mut buf).map_err(|e| source_error("Couldn't read the source", e))?;
            if n == 0 {
                break;
            }
            self.limiter.wait(n, self.cancel)?;
            w.write_all(&buf[..n]).map_err(err)?;
            self.bytes_done.fetch_add(n as u64, Ordering::Relaxed);
        }
        w.flush().map_err(err).map_err(Failure::from)
    }

    /// Carries out one step. `source` replaces the usual source folder (a shadow copy).
    fn apply(&self, op: &Op, plan: &Plan, source: Option<&Path>) -> Result<Outcome, Failure> {
        let root = PathBuf::from(match op.target {
            Side::Left => &plan.left_root,
            Side::Right => &plan.right_root,
        });
        let source_root = source.map(Path::to_path_buf).unwrap_or_else(|| {
            PathBuf::from(match op.target {
                Side::Left => &plan.right_root,
                Side::Right => &plan.left_root,
            })
        });
        let dst = abs(&root, &op.rel);
        let mut keep_both = false;
        if let Some(c) = &op.conflict {
            match c.choice {
                Choice::Undecided => {
                    return Ok(Outcome::Skipped("Changed on both sides; choose which copy to keep in Twinfold".into()))
                }
                Choice::Right if plan.mode != Mode::Synchronize => {
                    return Ok(Outcome::Skipped("Changed on both sides; you chose to keep the right copy".into()))
                }
                Choice::Both => keep_both = true,
                _ => {}
            }
        }
        let done = |r: Result<(), String>| r.map(|_| Outcome::Done(0)).map_err(Failure::from);
        match op.action {
            Action::Mkdir => done(fs::create_dir_all(&dst).map_err(err)),
            Action::Copy => self.copy(&abs(&source_root, &op.rel), &root, &op.rel, op.expect, keep_both),
            Action::Rename => {
                let from = abs(&root, op.from_rel.as_deref().unwrap_or_default());
                match fs::metadata(&from) {
                    Ok(md) if Some(stamp_of(&md)) == op.expect => {}
                    _ => return Ok(Outcome::Skipped("The original changed since the preview".into())),
                }
                if fs::metadata(&dst).is_ok() {
                    return Ok(Outcome::Skipped("Something with the new name already exists".into()));
                }
                if let Some(parent) = dst.parent() {
                    fs::create_dir_all(parent).map_err(err)?;
                }
                done(fs::rename(&from, &dst).map_err(err))
            }
            Action::Delete => match fs::metadata(&dst) {
                Err(_) => Ok(Outcome::Done(0)),
                Ok(md) if md.is_dir() || Some(stamp_of(&md)) != op.expect => {
                    Ok(Outcome::Skipped("Changed since the preview, so it wasn't deleted".into()))
                }
                Ok(_) => done(self.discard(&root, &op.rel, false)),
            },
            Action::Rmdir => {
                let Ok(mut items) = fs::read_dir(&dst) else { return Ok(Outcome::Done(0)) };
                if items.next().is_some() {
                    return Ok(Outcome::Skipped("The folder still has files in it, so it was kept".into()));
                }
                done(self.discard(&root, &op.rel, true))
            }
        }
    }
}

/// "Report.docx" → "Report (conflict copy 2026-12-15 1405).docx", next to it and unused.
pub fn conflict_copy_name(path: &Path) -> PathBuf {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let when = chrono::Local::now().format("%Y-%m-%d %H%M");
    let mut n = 1;
    loop {
        let extra = if n == 1 { String::new() } else { format!(" {n}") };
        let candidate = path.with_file_name(format!("{stem} (conflict copy {when}{extra}){ext}"));
        if fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
        n += 1;
    }
}

fn order(op: &Op) -> (u8, i64) {
    let depth = op.rel.matches('/').count() as i64;
    match op.action {
        Action::Mkdir => (0, depth),
        Action::Rename => (1, 0),
        Action::Copy => (2, 0),
        Action::Delete => (3, 0),
        Action::Rmdir => (4, -depth),
    }
}

/// Runs plans: keeps the report and progress up to date while workers do the steps.
struct Driver<'a, 'p> {
    ctx: &'a Ctx<'a>,
    plan: &'a Plan,
    report: &'a mut RunReport,
    progress: &'a mut dyn FnMut(&Progress),
    prog: Progress,
    last_emit: Instant,
    /// Copies that failed because the source was open in another program.
    in_use: Vec<&'p Op>,
}

impl<'a, 'p> Driver<'a, 'p> {
    fn emit(&mut self, force: bool) {
        if !force && self.last_emit.elapsed() < Duration::from_millis(100) {
            return;
        }
        self.last_emit = Instant::now();
        self.prog.bytes_done = self.ctx.bytes_done.load(Ordering::Relaxed);
        self.prog.current = self.ctx.current.lock().unwrap().clone();
        self.prog.paused = is_paused();
        (self.progress)(&self.prog);
    }

    fn record(&mut self, op: &'p Op, result: Result<Outcome, Failure>, retrying: bool) {
        self.prog.done += 1;
        match result {
            Ok(Outcome::Done(size)) => match op.action {
                Action::Copy => {
                    self.report.counts.copied += 1;
                    self.report.bytes += size;
                }
                Action::Mkdir => self.report.counts.created += 1,
                Action::Rename => self.report.counts.renamed += 1,
                Action::Delete | Action::Rmdir => self.report.counts.deleted += 1,
            },
            Ok(Outcome::Skipped(note)) => self.report.skipped.push(Skip { rel: op.rel.clone(), note }),
            Err(f) => {
                if self.ctx.cancel.load(Ordering::Relaxed) {
                    self.report.cancelled = true;
                } else if f.in_use && !retrying {
                    self.in_use.push(op);
                } else {
                    self.report.errors.push(OpError {
                        rel: op.rel.clone(),
                        action: op.action,
                        target: op.target,
                        message: f.message,
                        in_use: f.in_use,
                    });
                }
            }
        }
    }

    /// Runs `ops` with up to `workers` at a time, in order of starting.
    fn run(&mut self, ops: &[&'p Op], workers: usize, source: &(dyn Fn(&Op) -> Option<PathBuf> + Sync), retrying: bool) {
        if ops.is_empty() {
            return;
        }
        let next = AtomicUsize::new(0);
        let (tx, rx) = mpsc::channel::<(usize, Result<Outcome, Failure>)>();
        let ctx = self.ctx;
        let plan = self.plan;
        std::thread::scope(|s| {
            for _ in 0..workers.clamp(1, ops.len()) {
                let tx = tx.clone();
                let next = &next;
                s.spawn(move || loop {
                    if ctx.cancel.load(Ordering::Relaxed) || ctx.hold_while_paused().is_err() {
                        break;
                    }
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    let Some(op) = ops.get(i) else { break };
                    *ctx.current.lock().unwrap() = op.rel.clone();
                    let result = ctx.apply(op, plan, source(op).as_deref());
                    if tx.send((i, result)).is_err() {
                        break;
                    }
                });
            }
            drop(tx);
            loop {
                match rx.recv_timeout(Duration::from_millis(100)) {
                    Ok((i, result)) => {
                        self.record(ops[i], result, retrying);
                        self.emit(false);
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => self.emit(false),
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        });
        if self.ctx.cancel.load(Ordering::Relaxed) {
            self.report.cancelled = true;
        }
    }
}

/// Runs every step of `plan` except those whose id is in `excluded`.
pub fn execute(
    pair: &FolderPair,
    plan: &Plan,
    excluded: &HashSet<usize>,
    progress: &mut dyn FnMut(&Progress),
    cancel: &AtomicBool,
) -> RunReport {
    let started = Instant::now();
    let mut report = RunReport::new(&pair.id, &pair.name);
    report.warnings = plan.warnings.clone();
    report.skipped = plan.skipped.clone();

    let mut ops: Vec<&Op> = plan.ops.iter().filter(|o| !excluded.contains(&o.id)).collect();
    ops.sort_by_key(|o| order(o));
    report.planned = ops.len();

    let ctx = Ctx {
        cancel,
        bytes_done: AtomicU64::new(0),
        current: Mutex::new(String::new()),
        recycle: pair.options.use_recycle_bin,
        limiter: crate::protection::Limiter::new(&pair.options),
        archive: pair.options.archive.then(|| chrono::Local::now().format(ARCHIVE_STAMP).to_string()),
    };
    let total = ops.len();
    let bytes_total = ops.iter().filter(|o| o.action == Action::Copy).map(|o| o.size).sum();
    let mut d = Driver {
        ctx: &ctx,
        plan,
        report: &mut report,
        progress,
        prog: Progress {
            pair_id: pair.id.clone(),
            done: 0,
            total,
            bytes_done: 0,
            bytes_total,
            current: String::new(),
            paused: false,
        },
        last_emit: Instant::now() - Duration::from_secs(1),
        in_use: vec![],
    };
    d.emit(true);

    // Folders and renames first, one at a time (order matters); then copies, several at
    // once; then deletes, deepest folders last.
    let normal = |_: &Op| None;
    let first: Vec<&Op> = ops.iter().copied().filter(|o| matches!(o.action, Action::Mkdir | Action::Rename)).collect();
    let copies: Vec<&Op> = ops.iter().copied().filter(|o| o.action == Action::Copy).collect();
    let last: Vec<&Op> = ops.iter().copied().filter(|o| matches!(o.action, Action::Delete | Action::Rmdir)).collect();
    d.run(&first, 1, &normal, false);
    if !d.report.cancelled {
        d.run(&copies, pair.options.parallel_copies.clamp(1, 16) as usize, &normal, false);
    }

    // Files another program had open: read them from a shadow copy of the drive.
    let in_use = std::mem::take(&mut d.in_use);
    if !in_use.is_empty() && !d.report.cancelled {
        let note = |d: &mut Driver, ops: &[&Op], message: String| {
            for op in ops {
                d.report.errors.push(OpError {
                    rel: op.rel.clone(),
                    action: op.action,
                    target: op.target,
                    message: message.clone(),
                    in_use: true,
                });
            }
        };
        if !pair.options.copy_in_use {
            note(&mut d, &in_use, format!("{IN_USE}. Close it and run again, or turn on \"Copy files that are in use\" in the pair's options."));
        } else {
            let mut shadows = crate::shadow::Shadows::default();
            let mut mapped: Vec<(usize, PathBuf)> = vec![];
            let mut failed: Vec<(&Op, String)> = vec![];
            for op in &in_use {
                let root = match op.target {
                    Side::Left => &plan.right_root,
                    Side::Right => &plan.left_root,
                };
                match shadows.map(Path::new(root)) {
                    Ok(p) => mapped.push((op.id, p)),
                    Err(e) => failed.push((op, format!("{IN_USE}, and Twinfold couldn't make a shadow copy of the drive to read it from: {e}"))),
                }
            }
            for (op, message) in failed {
                note(&mut d, &[op], message);
            }
            let retry: Vec<&Op> = in_use.iter().copied().filter(|o| mapped.iter().any(|(id, _)| *id == o.id)).collect();
            let source = |op: &Op| mapped.iter().find(|(id, _)| *id == op.id).map(|(_, p)| p.clone());
            d.prog.done -= retry.len();
            d.run(&retry, pair.options.parallel_copies.clamp(1, 16) as usize, &source, true);
            drop(shadows);
        }
    }

    if !d.report.cancelled {
        d.run(&last, 1, &normal, false);
    }
    if !d.report.cancelled {
        d.prog.done = total;
    }
    *ctx.current.lock().unwrap() = String::new();
    d.emit(true);
    report.duration_ms = started.elapsed().as_millis() as u64;
    report
}
