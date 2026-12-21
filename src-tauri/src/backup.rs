//! Commands for looking after backups: the overview, restoring archived versions,
//! checking contents, and choosing the winner of a conflict.

use crate::{state, AppState};
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use twinfold_engine as eng;

// ---------- drives ----------

#[derive(Clone, Serialize)]
pub struct Space {
    pub free: u64,
    pub total: u64,
}

/// Free and total space on the drive or share holding `path`, if it's reachable.
pub fn space(path: &Path) -> Option<Space> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let (mut free, mut total, mut _all_free) = (0u64, 0u64, 0u64);
    // SAFETY: a NUL-terminated path and three valid out-pointers.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, &mut _all_free) };
    (ok != 0 && total > 0).then_some(Space { free, total })
}

/// The sides a pair writes its backup to: the right for Echo and Contribute, both for Synchronize.
pub fn destinations(pair: &eng::FolderPair) -> Vec<(eng::Side, String)> {
    let mut v = vec![(eng::Side::Right, pair.right.clone())];
    if pair.mode == eng::Mode::Synchronize {
        v.insert(0, (eng::Side::Left, pair.left.clone()));
    }
    v
}

/// Whether Twinfold is expected to run this pair without being asked.
pub fn runs_by_itself(pair: &eng::FolderPair) -> bool {
    pair.schedule.enabled || pair.auto.on_connect || pair.auto.watch
}

fn last_success(history: &[eng::HistoryEntry]) -> Option<String> {
    history.iter().rev().find(|h| h.ok).map(|h| h.at.clone())
}

fn days_since(iso: &str) -> Option<i64> {
    let at = chrono::DateTime::parse_from_rfc3339(iso).ok()?;
    Some((chrono::Local::now().fixed_offset() - at).num_days())
}

/// Things worth a warning that aren't schedule problems: no successful run for a
/// while, or a backup drive running out of room.
pub fn pair_warnings(store: &eng::Store, pair: &eng::FolderPair, settings: &eng::AppSettings) -> Vec<String> {
    let mut out = vec![];
    if settings.stale_days > 0 && runs_by_itself(pair) {
        let history = store.load_history(pair);
        if let Some(days) = last_success(&history).as_deref().and_then(days_since) {
            if days >= settings.stale_days as i64 {
                out.push(format!("Nothing has been synced successfully for {days} days."));
            }
        }
    }
    if settings.low_space_percent > 0 {
        for (_, root) in destinations(pair) {
            if let Some(s) = space(Path::new(&root)) {
                let pct = s.free.saturating_mul(100) / s.total;
                if pct < settings.low_space_percent as u64 {
                    out.push(format!(
                        "The drive holding {root} is almost full: {} free of {} ({pct}%).",
                        eng::human_bytes(s.free),
                        eng::human_bytes(s.total)
                    ));
                }
            }
        }
    }
    out
}

// ---------- overview ----------

#[derive(Serialize)]
pub struct Destination {
    side: eng::Side,
    root: String,
    available: bool,
    space: Option<Space>,
    forecast: Option<String>,
}

#[derive(Serialize)]
pub struct VerifySummary {
    finished_at: String,
    ok: bool,
    summary: String,
}

#[derive(Serialize)]
pub struct PairOverview {
    pair_id: String,
    left_available: bool,
    right_available: bool,
    /// Files and bytes on each side at the end of the last run.
    size: Option<(eng::SideSize, eng::SideSize)>,
    last_success: Option<String>,
    runs_30_days: usize,
    failed_30_days: usize,
    destinations: Vec<Destination>,
    verify: Option<VerifySummary>,
}

fn overview_of(store: &eng::Store, pair: &eng::FolderPair) -> PairOverview {
    let history = store.load_history(pair);
    let month_ago = chrono::Local::now().fixed_offset() - chrono::Duration::days(30);
    let recent: Vec<&eng::HistoryEntry> = history
        .iter()
        .filter(|h| chrono::DateTime::parse_from_rfc3339(&h.at).is_ok_and(|t| t >= month_ago))
        .collect();
    PairOverview {
        pair_id: pair.id.clone(),
        left_available: Path::new(&pair.left).is_dir(),
        right_available: Path::new(&pair.right).is_dir(),
        size: store.pair_size(pair),
        last_success: last_success(&history),
        runs_30_days: recent.len(),
        failed_30_days: recent.iter().filter(|h| !h.ok).count(),
        destinations: destinations(pair)
            .into_iter()
            .map(|(side, root)| Destination {
                side,
                available: Path::new(&root).is_dir(),
                forecast: crate::forecast::estimate(store, pair, side, &root),
                space: space(Path::new(&root)),
                root,
            })
            .collect(),
        verify: store.load_verify(&pair.id).map(|v| VerifySummary { finished_at: v.finished_at.clone(), ok: v.ok(), summary: v.summary() }),
    }
}

#[tauri::command]
pub async fn overview(app: AppHandle) -> Result<Vec<PairOverview>, String> {
    let store = state(&app).store.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let pairs = store.load_pairs()?;
        Ok(pairs.iter().map(|p| overview_of(&store, p)).collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------- restore ----------

#[tauri::command]
pub async fn list_archive(app: AppHandle, id: String) -> Result<eng::ArchiveListing, String> {
    let store = state(&app).store.clone();
    tauri::async_runtime::spawn_blocking(move || Ok(eng::archived_files(&store.find_pair(&id)?)))
        .await
        .map_err(|e| e.to_string())?
}

/// Puts the version archived on `side` back on `to_side`, or copies it into `to_folder`.
/// Returns where the file ended up.
#[tauri::command]
pub async fn restore_version(
    app: AppHandle,
    id: String,
    side: eng::Side,
    version: String,
    rel: String,
    to_side: eng::Side,
    to_folder: Option<String>,
) -> Result<String, String> {
    let store = state(&app).store.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let pair = store.find_pair(&id)?;
        let _lock = store.lock_pair(&pair.id).map_err(|_| "This pair is syncing. Try again when it's finished.".to_string())?;
        let dest = match &to_folder {
            Some(f) => eng::RestoreTo::Folder(Path::new(f)),
            None => eng::RestoreTo::Side(to_side),
        };
        let to = eng::restore_file(&pair, side, &version, &rel, dest)?;
        store.log_line(&format!("{}: restored {rel} from the {side} archive ({version}) to {}", pair.name, to.display()));
        Ok(to.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------- verify ----------

#[tauri::command]
pub fn last_verify(app: AppHandle, id: String) -> Option<eng::VerifyReport> {
    state(&app).store.load_verify(&id)
}

/// Compares the contents of both sides. Progress arrives as "verify-progress" events;
/// `cancel` stops it.
#[tauri::command]
pub async fn verify_pair(app: AppHandle, id: String) -> Result<eng::VerifyReport, String> {
    let (store, cancel, busy) = {
        let st = state(&app);
        if st.busy.swap(true, Ordering::SeqCst) {
            return Err("A sync is running. Check the backup when it's finished.".into());
        }
        st.cancel.store(false, Ordering::SeqCst);
        (st.store.clone(), st.cancel.clone(), st.busy.clone())
    };
    let emitter = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let pair = store.find_pair(&id)?;
        let _lock = store.lock_pair(&pair.id)?;
        let mut last = Instant::now() - Duration::from_secs(1);
        let report = eng::verify(
            &pair,
            &mut |p: &eng::VerifyProgress| {
                if last.elapsed() >= Duration::from_millis(80) || p.files_done == p.files_total {
                    last = Instant::now();
                    let _ = emitter.emit("verify-progress", p);
                }
            },
            &cancel,
        )?;
        if !report.cancelled {
            store.save_verify(&report)?;
        }
        store.log_line(&format!("{}: content check: {}", pair.name, report.summary()));
        Ok(report)
    })
    .await
    .map_err(|e| e.to_string());
    busy.store(false, Ordering::SeqCst);
    result?
}

/// Re-copies files a content check found different, from `from` over the other side.
#[tauri::command]
pub async fn repair_pair(app: AppHandle, id: String, rels: Vec<String>, from: eng::Side) -> Result<eng::RunReport, String> {
    let (store, cancel, busy) = {
        let st = state(&app);
        if st.busy.swap(true, Ordering::SeqCst) {
            return Err("A sync is already running.".into());
        }
        st.cancel.store(false, Ordering::SeqCst);
        (st.store.clone(), st.cancel.clone(), st.busy.clone())
    };
    let result = tauri::async_runtime::spawn_blocking(move || {
        let pair = store.find_pair(&id)?;
        let plan = eng::repair_plan(&pair, &rels, from)?;
        let report = eng::run(&pair, &plan, &HashSet::new(), &store, &mut |_| {}, &cancel);
        let _ = store.record_run(&report, "app");
        // The old result no longer describes the backup.
        if report.ok() {
            if let Some(mut v) = store.load_verify(&pair.id) {
                v.different.retain(|r| !rels.contains(r));
                let _ = store.save_verify(&v);
            }
        }
        Ok(report)
    })
    .await
    .map_err(|e| e.to_string());
    busy.store(false, Ordering::SeqCst);
    result?
}

// ---------- conflicts ----------

/// Changes which copy of a conflicting file the previewed run keeps. Returns the
/// updated step.
#[tauri::command]
pub fn choose_conflict(app: AppHandle, id: String, op_id: usize, choice: eng::Choice) -> Result<eng::Op, String> {
    let st = app.state::<AppState>();
    let mut plans = st.plans.lock().unwrap();
    let plan = plans.get_mut(&id).ok_or("Preview the pair again; this preview has expired.")?;
    plan.choose(op_id, choice)?;
    Ok(plan.ops.iter().find(|o| o.id == op_id).cloned().expect("chosen step exists"))
}

/// The folder a pair's archive lives in, for "Open archive folder".
#[tauri::command]
pub fn archive_folder(app: AppHandle, id: String, side: eng::Side) -> Result<String, String> {
    let pair = state(&app).store.find_pair(&id)?;
    let root = match side {
        eng::Side::Left => &pair.left,
        eng::Side::Right => &pair.right,
    };
    Ok(PathBuf::from(root).join(eng::ARCHIVE_DIR).to_string_lossy().into_owned())
}
#[tauri::command]
pub async fn list_points(app:AppHandle,id:String)->Result<Vec<eng::RestorePoint>,String>{
    let store=state(&app).store.clone();
    tauri::async_runtime::spawn_blocking(move || Ok(eng::restore_points(&store.find_pair(&id)?)))
        .await.map_err(|e|e.to_string())?
}

#[tauri::command]
pub async fn recover_point(app:AppHandle,id:String,side:eng::Side,version:String,parent:String)->Result<String,String>{
    let store=state(&app).store.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let pair=store.find_pair(&id)?;
        let _lock=store.lock_pair(&pair.id)?;
        let to=eng::restore_point(&pair,side,&version,Path::new(&parent))?;
        store.log_line(&format!("Recovered {} from {version} to {}", pair.name, to.display()));
        Ok(to.display().to_string())
    }).await.map_err(|e|e.to_string())?
}
