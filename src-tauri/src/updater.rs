//! Keeping Twinfold itself up to date.
//!
//! Releases on GitHub carry a `latest.json` manifest and a setup.exe signed with the
//! project's updater key; the public half is in tauri.conf.json, so a download that
//! wasn't signed with that key (or that claims a different version than it was signed
//! for) is never installed.
//!
//! Settings → Updates picks the behaviour:
//! - Ask (default): check at startup, whenever the window is opened (at most every
//!   half hour) and every few hours, and offer a one-click update.
//! - Automatic: also download in the background and install when Twinfold isn't in use
//!   (window hidden, nothing syncing), or when quitting from the tray.
//! - Off: only when you press "Check for updates".
//!
//! Installing never interrupts a sync: it waits while any pair is syncing, including a
//! scheduled run in another process. A copy running from a build folder checks but never
//! installs, since the installer would update the installed copy instead.

use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};
use twinfold_engine::UpdateMode;

#[derive(Default)]
pub struct UpdateState {
    /// The newest release found, if it's newer than this one.
    found: Mutex<Option<Update>>,
    /// Its verified installer, once downloaded.
    bytes: Mutex<Option<Vec<u8>>>,
    busy: AtomicBool,
    last_checked: Mutex<Option<String>>,
    /// When a check last succeeded; a failed one is retried soon instead of hours later.
    last_success: Mutex<Option<Instant>>,
    last_error: Mutex<Option<String>>,
    /// Versions already announced with a notification.
    announced: Mutex<Option<String>>,
}

#[derive(Clone, Serialize)]
pub struct Available {
    version: String,
    notes: Option<String>,
    date: Option<String>,
}

#[derive(Clone, Serialize)]
pub struct UpdateStatus {
    current: String,
    available: Option<Available>,
    downloaded: bool,
    /// Why this copy can't install updates itself, if it can't.
    cannot_install: Option<String>,
    last_checked: Option<String>,
    error: Option<String>,
    working: bool,
}

/// Shown once after Twinfold has been updated.
#[derive(Clone, Serialize, serde::Deserialize)]
pub struct WhatsNew {
    version: String,
    notes: Option<String>,
}

fn whats_new_path(app: &AppHandle) -> std::path::PathBuf {
    app.state::<crate::AppState>().store.home.join("whats-new.json")
}

fn read_whats_new(app: &AppHandle) -> Option<WhatsNew> {
    let text = std::fs::read_to_string(whats_new_path(app)).ok()?;
    serde_json::from_str(&text).ok()
}

fn write_whats_new(app: &AppHandle, w: &WhatsNew) {
    if let Ok(text) = serde_json::to_string_pretty(w) {
        let _ = std::fs::write(whats_new_path(app), text);
    }
}

/// Run at startup: notices that this is a newer version than last time, keeps a
/// "What's new" note for the window, and says so in a notification.
pub fn note_version(app: &AppHandle) {
    let current = app.package_info().version.to_string();
    let store = &app.state::<crate::AppState>().store;
    let mut settings = store.load_settings();
    if settings.last_version == current {
        return;
    }
    // Versions before 0.2.1 didn't record themselves: any folder pairs mean an update.
    let updated = !settings.last_version.is_empty() || !store.load_pairs().unwrap_or_default().is_empty();
    settings.last_version = current.clone();
    let _ = store.save_settings(&settings);
    if !updated {
        return;
    }
    if read_whats_new(app).is_none_or(|w| w.version != current) {
        write_whats_new(app, &WhatsNew { version: current.clone(), notes: bundled_notes(&current) });
    }
    store.log_line(&format!("Twinfold update: now running {current}"));
    crate::notify::show(&format!("Twinfold updated to {current}"), "Open Twinfold to see what's new.");
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DownloadProgress {
    downloaded: u64,
    total: Option<u64>,
}

fn ups(app: &AppHandle) -> tauri::State<'_, UpdateState> {
    app.state::<UpdateState>()
}

fn cannot_install() -> Option<String> {
    if crate::PREVIEW { return Some("This preview cannot install updates.".into()); }
    if crate::is_build_output(&crate::exe_path()) {
        return Some(
            "This copy of Twinfold runs from a build folder, so it can't update itself. \
             Install Twinfold with the installer to get updates."
                .into(),
        );
    }
    None
}

pub fn status(app: &AppHandle) -> UpdateStatus {
    let s = ups(app);
    let found = s.found.lock().unwrap().clone();
    let downloaded = s.bytes.lock().unwrap().is_some();
    let status = UpdateStatus {
        current: app.package_info().version.to_string(),
        available: found.map(|u| Available {
            version: u.version.clone(),
            notes: u.body.clone().filter(|b| !b.trim().is_empty()),
            date: u.date.map(|d| d.to_string()),
        }),
        downloaded,
        cannot_install: cannot_install(),
        last_checked: s.last_checked.lock().unwrap().clone(),
        error: s.last_error.lock().unwrap().clone(),
        working: s.busy.load(Ordering::SeqCst),
    };
    status
}

fn publish(app: &AppHandle) {
    let _ = app.emit("update-status", status(app));
}

fn updater(app: &AppHandle) -> Result<tauri_plugin_updater::Updater, String> {
    #[allow(unused_mut)]
    let mut builder = app.updater_builder().timeout(Duration::from_secs(60));
    // Debug builds can be pointed at a local test server.
    #[cfg(debug_assertions)]
    if let Ok(url) = std::env::var("TWINFOLD_UPDATE_URL") {
        let url = url.parse().map_err(|e| format!("Bad TWINFOLD_UPDATE_URL: {e}"))?;
        builder = builder.endpoints(vec![url]).map_err(|e| e.to_string())?;
    }
    builder.build().map_err(|e| e.to_string())
}

/// Asks the release server for a newer version.
pub async fn check(app: &AppHandle) -> Result<(), String> {
    let s = ups(app);
    if s.busy.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    publish(app);
    let result = async { updater(app)?.check().await.map_err(|e| e.to_string()) }.await;
    *s.last_checked.lock().unwrap() = Some(chrono::Local::now().to_rfc3339());
    let outcome = match result {
        Ok(found) => {
            let mut slot = s.found.lock().unwrap();
            let changed = slot.as_ref().map(|u| &u.version) != found.as_ref().map(|u| &u.version);
            if changed {
                *s.bytes.lock().unwrap() = None;
            }
            *slot = found;
            *s.last_success.lock().unwrap() = Some(Instant::now());
            *s.last_error.lock().unwrap() = None;
            Ok(())
        }
        Err(e) => {
            *s.last_error.lock().unwrap() = Some(format!("Couldn't check for updates: {e}"));
            Err(e)
        }
    };
    s.busy.store(false, Ordering::SeqCst);
    publish(app);
    outcome
}

/// Downloads (and verifies) the update found by `check`, if not done already.
async fn download(app: &AppHandle) -> Result<(), String> {
    let s = ups(app);
    if s.bytes.lock().unwrap().is_some() {
        return Ok(());
    }
    let Some(update) = s.found.lock().unwrap().clone() else {
        return Err("There's no update to download.".into());
    };
    if s.busy.swap(true, Ordering::SeqCst) {
        return Err("Already checking or downloading.".into());
    }
    publish(app);
    let emitter = app.clone();
    let mut done: u64 = 0;
    let result = update
        .download(
            |chunk, total| {
                done += chunk as u64;
                let _ = emitter.emit("update-progress", DownloadProgress { downloaded: done, total });
            },
            || {},
        )
        .await
        .map_err(|e| format!("Couldn't download Twinfold {}: {e}", update.version));
    s.busy.store(false, Ordering::SeqCst);
    let store = &app.state::<crate::AppState>().store;
    match result {
        Ok(bytes) => {
            store.log_line(&format!("Twinfold update: downloaded and verified {} ({} bytes)", update.version, bytes.len()));
            *s.bytes.lock().unwrap() = Some(bytes);
            *s.last_error.lock().unwrap() = None;
            publish(app);
            Ok(())
        }
        Err(e) => {
            store.log_line(&format!("Twinfold update: {e}"));
            *s.last_error.lock().unwrap() = Some(e.clone());
            publish(app);
            Err(e)
        }
    }
}

/// Why installing right now would interrupt something, if it would.
fn not_now(app: &AppHandle) -> Option<String> {
    if let Some(why) = cannot_install() {
        return Some(why);
    }
    let st = app.state::<crate::AppState>();
    if st.busy.load(Ordering::SeqCst) || st.store.any_pair_syncing() {
        return Some("A sync is running. Twinfold will update when it finishes.".into());
    }
    None
}

/// Runs the installer, which closes Twinfold, updates it and starts it again.
fn install_now(app: &AppHandle) -> Result<(), String> {
    if let Some(why) = not_now(app) {
        return Err(why);
    }
    let s = ups(app);
    let update = s.found.lock().unwrap().clone().ok_or("There's no update to install.")?;
    let bytes = s.bytes.lock().unwrap().clone().ok_or("The update hasn't been downloaded yet.")?;
    // Only one installer: two at once fight over closing Twinfold and both give up.
    static INSTALLING: AtomicBool = AtomicBool::new(false);
    if INSTALLING.swap(true, Ordering::SeqCst) {
        return Err("The update is already being installed.".into());
    }
    let store = &app.state::<crate::AppState>().store;
    store.log_line(&format!("Twinfold update: installing {} (was {})", update.version, update.current_version));
    // For the "What's new" card once the new version starts.
    write_whats_new(app, &WhatsNew { version: update.version.clone(), notes: update.body.clone().filter(|b| !b.trim().is_empty()) });
    // Twinfold takes a moment to close once the installer starts; hide the window
    // first so it doesn't sit there black in the meantime.
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    // On Windows this starts the installer and exits; it only returns on failure.
    update.install(bytes).map_err(|e| {
        INSTALLING.store(false, Ordering::SeqCst);
        let msg = format!("Couldn't install Twinfold {}: {e}", update.version);
        store.log_line(&format!("Twinfold update: {msg}"));
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.show();
        }
        msg
    })
}

/// "Update now": download if needed, then install.
pub async fn update_now(app: &AppHandle) -> Result<(), String> {
    if let Some(why) = not_now(app) {
        return Err(why);
    }
    download(app).await?;
    install_now(app)
}

/// Installs a downloaded update on the way out (tray → Quit) in automatic mode.
pub fn install_on_quit(app: &AppHandle) {
    let settings = app.state::<crate::AppState>().store.load_settings();
    if settings.updates == UpdateMode::Auto && ups(app).bytes.lock().unwrap().is_some() {
        if let Err(e) = install_now(app) {
            app.state::<crate::AppState>().store.log_line(&format!("Twinfold update: not installed on quit: {e}"));
        }
    }
}

fn window_visible(app: &AppHandle) -> bool {
    app.get_webview_window("main").and_then(|w| w.is_visible().ok()).unwrap_or(false)
}

/// Whether the last successful check is older than `age` (or there hasn't been one).
fn due(app: &AppHandle, age: Duration) -> bool {
    ups(app).last_success.lock().unwrap().is_none_or(|t| t.elapsed() >= age)
}

/// Run whenever the window is shown: checks right away, unless updates are off or a
/// check succeeded in the last half hour, so the update card is there when you look.
pub fn check_on_open(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mode = app.state::<crate::AppState>().store.load_settings().updates;
        if mode != UpdateMode::Off && due(&app, Duration::from_secs(30 * 60)) {
            let _ = check(&app).await;
        }
    });
}

/// Checks every few hours while Twinfold runs (and every few minutes until a check
/// succeeds, e.g. when Windows starts Twinfold before the network is up); in automatic
/// mode, downloads and installs at a quiet moment.
pub fn start_background(app: AppHandle) {
    use tauri::async_runtime::block_on;
    std::thread::spawn(move || {
        const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);
        const TICK: Duration = Duration::from_secs(5 * 60);
        std::thread::sleep(Duration::from_secs(5));
        loop {
            let mode = app.state::<crate::AppState>().store.load_settings().updates;
            if mode != UpdateMode::Off && due(&app, CHECK_EVERY) {
                let _ = block_on(check(&app));
                announce(&app, mode);
            }
            let found = ups(&app).found.lock().unwrap().is_some();
            if mode == UpdateMode::Auto && found && block_on(download(&app)).is_ok() {
                // Install only at a quiet moment: window closed to the tray, nothing syncing.
                if !window_visible(&app) && not_now(&app).is_none() {
                    let _ = install_now(&app);
                }
            }
            std::thread::sleep(TICK);
        }
    });
}

/// A notification the first time a new version is seen (Ask mode, or a copy that
/// can't install it itself).
fn announce(app: &AppHandle, mode: UpdateMode) {
    let s = ups(app);
    let Some(version) = s.found.lock().unwrap().as_ref().map(|u| u.version.clone()) else { return };
    let mut seen = s.announced.lock().unwrap();
    if seen.as_deref() == Some(version.as_str()) {
        return;
    }
    *seen = Some(version.clone());
    app.state::<crate::AppState>().store.log_line(&format!("Twinfold update: {version} is available"));
    if mode == UpdateMode::Ask || cannot_install().is_some() {
        crate::notify::show(
            &format!("Twinfold {version} is available"),
            "Open Twinfold and choose Update now. It takes a few seconds and keeps your folder pairs.",
        );
    }
}

// ---------- commands ----------

/// The "What's new" note for this version, until it's dismissed.
#[tauri::command]
pub fn whats_new(app: AppHandle) -> Option<WhatsNew> {
    read_whats_new(&app).filter(|w| w.version == app.package_info().version.to_string())
}

/// Where each release's latest.json lives; its "notes" are the release notes.
const RELEASES: &str = "https://github.com/Nimloft/Twinfold/releases/download";

#[derive(Clone, Serialize)]
pub struct ReleaseNotes {
    version: String,
    notes: Option<String>,
}

async fn fetch_notes(version: &str) -> Result<Option<String>, String> {
    // The same TLS provider the updater plugin installs (it may not have run yet).
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    let url = format!("{RELEASES}/v{version}/latest.json");
    let client = reqwest::Client::builder()
        .user_agent(format!("Twinfold/{version}"))
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client.get(&url).send().await.map_err(|e| format!("Couldn't reach GitHub: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("There are no release notes for Twinfold {version} ({}).", resp.status()));
    }
    let text = resp.text().await.map_err(|e| e.to_string())?;
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    Ok(json["notes"].as_str().map(str::to_string).filter(|n| !n.trim().is_empty()))
}

// Manual installs and dismissed cards may have no cached updater manifest.
// Match the plain text formatting used by the release workflow.
fn bundled_notes(version: &str) -> Option<String> {
    let heading = format!("## [{version}]");
    let mut lines = include_str!("../../CHANGELOG.md").lines();
    lines.find(|line| line.starts_with(&heading))?;
    let notes = lines
        .take_while(|line| !line.starts_with("## [") && !line.starts_with('['))
        .map(|line| line.trim_start_matches("### ").replace("**", "").replace('`', ""))
        .collect::<Vec<_>>()
        .join("\n");
    let notes = notes.trim();
    (!notes.is_empty()).then(|| notes.to_owned())
}

/// Prefer the updater's notes, then the bundled changelog, then GitHub.
#[tauri::command]
pub async fn release_notes(app: AppHandle, version: Option<String>) -> Result<ReleaseNotes, String> {
    let version = version.unwrap_or_else(|| app.package_info().version.to_string());
    let saved = read_whats_new(&app).filter(|w| w.version == version).and_then(|w| w.notes);
    let found = ups(&app).found.lock().unwrap().as_ref().filter(|u| u.version == version).and_then(|u| u.body.clone());
    let notes = match saved.or(found).filter(|n| !n.trim().is_empty()).or_else(|| bundled_notes(&version)) {
        Some(n) => Some(n),
        None => fetch_notes(&version).await?,
    };
    Ok(ReleaseNotes { version, notes })
}

#[tauri::command]
pub fn dismiss_whats_new(app: AppHandle) {
    let _ = std::fs::remove_file(whats_new_path(&app));
}

/// Tray → Check for updates: says what it found in a notification, and opens the window
/// (where the update card is) when there's something to install.
pub fn check_from_tray(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let current = app.package_info().version.to_string();
        match check(&app).await {
            Err(e) => crate::notify::show("Couldn't check for updates", &e),
            Ok(()) => match ups(&app).found.lock().unwrap().as_ref().map(|u| u.version.clone()) {
                Some(v) => {
                    crate::show_main(&app);
                    crate::notify::show(&format!("Twinfold {v} is available"), "Choose Update now in the Twinfold window.");
                }
                None => crate::notify::show("Twinfold is up to date", &format!("You have the latest version, {current}.")),
            },
        }
    });
}

#[tauri::command]
pub fn update_status(app: AppHandle) -> UpdateStatus {
    status(&app)
}

#[tauri::command]
pub async fn check_for_update(app: AppHandle) -> Result<UpdateStatus, String> {
    check(&app).await?;
    Ok(status(&app))
}

#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    update_now(&app).await
}

#[cfg(test)]
mod tests {
    #[test]
    fn bundled_notes_are_scoped_to_the_release() {
        let notes = super::bundled_notes("1.0.2").unwrap();
        assert!(notes.starts_with("Added\n- Twinfold"));
        assert!(notes.contains("restore points") && notes.contains("Nimloft"));
        assert!(notes.contains("No folder pairs yet"));
        assert!(!notes.contains("###") && !notes.contains("1.0.1"));
        assert!(super::bundled_notes("0.0.1").is_none());
    }

    /// Needs the internet: `cargo test -p twinfold-app -- --ignored`.
    #[test]
    #[ignore]
    fn fetches_published_release_notes() {
        let notes = tauri::async_runtime::block_on(super::fetch_notes("1.0.1")).unwrap().unwrap();
        assert!(notes.contains("web view"), "{notes}");
        let missing = tauri::async_runtime::block_on(super::fetch_notes("0.0.1"));
        assert!(missing.is_err(), "{missing:?}");
    }
}
