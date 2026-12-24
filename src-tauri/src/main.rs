#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Twinfold desktop app: a thin Tauri shell over twinfold-engine.
//!
//!   Twinfold.exe              open the window
//!   Twinfold.exe --tray       start hidden in the notification area (used by "Start with Windows")
//!   Twinfold.exe --run <id>   sync one pair with no window and exit (used by scheduled tasks)
//!   Twinfold.exe --run-all    sync every active pair with no window and exit
//!   Twinfold.exe --copy-in-use <job>  copy files in use as administrator (see elevate.rs)

mod conditions;
mod forecast;
mod auto;

const PREVIEW: bool = option_env!("TWINFOLD_PREVIEW").is_some();
const APP_NAME: &str = if PREVIEW { "Twinfold Preview" } else { "Twinfold" };
mod backup;
mod elevate;
mod imports;
mod webview_guard;
mod notify;
mod schedule;
mod updater;

use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WindowEvent};
use twinfold_engine as eng;

/// Starts a console program without flashing a window.
pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

struct AppState {
    store: eng::Store,
    /// The latest preview per pair, so "Run" does exactly what was shown.
    plans: Mutex<HashMap<String, eng::Plan>>,
    cancel: Arc<AtomicBool>,
    busy: Arc<AtomicBool>,
    close_to_tray: AtomicBool,
    /// Tray tooltip when nothing is syncing ("Twinfold", or a pair needing attention).
    tray_base: Mutex<String>,
    /// Problems already notified about, so each one pops up once.
    notified: Mutex<HashSet<String>>,
}

fn state(app: &AppHandle) -> tauri::State<'_, AppState> {
    app.state::<AppState>()
}

fn exe_path() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("Twinfold.exe"))
}

/// True when running straight out of a Cargo build folder (target\debug or target\release),
/// which `cargo clean` or a failed rebuild can delete at any time.
fn is_build_output(exe: &std::path::Path) -> bool {
    let parts: Vec<String> = exe.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect();
    parts.windows(2).any(|w| w[0] == "target" && (w[1] == "debug" || w[1] == "release"))
}

/// The exe scheduled tasks should run. An installed Twinfold runs itself. A copy running
/// from a build folder copies itself somewhere stable first, so cleaning or rebuilding
/// the project can't silently break the schedules.
fn task_exe() -> PathBuf {
    let exe = exe_path();
    if PREVIEW || !is_build_output(&exe) {
        return exe;
    }
    let Some(base) = std::env::var_os("LOCALAPPDATA") else { return exe };
    let dir = PathBuf::from(base).join("Twinfold").join("scheduled");
    let target = dir.join("Twinfold.exe");
    let same = |a: &std::path::Path, b: &std::path::Path| match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(x), Ok(y)) => x.len() == y.len() && x.modified().ok() == y.modified().ok(),
        _ => false,
    };
    if !same(&exe, &target) {
        let tmp = dir.join("Twinfold.exe.new");
        let copied = std::fs::create_dir_all(&dir)
            .and_then(|_| std::fs::copy(&exe, &tmp))
            .and_then(|_| {
                let t = std::fs::metadata(&exe)?.modified()?;
                std::fs::File::options().write(true).open(&tmp)?.set_modified(t)?;
                std::fs::rename(&tmp, &target)
            });
        if copied.is_err() {
            let _ = std::fs::remove_file(&tmp);
            // In use by a running scheduled sync: the existing copy still works.
            if !target.exists() {
                return exe;
            }
        }
    }
    target
}

// ---------- schedule health ----------

#[derive(Clone, Serialize)]
struct Health {
    pair_id: String,
    pair_name: String,
    /// Scheduled runs that should have happened but weren't recorded.
    overdue: Option<eng::Overdue>,
    /// Something wrong with the pair's task, in plain English.
    problem: Option<String>,
    /// "Repair schedule" (re-creating the task) should fix it.
    repairable: bool,
    /// Not about the schedule: no successful run for a while, a nearly full drive.
    warnings: Vec<String>,
    /// The last run failed, was blocked or was cancelled. The run itself notified about it.
    last_run_failed: bool,
}

impl Health {
    fn needs_attention(&self) -> bool {
        self.overdue.is_some() || self.problem.is_some() || !self.warnings.is_empty() || self.last_run_failed
    }
}

fn pair_health(store: &eng::Store, pair: &eng::FolderPair, settings: &eng::AppSettings) -> Health {
    let mut h = Health {
        pair_id: pair.id.clone(),
        pair_name: pair.name.clone(),
        overdue: eng::overdue(pair, eng::now_local()),
        problem: None,
        repairable: false,
        warnings: backup::pair_warnings(store, pair, settings),
        last_run_failed: pair.last_run.as_ref().is_some_and(|r| !r.ok),
    };
    if !pair.schedule.enabled {
        return h;
    }
    // A long run in progress hasn't recorded its start yet; it isn't late.
    if h.overdue.is_some() && store.lock_pair(&pair.id).is_err() {
        h.overdue = None;
    }
    match schedule::query(pair) {
        None => {
            h.problem = Some("The scheduled task for this pair is missing from Task Scheduler, so it can't run on schedule.".into());
            h.repairable = true;
        }
        Some(task) => {
            if let Some(cmd) = task.command.as_ref().filter(|c| !c.exists()) {
                h.problem = Some(format!(
                    "The scheduled task starts {}, which doesn't exist any more, so Windows can't run it.",
                    cmd.display()
                ));
                h.repairable = true;
            } else if !task.enabled {
                h.problem = Some("The scheduled task is turned off in Task Scheduler.".into());
                h.repairable = true;
            } else if let Some(msg) = task.last_result.and_then(schedule::describe_result) {
                h.problem = Some(msg);
                h.repairable = task.last_result == Some(2);
            } else if h.overdue.is_some() {
                let mut why = vec!["off or asleep"];
                if pair.schedule.only_on_ac {
                    why.push("on battery");
                }
                if pair.schedule.needs_network {
                    why.push("offline");
                }
                h.problem = Some(format!(
                    "Windows didn't start the scheduled runs. The PC may have been {} at the scheduled times.",
                    why.join(", or ")
                ));
            }
        }
    }
    h
}

fn all_health(store: &eng::Store) -> Vec<Health> {
    let settings = store.load_settings();
    store.load_pairs().unwrap_or_default().iter().map(|p| pair_health(store, p, &settings)).collect()
}

/// Updates the tray tooltip and notifies about new problems. Runs in the background.
fn check_health(app: &AppHandle) {
    let st = state(app);
    let health = all_health(&st.store);
    let bad: Vec<&Health> = health.iter().filter(|h| h.needs_attention()).collect();
    let title = tray_title(app);
    let base = match bad.len() {
        0 => title,
        1 => format!("{title} — {} needs attention", bad[0].pair_name),
        n => format!("{title} — {n} folder pairs need attention"),
    };
    *st.tray_base.lock().unwrap() = base.clone();
    if !st.busy.load(Ordering::SeqCst) {
        set_tray_tooltip(app, &base);
    }
    if st.store.load_settings().notify_problems {
        let mut seen = st.notified.lock().unwrap();
        for h in bad {
            // Each warning once (a "for N days" warning once per day count is too chatty).
            for w in &h.warnings {
                let kind = w.split_once(" for ").map_or(w.as_str(), |(a, _)| a);
                let kind = kind.split_once(':').map_or(kind, |(a, _)| a);
                if seen.insert(format!("{}|warn|{kind}", h.pair_id)) {
                    notify::show(&format!("{} needs attention", h.pair_name), w);
                }
            }
            if h.overdue.is_none() && h.problem.is_none() {
                continue;
            }
            let key = format!(
                "{}|{}|{}",
                h.pair_id,
                h.overdue.as_ref().map(|o| o.first_missed.as_str()).unwrap_or_default(),
                h.problem.as_deref().unwrap_or_default()
            );
            if seen.insert(key) {
                let title = match &h.overdue {
                    Some(o) => format!(
                        "{} missed {} scheduled run{}",
                        h.pair_name,
                        o.missed,
                        if o.missed == 1 { "" } else { "s" }
                    ),
                    None => format!("{}: schedule problem", h.pair_name),
                };
                notify::show(&title, h.problem.as_deref().unwrap_or("Open Twinfold to run it now."));
            }
        }
    }
    let _ = app.emit("health", &health);
}

#[tauri::command]
async fn get_health(app: AppHandle) -> Result<Vec<Health>, String> {
    let store = state(&app).store.clone();
    tauri::async_runtime::spawn_blocking(move || all_health(&store)).await.map_err(|e| e.to_string())
}

/// Re-creates a pair's task, pointing it at a stable copy of Twinfold.
#[tauri::command]
fn repair_schedule(app: AppHandle, id: String) -> Result<String, String> {
    let st = state(&app);
    let pair = st.store.find_pair(&id)?;
    if !pair.schedule.enabled {
        return Err("This pair isn't scheduled.".into());
    }
    let exe = task_exe();
    schedule::register(&pair, &exe)?;
    let mut settings = st.store.load_settings();
    settings.task_exe = exe.to_string_lossy().into_owned();
    st.store.save_settings(&settings)?;
    st.notified.lock().unwrap().retain(|k| !k.starts_with(&format!("{id}|")));
    Ok(exe.to_string_lossy().into_owned())
}

#[derive(Serialize)]
struct History {
    entries: Vec<eng::HistoryEntry>,
    /// Scheduled times with no run, within the span of the history.
    missed: Vec<String>,
}

#[tauri::command]
async fn get_history(app: AppHandle, id: String) -> Result<History, String> {
    let store = state(&app).store.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let pair = store.find_pair(&id)?;
        let mut entries = store.load_history(&pair);
        let missed = eng::missed_runs(&pair, &entries, eng::now_local());
        let keep = entries.len().saturating_sub(365);
        entries.drain(..keep);
        Ok(History { entries, missed })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Serialize)]
struct SchedulerInfo {
    /// The program scheduled tasks run.
    task_exe: String,
    /// This copy runs from a build folder, so tasks use a copy of it.
    from_build_folder: bool,
}

#[tauri::command]
fn scheduler_info() -> SchedulerInfo {
    SchedulerInfo { task_exe: task_exe().to_string_lossy().into_owned(), from_build_folder: is_build_output(&exe_path()) }
}

/// Why Windows won't show notifications, for Settings to explain. None if they work.
#[tauri::command(async)]
fn notifications_blocked() -> Option<&'static str> {
    notify::blocked()
}

/// Opens the page of Windows Settings where notifications are turned on.
#[tauri::command]
fn open_notification_settings() -> Result<(), String> {
    std::process::Command::new("explorer").arg("ms-settings:notifications").spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
fn test_notification() {
    notify::show("Twinfold notifications are on", "You'll hear from Twinfold here when a scheduled sync has a problem.");
}

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
    // Opening Twinfold is when an update should be waiting on screen.
    updater::check_on_open(app);
}

/// "Twinfold 0.2.1": the tray tooltip when there's nothing else to say.
fn tray_title(app: &AppHandle) -> String {
    format!("Twinfold {}", app.package_info().version)
}

fn set_tray_tooltip(app: &AppHandle, text: &str) {
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_tooltip(Some(text));
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgressEvent {
    pair_id: String,
    pair_index: usize,
    pair_count: usize,
    phase: &'static str,
    done: usize,
    total: usize,
    bytes_done: u64,
    bytes_total: u64,
    current: String,
    paused: bool,
}

#[derive(Serialize)]
struct Saved {
    pair: eng::FolderPair,
    /// Set when the pair saved but its schedule couldn't be registered.
    warning: Option<String>,
}

// ---------- pairs ----------

#[tauri::command]
fn get_pairs(app: AppHandle) -> Result<Vec<eng::FolderPair>, String> {
    state(&app).store.load_pairs()
}

#[tauri::command]
fn save_pair(app: AppHandle, pair: eng::FolderPair) -> Result<Saved, String> {
    let st = state(&app);
    st.plans.lock().unwrap().remove(&pair.id);
    let old = if pair.id.is_empty() { None } else { st.store.find_pair(&pair.id).ok() };
    let saved = st.store.upsert_pair(pair)?;
    if let Some(old) = &old {
        if schedule::task_name(old) != schedule::task_name(&saved) {
            schedule::remove(&schedule::task_name(old));
        }
    }
    let exe = task_exe();
    let warning = schedule::apply(&saved, &exe)
        .err()
        .map(|e| format!("Saved, but the schedule couldn't be set up: {e}"));
    if saved.schedule.enabled && warning.is_none() {
        let mut settings = st.store.load_settings();
        settings.task_exe = exe.to_string_lossy().into_owned();
        let _ = st.store.save_settings(&settings);
    }
    Ok(Saved { pair: saved, warning })
}

#[tauri::command]
fn delete_pair(app: AppHandle, id: String) -> Result<(), String> {
    let st = state(&app);
    st.plans.lock().unwrap().remove(&id);
    if let Ok(pair) = st.store.find_pair(&id) {
        schedule::remove(&schedule::task_name(&pair));
    }
    st.store.delete_pair(&id)
}

#[tauri::command]
fn reset_history(app: AppHandle, id: String) -> Result<(), String> {
    let st = state(&app);
    st.plans.lock().unwrap().remove(&id);
    st.store.reset_history(&id)
}

#[tauri::command]
fn run_scheduled_now(app: AppHandle, id: String) -> Result<(), String> {
    let pair = state(&app).store.find_pair(&id)?;
    schedule::run_now(&pair)
}

// ---------- settings ----------

#[tauri::command]
fn get_settings(app: AppHandle) -> eng::AppSettings {
    state(&app).store.load_settings()
}

#[tauri::command]
fn save_settings(app: AppHandle, settings: eng::AppSettings) -> Result<eng::AppSettings, String> {
    let st = state(&app);
    let mut next = st.store.load_settings();
    next.close_to_tray = settings.close_to_tray;
    next.start_with_windows = settings.start_with_windows;
    next.notify_problems = settings.notify_problems;
    next.notify_success = settings.notify_success;
    next.updates = settings.updates;
    next.stale_days = settings.stale_days.min(365);
    next.low_space_percent = settings.low_space_percent.min(50);
    set_start_with_windows(next.start_with_windows)?;
    st.store.save_settings(&next)?;
    st.close_to_tray.store(next.close_to_tray, Ordering::SeqCst);
    Ok(next)
}

/// HKCU\...\Run, the per-user "start when I sign in" list (Task Manager → Startup apps).
pub(crate) fn set_start_with_windows(on: bool) -> Result<(), String> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run")
        .map_err(|e| e.to_string())?;
    if on {
        key.set_value(APP_NAME, &format!("\"{}\" --tray", exe_path().display())).map_err(|e| e.to_string())
    } else {
        match key.delete_value(APP_NAME) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        }
    }
}

// ---------- misc ----------

#[tauri::command]
fn open_about_link(url: String) -> Result<(), String> {
    if !matches!(url.as_str(), "https://nimloft.com/" | "https://ko-fi.com/nimloft") {
        return Err("Unknown Twinfold link.".into());
    }
    std::process::Command::new("rundll32.exe")
        .args(["url.dll,FileProtocolHandler", &url])
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Couldn't open {url}: {e}"))
}

#[tauri::command]
fn open_folder(path: String) -> Result<(), String> {
    std::process::Command::new("explorer").arg(&path).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
fn open_log(app: AppHandle) -> Result<(), String> {
    let path = state(&app).store.log_path();
    if !path.exists() {
        return Err("Nothing has been logged yet.".into());
    }
    std::process::Command::new("notepad").arg(&path).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
fn cancel(app: AppHandle) {
    state(&app).cancel.store(true, Ordering::SeqCst);
}

/// Pauses or resumes the sync in progress.
#[tauri::command]
fn pause(app: AppHandle, on: bool) {
    eng::set_paused(on);
    if state(&app).busy.load(Ordering::SeqCst) {
        set_tray_tooltip(&app, if on { "Twinfold — paused" } else { "Twinfold — syncing…" });
    }
}

// ---------- preview & run ----------

#[tauri::command]
async fn preview(app: AppHandle, id: String) -> Result<eng::Plan, String> {
    let store = state(&app).store.clone();
    let plan = tauri::async_runtime::spawn_blocking(move || {
        let pair = store.find_pair(&id)?;
        eng::preview(&pair, &store)
    })
    .await
    .map_err(|e| e.to_string())??;
    state(&app).plans.lock().unwrap().insert(plan.pair_id.clone(), plan.clone());
    Ok(plan)
}

/// Runs the given pairs in order. A pair with a preview on hand runs that preview
/// (minus the unticked step ids in `excluded`); otherwise it's previewed and run in one go.
#[tauri::command]
async fn run(
    app: AppHandle,
    ids: Vec<String>,
    excluded: HashMap<String, Vec<usize>>,
    approved: HashMap<String, String>,
) -> Result<Vec<eng::RunReport>, String> {
    let (store, cancel, busy, stored) = {
        let st = state(&app);
        if st.busy.swap(true, Ordering::SeqCst) {
            return Err("A sync is already running.".into());
        }
        st.cancel.store(false, Ordering::SeqCst);
        let mut plans = st.plans.lock().unwrap();
        let stored: HashMap<String, eng::Plan> =
            ids.iter().filter_map(|id| plans.remove(id).map(|p| (id.clone(), p))).collect();
        (st.store.clone(), st.cancel.clone(), st.busy.clone(), stored)
    };
    let emitter = app.clone();
    set_tray_tooltip(&app, "Twinfold — syncing…");
    let result = tauri::async_runtime::spawn_blocking(move || {
        let count = ids.len();
        let mut reports = vec![];
        for (index, id) in ids.iter().enumerate() {
            if cancel.load(Ordering::SeqCst) {
                break;
            }
            let pair = match store.find_pair(id) {
                Ok(p) => p,
                Err(e) => {
                    reports.push(eng::RunReport::failed(id, id, e));
                    continue;
                }
            };
            let event = |phase, p: Option<&eng::Progress>| ProgressEvent {
                pair_id: pair.id.clone(),
                pair_index: index,
                pair_count: count,
                phase,
                done: p.map_or(0, |p| p.done),
                total: p.map_or(0, |p| p.total),
                bytes_done: p.map_or(0, |p| p.bytes_done),
                bytes_total: p.map_or(0, |p| p.bytes_total),
                current: p.map(|p| p.current.clone()).unwrap_or_default(),
                paused: p.is_some_and(|p| p.paused),
            };
            set_tray_tooltip(&emitter, &format!("Twinfold — syncing {}", pair.name));
            // The pair's before-sync command runs first, even before a previewed plan.
            if !pair.options.before_run.trim().is_empty() {
                let _ = emitter.emit("progress", event("before", None));
            }
            let before = match eng::before_sync(&pair) {
                Ok(w) => w,
                Err(e) => {
                    let mut r = eng::RunReport::failed(&pair.id, &pair.name, e);
                    eng::after_sync(&pair, &mut r);
                    let _ = store.record_run(&r, "app");
                    reports.push(r);
                    continue;
                }
            };
            let _ = emitter.emit("progress", event("scanning", None));
            // A previewed plan was seen (and any mass-delete warning confirmed) in the
            // window. One made here wasn't, so it gets the same checks as a scheduled run.
            let reviewed = stored.contains_key(id) && excluded.contains_key(id);
            let plan = match stored.get(id) {
                Some(p) if excluded.contains_key(id) => {
                    if p.change_alert.is_some() && approved.get(id) != Some(&p.created_at) {
                        Err("Review the unusual changes in a fresh preview first.".into())
                    } else {
                        Ok(p.clone())
                    }
                }
                _ => eng::preview(&pair, &store),
            };
            let plan = match plan {
                Ok(p) => p,
                Err(e) => {
                    let mut r = eng::RunReport::failed(&pair.id, &pair.name, e);
                    eng::after_sync(&pair, &mut r);
                    let _ = store.record_run(&r, "app");
                    reports.push(r);
                    continue;
                }
            };
            let skip: HashSet<usize> = excluded.get(id).map(|v| v.iter().copied().collect()).unwrap_or_default();
            let mut last = Instant::now() - Duration::from_secs(1);
            let mut on_progress = |p: &eng::Progress| {
                if last.elapsed() >= Duration::from_millis(60) || p.done == p.total {
                    last = Instant::now();
                    let _ = emitter.emit("progress", event("copying", Some(p)));
                }
            };
            let mut report = if reviewed {
                eng::run(&pair, &plan, &skip, &store, &mut on_progress, &cancel)
            } else {
                eng::run_unreviewed(&pair, &plan, &store, &mut on_progress, &cancel, false)
            };
            report.warnings.extend(before);
            if !pair.options.after_run.trim().is_empty() {
                let _ = emitter.emit("progress", event("after", None));
            }
            eng::after_sync(&pair, &mut report);
            forecast::sample(&store, &pair);
            let _ = store.record_run(&report, "app");
            reports.push(report);
        }
        reports
    })
    .await
    .map_err(|e| e.to_string());
    busy.store(false, Ordering::SeqCst);
    let health_app = app.clone();
    std::thread::spawn(move || check_health(&health_app));
    result
}

/// Title of the notification for a run that didn't go well.
fn problem_title(pair: &eng::FolderPair, report: &eng::RunReport) -> String {
    let what = if report.held.is_some() { "needs your review" } else { "didn't sync" };
    format!("{} {what}", pair.name)
}

/// Build and dependency folders inside a folder someone is about to back up.
#[tauri::command]
async fn find_build_folders(path: String) -> Result<Vec<(String, usize)>, String> {
    let find = move || eng::find_build_dirs(std::path::Path::new(&path), Duration::from_secs(3));
    tauri::async_runtime::spawn_blocking(find).await.map_err(|e| e.to_string())
}

// ---------- headless mode (scheduled tasks) ----------

fn run_headless(target: Option<&str>) -> i32 {
    let store = eng::Store::open_default();
    let pairs = match target {
        Some(id) => match store.find_pair(id) {
            Ok(p) => vec![p],
            Err(_) => return 2,
        },
        None => store.load_pairs().unwrap_or_default().into_iter().filter(|p| p.active).collect(),
    };
    let cancel = AtomicBool::new(false);
    let settings = store.load_settings();
    let mut ok = true;
    for pair in pairs {
        if let Some(reason) = conditions::blocked(&pair.options) {
            // Legacy history treats log entries starting with "pair name:" as completed runs.
            store.log_line(&format!("Scheduled sync skipped for {}. {reason}", pair.name));
            continue;
        }
        let report = eng::sync_now(&pair, &store, &mut |_| {}, &cancel);
        forecast::sample(&store, &pair);
        let _ = store.record_run(&report, "schedule");
        if !report.ok() && settings.notify_problems {
            notify::show(&problem_title(&pair, &report), &report.summary());
        } else if report.ok() && settings.notify_success {
            notify::show(&format!("{} synced", pair.name), &report.summary());
        }
        ok &= report.ok();
    }
    if ok {
        0
    } else {
        1
    }
}

/// If Twinfold.exe has moved since the tasks were made (e.g. installed elsewhere),
/// point them at the new location.
fn refresh_tasks(store: &eng::Store) {
    let exe = task_exe();
    let mut settings = store.load_settings();
    if settings.task_exe == exe.to_string_lossy() {
        return;
    }
    let pairs = store.load_pairs().unwrap_or_default();
    let mut any = false;
    for pair in pairs.iter().filter(|p| p.schedule.enabled) {
        any |= schedule::register(pair, &exe).is_ok();
    }
    if any {
        settings.task_exe = exe.to_string_lossy().into_owned();
        let _ = store.save_settings(&settings);
    }
}

/// An installed Twinfold runs its tasks itself, so the stable copy a build-folder Twinfold
/// made in %LOCALAPPDATA%\Twinfold\scheduled is left over. Removes it once every
/// scheduled task is known to start something else.
fn remove_stale_task_copy(store: &eng::Store) {
    if PREVIEW || is_build_output(&exe_path()) {
        return;
    }
    let Some(base) = std::env::var_os("LOCALAPPDATA") else { return };
    let dir = PathBuf::from(base).join("Twinfold").join("scheduled");
    if !dir.exists() {
        return;
    }
    let prefix = dir.to_string_lossy().to_lowercase();
    for pair in store.load_pairs().unwrap_or_default().iter().filter(|p| p.schedule.enabled) {
        // Can't tell what a task runs: keep the copy, just in case.
        let Some(command) = schedule::query(pair).and_then(|t| t.command) else { return };
        if command.to_string_lossy().to_lowercase().starts_with(&prefix) {
            return;
        }
    }
    if std::fs::remove_dir_all(&dir).is_ok() {
        store.log_line(&format!("Removed the old scheduled-task copy in {}", dir.display()));
    }
}

// ---------- tray ----------

fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open Twinfold", true, None::<&str>)?;
    let run_all = MenuItem::with_id(app, "run_all", "Run all active pairs", true, None::<&str>)?;
    let check = MenuItem::with_id(app, "check_updates", "Check for updates", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Twinfold", true, None::<&str>)?;
    let sep = || PredefinedMenuItem::separator(app);
    let menu = Menu::with_items(app, &[&open, &run_all, &sep()?, &check, &sep()?, &quit])?;
    let title = tray_title(app.handle());
    *state(app.handle()).tray_base.lock().unwrap() = title.clone();
    TrayIconBuilder::with_id("main")
        .icon(app.default_window_icon().cloned().expect("app icon"))
        .tooltip(&title)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show_main(app),
            "run_all" => {
                let _ = app.emit("tray-run-all", ());
            }
            "check_updates" => updater::check_from_tray(app.clone()),
            "quit" => {
                let app = app.clone();
                std::thread::spawn(move || {
                    // Let a running copy stop cleanly instead of being cut off mid-file.
                    let st = state(&app);
                    st.cancel.store(true, Ordering::SeqCst);
                    let until = Instant::now() + Duration::from_secs(5);
                    while st.busy.load(Ordering::SeqCst) && Instant::now() < until {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    // Automatic updates: a downloaded update installs now (it exits for us).
                    updater::install_on_quit(&app);
                    app.exit(0);
                });
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show_main(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

fn main() {
    if PREVIEW {
        let base = std::env::var_os("APPDATA").expect("No Windows profile");
        std::env::set_var("TWINFOLD_HOME", PathBuf::from(base).join(APP_NAME));
    }
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--run") {
        std::process::exit(run_headless(args.get(i + 1).map(String::as_str)));
    }
    if args.iter().any(|a| a == "--run-all") {
        std::process::exit(run_headless(None));
    }
    if let Some(i) = args.iter().position(|a| a == "--copy-in-use") {
        std::process::exit(elevate::copy_in_use_helper(args.get(i + 1).map(String::as_str).unwrap_or_default()));
    }
    let start_hidden = args.iter().any(|a| a == "--tray");

    let store = eng::Store::open_default();
    let settings = store.load_settings();

    tauri::Builder::default()
        // A second launch just brings the existing window forward.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updater::UpdateState::default())
        .manage(AppState {
            store: store.clone(),
            plans: Mutex::new(HashMap::new()),
            cancel: Arc::new(AtomicBool::new(false)),
            busy: Arc::new(AtomicBool::new(false)),
            close_to_tray: AtomicBool::new(settings.close_to_tray),
            tray_base: Mutex::new("Twinfold".into()),
            notified: Mutex::new(HashSet::new()),
        })
        .setup(move |app| {
            build_tray(app)?;
            webview_guard::watch(app.handle());
            updater::note_version(app.handle());
            if !start_hidden {
                show_main(app.handle());
            }
            updater::start_background(app.handle().clone());
            auto::start(app.handle().clone());
            // Re-point tasks if Twinfold moved, then keep an eye on schedules for as long
            // as the app (or its tray icon) is running.
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                refresh_tasks(&store);
                remove_stale_task_copy(&store);
                std::thread::sleep(Duration::from_secs(20));
                loop {
                    check_health(&handle);
                    std::thread::sleep(Duration::from_secs(15 * 60));
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.state::<AppState>().close_to_tray.load(Ordering::SeqCst) {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_pairs,
            save_pair,
            delete_pair,
            reset_history,
            run_scheduled_now,
            get_settings,
            save_settings,
            open_folder,
            open_about_link,
            open_log,
            cancel,
            pause,
            preview,
            run,
            get_health,
            find_build_folders,
            repair_schedule,
            get_history,
            scheduler_info,
            test_notification,
            notifications_blocked,
            open_notification_settings,
            updater::update_status,
            updater::check_for_update,
            updater::install_update,
            updater::whats_new,
            updater::dismiss_whats_new,
            updater::release_notes,
            backup::overview,
            backup::list_archive,
            backup::list_points,
            backup::recover_point,
            backup::restore_version,
            backup::last_verify,
            backup::verify_pair,
            backup::repair_pair,
            backup::choose_conflict,
            backup::archive_folder,
            elevate::copy_in_use_as_admin,
            imports::export_settings,
            imports::import_settings,
            imports::synctoy_find,
            imports::import_synctoy
        ])
        .build(tauri::generate_context!())
        .expect("error while running Twinfold")
        .run(|_app, event| {
            // Closing the window normally quits, but not while a crashed one is being replaced.
            if let tauri::RunEvent::ExitRequested { code: None, api, .. } = event {
                if webview_guard::rebuilding() {
                    api.prevent_exit();
                }
            }
        });
}
