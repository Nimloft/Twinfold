use crate::{Action, FolderPair, Options, Plan, Snapshot};
use chrono::Timelike;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};

/// Compare the proposed writes with the last common file set. New files alone
/// should never block an initial import.
pub fn alert(pair: &FolderPair, plan: &Plan, snap: &Snapshot) -> Option<String> {
    if !pair.options.guard_changes || !plan.has_history {
        return None;
    }
    let mut changed = 0;
    let mut extensions = HashMap::<String, usize>::new();
    for op in &plan.ops {
        if op.action == Action::Rename || (op.action == Action::Copy && op.expect.is_some()) {
            changed += 1;
        }
        if matches!(op.action, Action::Rename | Action::Copy) {
            if let Some((base, ext)) = op.rel.to_lowercase().rsplit_once('.') {
                if !ext.contains('/') && !ext.is_empty() && snap.entries.contains_key(base) {
                    *extensions.entry(ext.to_owned()).or_default() += 1;
                }
            }
        }
    }
    let previous = snap.entries.values().filter(|e| !e.dir).count().max(1);
    let reason = if let Some((ext, n)) = extensions.into_iter().find(|(_, n)| *n >= 5) {
        format!("{n} familiar filenames now have an extra .{ext} extension")
    } else if changed >= 20 && changed * 100 >= previous * 40 {
        format!("{changed} files would be replaced or renamed after a sync with {previous} files")
    } else {
        return None;
    };
    Some(format!("Unusual changes: {reason}. Check for ransomware or unintended edits before approving the preview. Automatic runs are blocked."))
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
