//! Moving settings in and out: export and import Twinfold's own settings file, and
//! import folder pairs from Microsoft SyncToy.

use crate::{schedule, state};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::atomic::Ordering;
use tauri::AppHandle;
use twinfold_engine as eng;

/// Writes every folder pair and the app settings to `path`.
#[tauri::command]
pub fn export_settings(app: AppHandle, path: String) -> Result<(), String> {
    let json = state(&app).store.export_json()?;
    std::fs::write(&path, json).map_err(|e| format!("Couldn't save {path}: {e}"))
}

/// Sets up schedules for pairs that just arrived. Returns a warning per pair that failed.
fn schedule_new(pairs: &[eng::FolderPair]) -> Vec<String> {
    let exe = crate::task_exe();
    pairs
        .iter()
        .filter(|p| p.schedule.enabled)
        .filter_map(|p| schedule::apply(p, &exe).err().map(|e| format!("{}: the schedule couldn't be set up ({e})", p.name)))
        .collect()
}

#[derive(Serialize)]
pub struct Imported {
    #[serde(flatten)]
    summary: eng::ImportSummary,
    warnings: Vec<String>,
}

/// Adds the folder pairs from a settings export (and, if asked, its app settings).
#[tauri::command]
pub fn import_settings(app: AppHandle, path: String, with_settings: bool) -> Result<Imported, String> {
    let st = state(&app);
    let text = std::fs::read_to_string(&path).map_err(|e| format!("Couldn't open {path}: {e}"))?;
    let summary = st.store.import_json(&text, with_settings)?;
    let mut warnings = schedule_new(&summary.added);
    if summary.settings {
        let s = st.store.load_settings();
        if let Err(e) = crate::set_start_with_windows(s.start_with_windows) {
            warnings.push(format!("Start with Windows couldn't be set: {e}"));
        }
        st.close_to_tray.store(s.close_to_tray, Ordering::SeqCst);
    }
    Ok(Imported { summary, warnings })
}

/// A SyncToy pair, and whether its folders are there on this PC.
#[derive(Serialize)]
pub struct FoundPair {
    #[serde(flatten)]
    pair: eng::SyncToyPair,
    left_exists: bool,
    right_exists: bool,
}

#[derive(Serialize)]
pub struct SyncToyFound {
    path: String,
    pairs: Vec<FoundPair>,
}

fn read_synctoy(path: &Path) -> Result<SyncToyFound, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Couldn't open {}: {e}", path.display()))?;
    let pairs = eng::parse_synctoy(&bytes)?
        .into_iter()
        .map(|p| FoundPair {
            left_exists: Path::new(&p.left).is_dir(),
            right_exists: Path::new(&p.right).is_dir(),
            pair: p,
        })
        .collect();
    Ok(SyncToyFound { path: path.to_string_lossy().into_owned(), pairs })
}

/// SyncToy's folder pairs from where SyncToy keeps them, or from `path` if given.
/// Ok(None) when SyncToy's file isn't there.
#[tauri::command]
pub fn synctoy_find(path: Option<String>) -> Result<Option<SyncToyFound>, String> {
    match path {
        Some(p) => read_synctoy(Path::new(&p)).map(Some),
        None => match eng::synctoy_data_path().filter(|p| p.is_file()) {
            Some(p) => read_synctoy(&p).map(Some),
            None => Ok(None),
        },
    }
}

/// A folder pair to create, as chosen on the import screen.
#[derive(Deserialize)]
pub struct NewPair {
    name: String,
    left: String,
    right: String,
    mode: eng::Mode,
    active: bool,
    #[serde(default)]
    include: Vec<String>,
    #[serde(default)]
    exclude: Vec<String>,
}

/// Creates the chosen SyncToy pairs. Their folders aren't checked: a backup drive may
/// not be plugged in right now.
#[tauri::command]
pub fn import_synctoy(app: AppHandle, pairs: Vec<NewPair>) -> Result<Vec<eng::FolderPair>, String> {
    let new = pairs
        .into_iter()
        .map(|p| eng::FolderPair {
            id: String::new(),
            name: if p.name.trim().is_empty() { "SyncToy pair".into() } else { p.name.trim().to_string() },
            left: p.left.trim().to_string(),
            right: p.right.trim().to_string(),
            mode: p.mode,
            options: eng::Options { include: p.include, exclude: p.exclude, ..eng::Options::default() },
            active: p.active,
            last_run: None,
            auto: Default::default(),
            schedule: Default::default(),
            schedule_since: None,
            drives: Default::default(),
        })
        .collect();
    let added = state(&app).store.add_pairs_unchecked(new)?;
    state(&app).store.log_line(&format!("Imported {} folder pair(s) from SyncToy", added.len()));
    Ok(added)
}
