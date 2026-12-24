//! Twinfold's sync engine: scan both folders, compare against the last snapshot,
//! plan (preview), then execute and take a new snapshot.

mod build_dirs;
mod content;
mod protection;
mod points;
pub use points::{restore_point, restore_points, RestorePoint};
mod drives;
mod exec;
mod filter;
mod health;
mod hooks;
mod model;
mod plan;
mod restore;
mod scan;
mod shadow;
mod state;
mod store;
mod synctoy;
mod verify;

pub use build_dirs::{find_build_dirs, in_build_dir, BUILD_DIRS};
pub use exec::{conflict_copy_name, execute, is_paused, set_paused, Counts, OpError, Progress, RunReport, HELD_PREFIX, IN_USE, RESUME_MIN};
pub use filter::Filter;
pub use chrono::NaiveDateTime;
pub use health::{missed_runs, now_local, overdue, parse_local, HistoryEntry, Overdue, GRACE_MINUTES};
pub use model::*;
pub use plan::{plan, quick_equal, MTIME_TOLERANCE_MS};
pub use scan::{scan, Entry, Tree};
pub use state::{Review, SnapEntry, Snapshot};
pub use restore::{archived_files, restore_file, ArchiveListing, ArchivedFile, RestoreTo, ARCHIVE_LIST_LIMIT};
pub use drives::{current_paths, drive_of, relocated};
pub use hooks::{after_sync, before_sync, HOOK_TIMEOUT};
pub use store::{drives_of, validate_pair, ImportSummary, PairLock, SettingsExport, SideSize, Store};
pub use synctoy::{parse_synctoy, synctoy_data_path, SyncToyPair};
pub use verify::{repair_plan, retry_plan, verify, VerifyProgress, VerifyReport};

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::atomic::AtomicBool;

fn scan_both(pair: &FolderPair) -> Result<(Tree, Tree), String> {
    let filter = Filter::new(&pair.options)?;
    let left = scan(Path::new(&pair.left), &filter)
        .map_err(|e| format!("Can't open the left folder ({}): {e}", pair.left))?;
    let right = scan(Path::new(&pair.right), &filter)
        .map_err(|e| format!("Can't open the right folder ({}): {e}", pair.right))?;
    Ok((left, right))
}

fn history(pair: &FolderPair, store: &Store) -> Snapshot {
    let snap = store.load_snapshot(&pair.id);
    if snap.matches(&pair.left, &pair.right) {
        snap
    } else {
        Snapshot::default()
    }
}

/// The pair as it is now: if a folder's drive came back under another letter, the pair
/// is pointed at the new letter (and saved), and the notes say what changed.
fn follow_drives(pair: &FolderPair, store: &Store) -> (FolderPair, Vec<String>) {
    match drives::relocated(pair) {
        Some((moved, notes)) => {
            let _ = store.relocate(pair, &moved, &notes);
            (moved, notes)
        }
        None => (pair.clone(), vec![]),
    }
}

/// Scans both sides and works out what a run would do. Changes nothing in the folders.
/// If a folder's drive changed letter, the pair is updated to follow it.
pub fn preview(pair: &FolderPair, store: &Store) -> Result<Plan, String> {
    let (pair, notes) = follow_drives(pair, store);
    let pair = &pair;
    let (left, right) = scan_both(pair)?;
    let snap = history(pair, store);
    // A side that's suddenly empty is far more likely an unplugged drive or a
    // remapped share than a deliberate delete-everything.
    if !snap.entries.is_empty() {
        for (label, tree) in [("left", &left), ("right", &right)] {
            if tree.entries.is_empty() && tree.unreadable.is_empty() && tree.held.is_empty() {
                return Err(format!(
                    "The {label} folder is empty, but it had files at the last run. If the drive \
                     was disconnected, reconnect it. If you emptied it on purpose, use \"Forget sync \
                     history\" and run again (nothing will be deleted)."
                ));
            }
        }
    }
    let mut plan = plan(pair, &left, &right, &snap);
    plan.delete_alert = delete_alert(pair, &plan, snap.review);
    let found = protection::inspect(pair, &plan, &snap, &left, &right);
    plan.change_alert = found.alert;
    plan.suspicious = found.suspicious;
    plan.notes = notes;
    if plan.held > 0 {
        plan.notes.push(format!(
            "{} file{} left alone because of this pair's size or date limits.",
            count(plan.held),
            if plan.held == 1 { " is" } else { "s are" }
        ));
    }
    Ok(plan)
}

/// Spots a run that would delete a large share of one side, e.g. because a folder
/// was moved or a filter changed. The preview shows it; unattended runs only copy new files.
/// While an earlier blocked run is waiting for review, the share is of the files there were then.
pub fn delete_alert(pair: &FolderPair, plan: &Plan, review: Option<Review>) -> Option<String> {
    let limit = pair.options.max_delete_percent;
    if limit == 0 {
        return None;
    }
    let then = |now: usize, side: fn(Review) -> usize| review.map_or(now, |r| side(r).min(now));
    let totals = [(Side::Left, then(plan.left_count, |r| r.left)), (Side::Right, then(plan.right_count, |r| r.right))];
    for (side, total) in totals {
        let n = plan.ops.iter().filter(|o| o.action == Action::Delete && o.target == side).count();
        if n >= MASS_DELETE_MIN && n * 100 > total.max(1) * limit as usize {
            let pct = n * 100 / total.max(1);
            return Some(format!(
                "This run would delete {} of the {} files on the {side} ({pct}%), more than this pair's \
                 limit of {limit}%.{}",
                count(n),
                count(total),
                describe_deletes(plan, side)
            ));
        }
    }
    None
}

/// What a large delete is made of: the biggest top-level folders, those that are going
/// altogether, and how much of it can be rebuilt.
fn describe_deletes(plan: &Plan, side: Side) -> String {
    let mut folders = BTreeMap::<&str, usize>::new();
    let mut gone = vec![];
    let mut build = 0;
    for op in plan.ops.iter().filter(|o| o.target == side) {
        match (op.action, op.rel.split_once('/')) {
            (Action::Delete, Some((top, _))) => {
                *folders.entry(top).or_default() += 1;
                build += usize::from(in_build_dir(&op.rel));
            }
            (Action::Rmdir, None) => gone.push(op.rel.as_str()),
            _ => {}
        }
    }
    let list = |mut names: Vec<String>, total: usize| {
        names.truncate(3);
        if total > 3 {
            names.push(format!("{} more", total - 3));
        }
        names.join(", ")
    };
    let mut top: Vec<(&str, usize)> = folders.iter().map(|(k, n)| (*k, *n)).collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    gone.retain(|g| folders.contains_key(g));
    gone.sort_by_key(|g| std::cmp::Reverse(folders[g]));
    let mut out = String::new();
    if !top.is_empty() {
        let names = top.iter().map(|(k, n)| format!("{k} ({})", count(*n))).collect();
        out += &format!(" Deleted from: {}.", list(names, top.len()));
    }
    if !gone.is_empty() {
        out += &format!(
            " No longer on the {}: {}.",
            side.other(),
            list(gone.iter().map(|g| g.to_string()).collect(), gone.len())
        );
    }
    if build > 0 {
        out += &format!(" {} of them are in build or dependency folders.", count(build));
    }
    out
}

/// Executes `plan` (minus the `excluded` step ids) and records the new snapshot.
pub fn run(
    pair: &FolderPair,
    plan: &Plan,
    excluded: &HashSet<usize>,
    store: &Store,
    progress: &mut dyn FnMut(&Progress),
    cancel: &AtomicBool,
) -> RunReport {
    run_held(pair, plan, excluded, store, progress, cancel, None)
}

/// The steps of a blocked plan that can't lose anything: copies of files the other side
/// doesn't have, and the folders for them. Suspicious ones are left out too.
fn is_safe(op: &Op, suspicious: &HashSet<usize>) -> bool {
    match op.action {
        Action::Copy => op.expect.is_none() && op.conflict.is_none() && !suspicious.contains(&op.id),
        Action::Mkdir => true,
        Action::Rename | Action::Delete | Action::Rmdir => false,
    }
}

/// Runs a plan nobody has looked at. If a safety check blocks it, only new files are copied
/// and the rest waits for review.
pub fn run_unreviewed(
    pair: &FolderPair,
    plan: &Plan,
    store: &Store,
    progress: &mut dyn FnMut(&Progress),
    cancel: &AtomicBool,
    allow_mass_delete: bool,
) -> RunReport {
    let deletes = plan.delete_alert.as_ref().filter(|_| !allow_mass_delete);
    if plan.change_alert.is_none() && deletes.is_none() {
        return run(pair, plan, &HashSet::new(), store, progress, cancel);
    }
    let suspicious = plan.suspicious.iter().copied().collect();
    let excluded: HashSet<usize> = plan.ops.iter().filter(|o| !is_safe(o, &suspicious)).map(|o| o.id).collect();
    let copies = plan.ops.iter().any(|o| o.action == Action::Copy && !excluded.contains(&o.id));
    if !copies {
        return RunReport::failed(&pair.id, &pair.name, match (&plan.change_alert, deletes) {
            (Some(alert), _) => alert.clone(),
            (None, Some(alert)) => mass_delete_stop(alert),
            (None, None) => unreachable!("checked above"),
        });
    }
    let why: Vec<&str> = plan.change_alert.iter().chain(deletes).map(String::as_str).collect();
    run_held(pair, plan, &excluded, store, progress, cancel, Some(why.join(" ")))
}

/// `held` says why `excluded` was left out of a run that a safety check blocked.
fn run_held(
    pair: &FolderPair,
    plan: &Plan,
    excluded: &HashSet<usize>,
    store: &Store,
    progress: &mut dyn FnMut(&Progress),
    cancel: &AtomicBool,
    held: Option<String>,
) -> RunReport {
    let _lock = match store.lock_pair(&pair.id) {
        Ok(lock) => lock,
        Err(e) => return RunReport::failed(&pair.id, &pair.name, e),
    };
    let (pair, _) = follow_drives(pair, store);
    let pair = &pair;
    set_paused(false);
    // Copying new files replaces nothing, so there's nothing to go back to.
    if held.is_none() && pair.options.archive && pair.options.restore_points {
        if let Err(e) = points::capture(pair, plan, excluded, progress, cancel) {
            return RunReport::failed(&pair.id, &pair.name, format!("Could not save a restore point. Sync stopped. {e}"));
        }
    }
    let mut report = execute(pair, plan, excluded, progress, cancel);
    report.held = held;
    set_paused(false);
    store.remember_drives(pair);
    if report.ok() { points::prune(pair, &mut report); }
    match scan_both(pair) {
        Ok((left, right)) => {
            let old = history(pair, store);
            let mut next = Snapshot::refresh(&old, &left, &right);
            if report.held.is_some() {
                let now = Review { left: plan.left_count, right: plan.right_count, files: old.file_count() };
                next.review = Some(old.review.map_or(now, |r| Review {
                    left: r.left.min(now.left),
                    right: r.right.min(now.right),
                    files: r.files.min(now.files),
                }));
            } else if report.ok() && excluded.is_empty() {
                next.review = None;
            }
            if let Err(e) = store.save_snapshot(&pair.id, &next) {
                report.warnings.push(format!("Couldn't save sync history: {e}"));
            }
        }
        Err(e) => report.warnings.push(format!("Couldn't update sync history: {e}")),
    }
    report
}

/// Preview + run in one go, for "Run" without a preview, scheduled runs and the command
/// line. Nobody sees this preview, so a run that trips a safety check only copies new files.
pub fn sync_now(
    pair: &FolderPair,
    store: &Store,
    progress: &mut dyn FnMut(&Progress),
    cancel: &AtomicBool,
) -> RunReport {
    sync_now_with(pair, store, progress, cancel, false)
}

/// Like [`sync_now`]; `allow_mass_delete` carries out a run the mass-delete check would stop.
/// Runs the pair's before- and after-sync commands around it.
pub fn sync_now_with(
    pair: &FolderPair,
    store: &Store,
    progress: &mut dyn FnMut(&Progress),
    cancel: &AtomicBool,
    allow_mass_delete: bool,
) -> RunReport {
    let before = match before_sync(pair) {
        Ok(w) => w,
        Err(e) => {
            let mut report = RunReport::failed(&pair.id, &pair.name, e);
            after_sync(pair, &mut report);
            return report;
        }
    };
    let mut report = match preview(pair, store) {
        Ok(plan) => run_unreviewed(pair, &plan, store, progress, cancel, allow_mass_delete),
        Err(e) => RunReport::failed(&pair.id, &pair.name, e),
    };
    report.warnings.extend(before);
    after_sync(pair, &mut report);
    report
}

/// Why an unattended run stopped before a mass delete.
pub fn mass_delete_stop(alert: &str) -> String {
    format!(
        "Stopped before changing anything. {alert} Preview the pair in Twinfold and run it from there if \
         that's what you want, or raise the limit in the pair's options."
    )
}
