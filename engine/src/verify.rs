//! Checks that a backup really matches: reads every file both sides think are the same
//! and compares the bytes. Catches silent corruption, bit rot and failing drives that
//! sizes and dates alone can't.

use crate::model::*;
use crate::plan::quick_equal;
use crate::scan::abs;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VerifyReport {
    pub pair_id: String,
    pub finished_at: String,
    pub duration_ms: u64,
    /// Files compared byte for byte.
    pub checked: usize,
    pub bytes: u64,
    /// Files whose sizes and dates match but whose contents don't.
    pub different: Vec<String>,
    /// Files that couldn't be read on one side, with the reason.
    pub unreadable: Vec<String>,
    /// Files that differ in size or date: not checked, the next run syncs them anyway.
    pub pending: usize,
    pub cancelled: bool,
}

impl VerifyReport {
    pub fn ok(&self) -> bool {
        self.different.is_empty() && self.unreadable.is_empty() && !self.cancelled
    }

    pub fn summary(&self) -> String {
        let mut s = format!("{} files checked ({})", count(self.checked), human_bytes(self.bytes));
        if !self.different.is_empty() {
            s += &format!(", {} different", count(self.different.len()));
        }
        if !self.unreadable.is_empty() {
            s += &format!(", {} unreadable", count(self.unreadable.len()));
        }
        if self.cancelled {
            s = format!("Stopped early — {s}");
        }
        s
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct VerifyProgress {
    pub pair_id: String,
    pub files_done: usize,
    pub files_total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub current: String,
}

enum Compare {
    Same,
    Different,
    Unreadable(String),
    Cancelled,
}

fn read_full(f: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

fn compare(a: &Path, b: &Path, cancel: &AtomicBool, on_bytes: &mut dyn FnMut(u64)) -> Compare {
    let open = |p: &Path| File::open(p).map_err(|e| format!("{}: {e}", p.display()));
    let (mut fa, mut fb) = match (open(a), open(b)) {
        (Ok(x), Ok(y)) => (x, y),
        (Err(e), _) | (_, Err(e)) => return Compare::Unreadable(e),
    };
    let mut ba = vec![0u8; 1 << 20];
    let mut bb = vec![0u8; 1 << 20];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Compare::Cancelled;
        }
        let na = match read_full(&mut fa, &mut ba) {
            Ok(n) => n,
            Err(e) => return Compare::Unreadable(format!("{}: {e}", a.display())),
        };
        let nb = match read_full(&mut fb, &mut bb) {
            Ok(n) => n,
            Err(e) => return Compare::Unreadable(format!("{}: {e}", b.display())),
        };
        if na != nb || ba[..na] != bb[..nb] {
            return Compare::Different;
        }
        if na == 0 {
            return Compare::Same;
        }
        on_bytes(na as u64);
    }
}

/// Compares the contents of every file that's on both sides with the same size and date.
pub fn verify(
    pair: &FolderPair,
    progress: &mut dyn FnMut(&VerifyProgress),
    cancel: &AtomicBool,
) -> Result<VerifyReport, String> {
    let started = Instant::now();
    let (left, right) = crate::scan_both(pair)?;
    let mut report = VerifyReport { pair_id: pair.id.clone(), ..Default::default() };
    let mut todo = vec![];
    for (key, l) in &left.entries {
        let Some(r) = right.entries.get(key) else { continue };
        if l.is_dir || r.is_dir {
            continue;
        }
        if l.stamp.size == r.stamp.size && quick_equal(&l.stamp, &r.stamp) {
            todo.push((l.rel.clone(), r.rel.clone(), l.stamp.size));
        } else {
            report.pending += 1;
        }
    }
    let mut p = VerifyProgress {
        pair_id: pair.id.clone(),
        files_done: 0,
        files_total: todo.len(),
        bytes_done: 0,
        bytes_total: todo.iter().map(|t| t.2).sum(),
        current: String::new(),
    };
    let mut last = Instant::now();
    progress(&p);
    for (lrel, rrel, _) in &todo {
        p.current = lrel.clone();
        let base = p.bytes_done;
        let mut seen = 0u64;
        let outcome = compare(&abs(&left.root, lrel), &abs(&right.root, rrel), cancel, &mut |n| {
            seen += n;
            if last.elapsed().as_millis() >= 100 {
                last = Instant::now();
                progress(&VerifyProgress { bytes_done: base + seen, ..p.clone() });
            }
        });
        match outcome {
            Compare::Cancelled => {
                report.cancelled = true;
                break;
            }
            Compare::Same => {}
            Compare::Different => report.different.push(lrel.clone()),
            Compare::Unreadable(e) => report.unreadable.push(e),
        }
        report.checked += 1;
        report.bytes += seen;
        p.files_done += 1;
        p.bytes_done = base + seen;
    }
    p.current.clear();
    progress(&p);
    report.duration_ms = started.elapsed().as_millis() as u64;
    report.finished_at = chrono::Local::now().to_rfc3339();
    Ok(report)
}

/// A plan that copies just these files again, each to the side given (for files that
/// were open in another program last time).
pub fn retry_plan(pair: &FolderPair, items: &[(String, Side)]) -> Result<Plan, String> {
    let (left, right) = crate::scan_both(pair)?;
    let mut ops = vec![];
    for (rel, target) in items {
        let (src, dst) = match target {
            Side::Right => (&left, &right),
            Side::Left => (&right, &left),
        };
        let key = crate::scan::key_of(rel);
        let Some(s) = src.entries.get(&key).filter(|s| !s.is_dir) else { continue };
        let existing = dst.entries.get(&key);
        if existing.is_some_and(|d| d.is_dir) {
            continue;
        }
        ops.push(Op {
            id: ops.len(),
            action: Action::Copy,
            target: *target,
            rel: s.rel.clone(),
            from_rel: None,
            size: s.stamp.size,
            reason: Reason::Changed,
            note: Some("Was open in another program".into()),
            expect: existing.map(|d| d.stamp),
            conflict: None,
        });
    }
    Ok(Plan {
        pair_id: pair.id.clone(),
        mode: pair.mode,
        left_root: pair.left.clone(),
        right_root: pair.right.clone(),
        created_at: chrono::Local::now().to_rfc3339(),
        has_history: true,
        left_count: left.file_count(),
        right_count: right.file_count(),
        ops,
        skipped: vec![],
        warnings: vec![],
        delete_alert: None,
        change_alert: None,
        suspicious: vec![],
        held: 0,
        notes: vec![],
    })
}

/// A plan that copies the given files from `from` over the other side, for files
/// that verification found different. Echo and Contribute only copy left to right.
pub fn repair_plan(pair: &FolderPair, rels: &[String], from: Side) -> Result<Plan, String> {
    if pair.mode != Mode::Synchronize && from == Side::Right {
        return Err(format!("{} only copies from left to right.", pair.mode.label()));
    }
    let (left, right) = crate::scan_both(pair)?;
    let (src, dst) = match from {
        Side::Left => (&left, &right),
        Side::Right => (&right, &left),
    };
    let mut ops = vec![];
    for rel in rels {
        let key = crate::scan::key_of(rel);
        let (Some(s), Some(d)) = (src.entries.get(&key), dst.entries.get(&key)) else { continue };
        if s.is_dir || d.is_dir {
            continue;
        }
        ops.push(Op {
            id: ops.len(),
            action: Action::Copy,
            target: from.other(),
            rel: s.rel.clone(),
            from_rel: None,
            size: s.stamp.size,
            reason: Reason::Changed,
            note: Some("Contents didn't match when checked".into()),
            expect: Some(d.stamp),
            conflict: None,
        });
    }
    Ok(Plan {
        pair_id: pair.id.clone(),
        mode: pair.mode,
        left_root: pair.left.clone(),
        right_root: pair.right.clone(),
        created_at: chrono::Local::now().to_rfc3339(),
        has_history: true,
        left_count: left.file_count(),
        right_count: right.file_count(),
        ops,
        skipped: vec![],
        warnings: vec![],
        delete_alert: None,
        change_alert: None,
        suspicious: vec![],
        held: 0,
        notes: vec![],
    })
}
