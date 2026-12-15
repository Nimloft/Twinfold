//! Twinfold's sync engine: scan both folders, compare against the last snapshot,
//! plan (preview), then execute and take a new snapshot.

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

pub use exec::{conflict_copy_name, execute, is_paused, set_paused, Counts, OpError, Progress, RunReport, IN_USE, RESUME_MIN};
pub use filter::Filter;
pub use chrono::NaiveDateTime;
pub use health::{missed_runs, now_local, overdue, parse_local, HistoryEntry, Overdue, GRACE_MINUTES};
pub use model::*;
pub use plan::{plan, quick_equal, MTIME_TOLERANCE_MS};
pub use scan::{scan, Entry, Tree};
pub use state::{SnapEntry, Snapshot};
pub use restore::{archived_files, restore_file, ArchiveListing, ArchivedFile, RestoreTo, ARCHIVE_LIST_LIMIT};
pub use drives::{current_paths, drive_of, relocated};
pub use hooks::{after_sync, before_sync, HOOK_TIMEOUT};
pub use store::{drives_of, validate_pair, ImportSummary, PairLock, SettingsExport, SideSize, Store};
pub use synctoy::{parse_synctoy, synctoy_data_path, SyncToyPair};
pub use verify::{repair_plan, retry_plan, verify, VerifyProgress, VerifyReport};

use std::collections::HashSet;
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
    plan.delete_alert = delete_alert(pair, &plan);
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
/// was moved or a filter changed. The preview shows it; unattended runs stop.
pub fn delete_alert(pair: &FolderPair, plan: &Plan) -> Option<String> {
    let limit = pair.options.max_delete_percent;
    if limit == 0 {
        return None;
    }
    for (side, total) in [(Side::Left, plan.left_count), (Side::Right, plan.right_count)] {
        let n = plan.ops.iter().filter(|o| o.action == Action::Delete && o.target == side).count();
        if n >= MASS_DELETE_MIN && n * 100 > total.max(1) * limit as usize {
            let pct = n * 100 / total.max(1);
            return Some(format!(
                "This run would delete {} of the {} files on the {side} ({pct}%), more than this pair's \
                 limit of {limit}%.",
                count(n),
                count(total)
            ));
        }
    }
    None
}

/// Removes archive folders older than the pair's `archive_keep_days`.
fn prune_archives(pair: &FolderPair, report: &mut RunReport) {
    let days = pair.options.archive_keep_days;
    if !pair.options.archive || days == 0 {
        return;
    }
    let cutoff = chrono::Local::now().naive_local() - chrono::Duration::days(days as i64);
    for root in [&pair.left, &pair.right] {
        let Ok(items) = std::fs::read_dir(Path::new(root).join(ARCHIVE_DIR)) else { continue };
        for item in items.flatten() {
            let name = item.file_name().to_string_lossy().into_owned();
            let Ok(t) = chrono::NaiveDateTime::parse_from_str(&name, exec::ARCHIVE_STAMP) else { continue };
            if t < cutoff && item.path().is_dir() {
                if let Err(e) = std::fs::remove_dir_all(item.path()) {
                    report.warnings.push(format!("Couldn't remove old archive {name}: {e}"));
                }
            }
        }
    }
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
    let _lock = match store.lock_pair(&pair.id) {
        Ok(lock) => lock,
        Err(e) => return RunReport::failed(&pair.id, &pair.name, e),
    };
    let (pair, _) = follow_drives(pair, store);
    let pair = &pair;
    set_paused(false);
    let mut report = execute(pair, plan, excluded, progress, cancel);
    set_paused(false);
    store.remember_drives(pair);
    prune_archives(pair, &mut report);
    match scan_both(pair) {
        Ok((left, right)) => {
            let next = Snapshot::refresh(&history(pair, store), &left, &right);
            if let Err(e) = store.save_snapshot(&pair.id, &next) {
                report.warnings.push(format!("Couldn't save sync history: {e}"));
            }
        }
        Err(e) => report.warnings.push(format!("Couldn't update sync history: {e}")),
    }
    report
}

/// Preview + run in one go, for "Run" without a preview, scheduled runs and the command
/// line. Nobody sees this preview, so a run that trips the mass-delete check stops.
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
        Ok(plan) => match &plan.delete_alert {
            Some(alert) if !allow_mass_delete => RunReport::failed(&pair.id, &pair.name, mass_delete_stop(alert)),
            _ => run(pair, &plan, &HashSet::new(), store, progress, cancel),
        },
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
