use crate::content;
use crate::scan::{abs, Tree};
use crate::{Action, FolderPair, Op, Options, Plan, Side, Snapshot};
use chrono::Timelike;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};

/// This many files with the same trait count as a batch.
const BATCH: usize = 5;
/// Checking contents reads the start of two files each, so look at no more than this many.
const MAX_INSPECTED: usize = 400;

pub struct Findings {
    /// Why someone should look before this plan runs.
    pub alert: Option<String>,
    /// Ids of steps that would copy a suspicious new file. Held back when a run is blocked.
    pub suspicious: Vec<usize>,
}

/// Compare the proposed writes with the last common file set. New files alone
/// should never block an initial import.
///
/// An added extension only counts when the longer name is new since the last sync and
/// the original is gone from the side being copied from, as when ransomware turns
/// `a.docx` into `a.docx.locked`. Build tools keep both (`a.dll` and `a.dll.lib`).
/// Where the original is still there, or a file kept its name, its contents decide.
pub fn inspect(pair: &FolderPair, plan: &Plan, snap: &Snapshot, left: &Tree, right: &Tree) -> Findings {
    let mut found = Findings { alert: None, suspicious: vec![] };
    if !pair.options.guard_changes || !plan.has_history {
        return found;
    }
    let mut changed = 0;
    let mut extensions = BTreeMap::<String, usize>::new();
    // (step, the file it would copy, an earlier version or the original to compare it with)
    let mut to_read: Vec<(&Op, PathBuf, PathBuf)> = vec![];
    // New files named after a known one.
    let mut offshoots = vec![];
    for op in &plan.ops {
        let (source, target) = match op.target {
            Side::Left => (right, left),
            Side::Right => (left, right),
        };
        let replaces = op.action == Action::Copy && op.expect.is_some();
        if op.action == Action::Rename || replaces {
            changed += 1;
        }
        if replaces {
            to_read.push((op, abs(&source.root, &op.rel), abs(&target.root, &op.rel)));
        }
        if !matches!(op.action, Action::Rename | Action::Copy) {
            continue;
        }
        let key = op.rel.to_lowercase();
        let Some((base, ext)) = key.rsplit_once('.') else { continue };
        let known = |k: &str| snap.entries.contains_key(k);
        if ext.contains('/') || ext.is_empty() || !known(base) || known(&key) {
            continue;
        }
        if op.action == Action::Copy {
            offshoots.push(op.id);
        }
        // A file that couldn't be read or is over a limit still exists.
        if !source.entries.contains_key(base) && !source.ignored(base) {
            *extensions.entry(ext.to_owned()).or_default() += 1;
            found.suspicious.push(op.id);
        } else if op.action == Action::Copy && ext != "br" {
            // (Brotli files, which web builds put next to the original, have no signature.)
            to_read.push((op, abs(&source.root, &op.rel), abs(&source.root, base)));
        }
    }

    to_read.retain(|(op, ..)| op.size >= content::MIN_SAMPLE as u64);
    let every = to_read.len().div_ceil(MAX_INSPECTED).max(1);
    let scrambled: Vec<&Op> = to_read
        .iter()
        .step_by(every)
        .filter(|(_, new, old)| {
            content::head(new).is_some_and(|b| content::looks_encrypted(&b))
                && content::head(old).is_some_and(|b| content::looks_ordinary(&b))
        })
        .map(|(op, ..)| *op)
        .collect();
    if scrambled.len() >= BATCH {
        // Not every file was read, so don't trust the others like them either.
        found.suspicious = offshoots;
    } else {
        found.suspicious.extend(scrambled.iter().filter(|o| o.expect.is_none()).map(|o| o.id));
    }

    let previous = snap.file_count().max(1);
    let previous = snap.review.map_or(previous, |r| r.files.clamp(1, previous));
    let reason = if let Some((ext, n)) = extensions.into_iter().filter(|(_, n)| *n >= BATCH).max_by_key(|(_, n)| *n) {
        format!("{n} familiar filenames now have an extra .{ext} extension")
    } else if scrambled.len() >= BATCH {
        let names: Vec<&str> = scrambled.iter().take(3).map(|o| o.rel.as_str()).collect();
        format!(
            "{}{} files look encrypted or scrambled, unlike their earlier versions, such as {}",
            if every > 1 { "at least " } else { "" },
            scrambled.len(),
            names.join(", ")
        )
    } else if changed >= 20 && changed * 100 >= previous * 40 {
        format!("{changed} files would be replaced or renamed after a sync with {previous} files")
    } else {
        return found;
    };
    found.alert = Some(format!(
        "Unusual changes: {reason}. Check for ransomware or unintended edits before approving the preview. \
         Until then, automatic runs only copy new files."
    ));
    found
}

fn active(hour: u32, start: u32, end: u32) -> bool {
    if start < end {
        (start..end).contains(&hour)
    } else {
        hour >= start || hour < end
    }
}

/// A single reservation clock shared by the parallel copy workers.
pub struct Limiter {
    next: Mutex<Instant>,
    rate: u32,
    start: u32,
    end: u32,
}
impl Limiter {
    pub fn new(o: &Options) -> Self {
        Self {
            next: Mutex::new(Instant::now()),
            rate: o.limit_mib,
            start: o.limit_start % 24,
            end: o.limit_end % 24,
        }
    }
    pub fn wait(&self, n: usize, cancel: &AtomicBool) -> Result<(), String> {
        if self.rate == 0 || !active(chrono::Local::now().hour(), self.start, self.end) {
            return Ok(());
        }
        let until = {
            let mut next = self.next.lock().unwrap();
            *next = (*next).max(Instant::now())
                + Duration::from_secs_f64(n as f64 / (self.rate as f64 * 1048576.0));
            *next
        };
        while Instant::now() < until {
            if cancel.load(Ordering::Relaxed) {
                return Err("Cancelled".into());
            }
            std::thread::sleep(
                until
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(50)),
            );
        }
        Ok(())
    }
}
#[test]
fn time_windows() {
    assert!(active(1, 22, 6) && active(23, 22, 6) && !active(6, 22, 6));
    assert!(active(9, 9, 17) && !active(17, 9, 17) && active(4, 0, 0));
}
