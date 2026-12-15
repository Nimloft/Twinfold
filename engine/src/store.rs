//! Where folder pairs, snapshots and the log live: %APPDATA%\Twinfold
//! (or $TWINFOLD_HOME). Shared by the app and the command-line tool.

use crate::exec::RunReport;
use crate::health::HistoryEntry;
use crate::model::{AppSettings, Drives, FolderPair, LastRun, Stamp};
use crate::verify::VerifyReport;
use crate::state::{norm_root, Snapshot};
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Files and bytes on one side of a pair.
#[derive(Debug, Clone, Copy, Default, serde::Serialize)]
pub struct SideSize {
    pub files: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone)]
pub struct Store {
    pub home: PathBuf,
}

#[derive(Serialize, Deserialize, Default)]
struct ConfigFile {
    version: u32,
    #[serde(default)]
    settings: AppSettings,
    pairs: Vec<FolderPair>,
}

/// What "Export settings" writes: every folder pair and the app's settings.
#[derive(Serialize, Deserialize)]
pub struct SettingsExport {
    /// Always "twinfold-settings", so other JSON files are recognised as not ours.
    pub format: String,
    pub version: u32,
    pub exported_at: String,
    #[serde(default)]
    pub settings: AppSettings,
    pub pairs: Vec<FolderPair>,
}

const EXPORT_FORMAT: &str = "twinfold-settings";

/// What an import did.
#[derive(Debug, Clone, Serialize)]
pub struct ImportSummary {
    /// Pairs added, as saved (with new ids).
    pub added: Vec<FolderPair>,
    /// Names of pairs left out because a pair with that name already exists.
    pub skipped: Vec<String>,
    pub settings: bool,
}

/// The drives each folder of a pair is on, as they are now.
pub fn drives_of(pair: &FolderPair) -> Drives {
    Drives { left: crate::drives::drive_of(&pair.left), right: crate::drives::drive_of(&pair.right) }
}

/// Held while a pair is syncing. The lock file is opened without sharing, so a second
/// run of the same pair (app, command line or scheduled task) is refused, and Windows
/// releases it automatically if the process dies.
pub struct PairLock(#[allow(dead_code)] fs::File);

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    fs::rename(&tmp, path).map_err(|e| e.to_string())
}

fn new_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("p{:x}", nanos)
}

/// Rejects pairs that would sync a folder with itself or with its own subfolder.
pub fn validate_pair(p: &FolderPair) -> Result<(), String> {
    if p.name.trim().is_empty() {
        return Err("Give the folder pair a name.".into());
    }
    let side = |label: &str, path: &str| -> Result<String, String> {
        if path.trim().is_empty() {
            return Err(format!("Choose the {label} folder."));
        }
        let pb = Path::new(path.trim());
        if !pb.is_absolute() {
            return Err(format!("The {label} folder needs a full path, like D:\\Photos."));
        }
        if !pb.is_dir() {
            return Err(format!("The {label} folder ({path}) doesn't exist or isn't reachable."));
        }
        let canon = fs::canonicalize(pb).map_err(|e| e.to_string())?;
        Ok(norm_root(&canon.to_string_lossy()) + "\\")
    };
    let l = side("left", &p.left)?;
    let r = side("right", &p.right)?;
    if l == r {
        return Err("The left and right folders are the same folder.".into());
    }
    if l.starts_with(&r) || r.starts_with(&l) {
        return Err("One folder is inside the other; pick two separate folders.".into());
    }
    Ok(())
}

impl Store {
    pub fn open_default() -> Store {
        let home = std::env::var_os("TWINFOLD_HOME").map(PathBuf::from).unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("APPDATA").unwrap_or_else(|| ".".into())).join("Twinfold")
        });
        Store { home }
    }

    pub fn at(home: impl Into<PathBuf>) -> Store {
        Store { home: home.into() }
    }

    fn config_path(&self) -> PathBuf {
        self.home.join("config.json")
    }

    fn snapshot_path(&self, id: &str) -> PathBuf {
        self.home.join("state").join(format!("{id}.json"))
    }

    pub fn log_path(&self) -> PathBuf {
        self.home.join("logs").join("twinfold.log")
    }

    fn verify_path(&self, id: &str) -> PathBuf {
        self.home.join("verify").join(format!("{id}.json"))
    }

    /// The pair's last content check, if it has had one.
    pub fn load_verify(&self, id: &str) -> Option<VerifyReport> {
        fs::read(self.verify_path(id)).ok().and_then(|b| serde_json::from_slice(&b).ok())
    }

    pub fn save_verify(&self, report: &VerifyReport) -> Result<(), String> {
        let path = self.verify_path(&report.pair_id);
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        write_atomic(&path, &serde_json::to_vec_pretty(report).map_err(|e| e.to_string())?)
    }

    /// How much each side held at the end of the last run (from the snapshot, so it's
    /// instant and works when a drive is unplugged).
    pub fn pair_size(&self, pair: &FolderPair) -> Option<(SideSize, SideSize)> {
        let snap = self.load_snapshot(&pair.id);
        if snap.entries.is_empty() || !snap.matches(&pair.left, &pair.right) {
            return None;
        }
        let mut l = SideSize::default();
        let mut r = SideSize::default();
        for e in snap.entries.values().filter(|e| !e.dir) {
            if e.l != Stamp::default() {
                l.files += 1;
                l.bytes += e.l.size;
            }
            if e.r != Stamp::default() {
                r.files += 1;
                r.bytes += e.r.size;
            }
        }
        Some((l, r))
    }

    fn history_path(&self, id: &str) -> PathBuf {
        self.home.join("history").join(format!("{id}.jsonl"))
    }

    /// Past runs of a pair, oldest first. The first time, it's rebuilt from the log so
    /// runs from before history was kept still show up.
    pub fn load_history(&self, pair: &FolderPair) -> Vec<HistoryEntry> {
        match fs::read_to_string(self.history_path(&pair.id)) {
            Ok(text) => text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect(),
            Err(_) => {
                let entries = self.history_from_log(&pair.name);
                if !entries.is_empty() {
                    let text: String =
                        entries.iter().filter_map(|e| serde_json::to_string(e).ok()).map(|l| l + "\n").collect();
                    let _ = write_atomic(&self.history_path(&pair.id), text.as_bytes());
                }
                entries
            }
        }
    }

    fn history_from_log(&self, name: &str) -> Vec<HistoryEntry> {
        let Ok(text) = fs::read_to_string(self.log_path()) else { return vec![] };
        let tag = format!("] {name}: ");
        text.lines()
            .filter_map(|line| {
                let rest = line.strip_prefix('[')?;
                let (at, summary) = rest.split_once(&tag)?;
                (!at.contains(']')).then(|| HistoryEntry::from_summary(at, summary))
            })
            .collect()
    }

    fn append_history(&self, id: &str, entry: &HistoryEntry) -> Result<(), String> {
        const KEEP: usize = 1000;
        let path = self.history_path(id);
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let line = serde_json::to_string(entry).map_err(|e| e.to_string())? + "\n";
        let mut f = OpenOptions::new().create(true).append(true).open(&path).map_err(|e| e.to_string())?;
        f.write_all(line.as_bytes()).map_err(|e| e.to_string())?;
        drop(f);
        // Trim now and then rather than letting it grow forever.
        let text = fs::read_to_string(&path).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        if lines.len() > KEEP + KEEP / 4 {
            let kept: String = lines[lines.len() - KEEP..].iter().map(|l| format!("{l}\n")).collect();
            write_atomic(&path, kept.as_bytes())?;
        }
        Ok(())
    }

    fn load_config(&self) -> Result<ConfigFile, String> {
        match fs::read(self.config_path()) {
            // Notepad and Windows PowerShell like to add a UTF-8 byte-order mark.
            Ok(bytes) => serde_json::from_slice::<ConfigFile>(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes))
                .map_err(|e| format!("Couldn't read {}: {e}", self.config_path().display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(ConfigFile { version: 1, ..Default::default() }),
            Err(e) => Err(e.to_string()),
        }
    }

    fn save_config(&self, cfg: &ConfigFile) -> Result<(), String> {
        write_atomic(&self.config_path(), &serde_json::to_vec_pretty(cfg).map_err(|e| e.to_string())?)
    }

    pub fn load_pairs(&self) -> Result<Vec<FolderPair>, String> {
        self.load_config().map(|c| c.pairs)
    }

    pub fn save_pairs(&self, pairs: &[FolderPair]) -> Result<(), String> {
        let mut cfg = self.load_config()?;
        cfg.version = 1;
        cfg.pairs = pairs.to_vec();
        self.save_config(&cfg)
    }

    pub fn load_settings(&self) -> AppSettings {
        self.load_config().map(|c| c.settings).unwrap_or_default()
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<(), String> {
        let mut cfg = self.load_config()?;
        cfg.version = 1;
        cfg.settings = settings.clone();
        self.save_config(&cfg)
    }

    pub fn lock_pair(&self, id: &str) -> Result<PairLock, String> {
        let path = self.home.join("state").join(format!("{id}.lock"));
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let mut opts = OpenOptions::new();
        opts.create(true).truncate(false).write(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            opts.share_mode(0);
        }
        opts.open(&path).map(PairLock).map_err(|_| {
            "This folder pair is already syncing (maybe a scheduled run). Try again when it finishes.".to_string()
        })
    }

    /// Finds a pair by id, or by name (ignoring case) for the command line.
    pub fn find_pair(&self, id_or_name: &str) -> Result<FolderPair, String> {
        let pairs = self.load_pairs()?;
        pairs
            .iter()
            .find(|p| p.id == id_or_name)
            .or_else(|| pairs.iter().find(|p| p.name.eq_ignore_ascii_case(id_or_name)))
            .cloned()
            .ok_or_else(|| format!("No folder pair called \"{id_or_name}\"."))
    }

    /// Adds a new pair (empty id) or replaces an existing one. Returns the saved pair.
    pub fn upsert_pair(&self, mut pair: FolderPair) -> Result<FolderPair, String> {
        pair.name = pair.name.trim().to_string();
        pair.left = pair.left.trim().to_string();
        pair.right = pair.right.trim().to_string();
        validate_pair(&pair)?;
        pair.schedule.validate()?;
        pair.drives = drives_of(&pair);
        let mut pairs = self.load_pairs()?;
        if pairs.iter().any(|p| p.id != pair.id && p.name.eq_ignore_ascii_case(&pair.name)) {
            return Err(format!("There's already a folder pair called \"{}\".", pair.name));
        }
        let now = || Some(chrono::Local::now().to_rfc3339());
        if pair.id.is_empty() {
            pair.id = new_id();
            pair.schedule_since = now();
            pairs.push(pair.clone());
        } else if let Some(slot) = pairs.iter_mut().find(|p| p.id == pair.id) {
            // New folders mean the old history no longer describes them.
            if norm_root(&slot.left) != norm_root(&pair.left) || norm_root(&slot.right) != norm_root(&pair.right) {
                self.reset_history(&pair.id)?;
            }
            pair.last_run = slot.last_run.clone();
            // Runs "missed" before the schedule was changed weren't really missed.
            pair.schedule_since = if slot.schedule != pair.schedule { now() } else { slot.schedule_since.clone() };
            *slot = pair.clone();
        } else {
            pair.schedule_since = now();
            pairs.push(pair.clone());
        }
        self.save_pairs(&pairs)?;
        Ok(pair)
    }

/// Points a pair at folders whose drive changed letter, keeping its sync history.
    pub fn relocate(&self, old: &FolderPair, moved: &FolderPair, notes: &[String]) -> Result<(), String> {
        let mut snap = self.load_snapshot(&old.id);
        if !snap.entries.is_empty() && snap.matches(&old.left, &old.right) {
            snap.left_root = moved.left.clone();
            snap.right_root = moved.right.clone();
            self.save_snapshot(&old.id, &snap)?;
        }
        let mut pairs = self.load_pairs()?;
        if let Some(p) = pairs.iter_mut().find(|p| p.id == old.id) {
            p.left = moved.left.clone();
            p.right = moved.right.clone();
            self.save_pairs(&pairs)?;
        }
        for n in notes {
            self.log_line(&format!("{}: {n}", old.name));
        }
        Ok(())
    }

    /// Remembers which drives a pair's folders are on, if that changed.
    pub fn remember_drives(&self, pair: &FolderPair) {
        let now = drives_of(pair);
        // A drive that can't be read right now isn't forgotten.
        let next = Drives { left: now.left.or(pair.drives.left.clone()), right: now.right.or(pair.drives.right.clone()) };
        if next == pair.drives {
            return;
        }
        if let Ok(mut pairs) = self.load_pairs() {
            if let Some(p) = pairs.iter_mut().find(|p| p.id == pair.id) {
                p.drives = next;
                let _ = self.save_pairs(&pairs);
            }
        }
    }

    /// Every folder pair and the app settings, as JSON, for moving to another PC or
    /// keeping a copy. Run results and history aren't included.
    pub fn export_json(&self) -> Result<String, String> {
        let cfg = self.load_config()?;
        let pairs = cfg
            .pairs
            .into_iter()
            .map(|mut p| {
                p.last_run = None;
                p.schedule_since = None;
                p
            })
            .collect();
        let mut settings = cfg.settings;
        settings.task_exe = String::new();
        settings.last_version = String::new();
        let export = SettingsExport {
            format: EXPORT_FORMAT.into(),
            version: 1,
            exported_at: chrono::Local::now().to_rfc3339(),
            settings,
            pairs,
        };
        serde_json::to_string_pretty(&export).map_err(|e| e.to_string())
    }

    /// Adds the pairs from an export. Pairs whose name is already taken are left out, and
    /// folders aren't checked (they may be on drives this PC doesn't have yet).
    /// `with_settings` also takes the export's app settings.
    pub fn import_json(&self, text: &str, with_settings: bool) -> Result<ImportSummary, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let export: SettingsExport =
            serde_json::from_str(text).map_err(|_| "That file isn't a Twinfold settings export.".to_string())?;
        if export.format != EXPORT_FORMAT {
            return Err("That file isn't a Twinfold settings export.".into());
        }
        if export.version > 1 {
            return Err("That export is from a newer version of Twinfold. Update Twinfold, then import it.".into());
        }
        let mut pairs = self.load_pairs()?;
        let mut summary = ImportSummary { added: vec![], skipped: vec![], settings: false };
        for mut p in export.pairs {
            if pairs.iter().any(|x| x.name.eq_ignore_ascii_case(&p.name)) {
                summary.skipped.push(p.name);
                continue;
            }
            p.id = new_id();
            std::thread::sleep(std::time::Duration::from_micros(2)); // unique ids
            p.last_run = None;
            p.schedule_since = Some(chrono::Local::now().to_rfc3339());
            pairs.push(p.clone());
            summary.added.push(p);
        }
        self.save_pairs(&pairs)?;
        if with_settings {
            let mut next = export.settings;
            let now = self.load_settings();
            next.task_exe = now.task_exe;
            next.last_version = now.last_version;
            self.save_settings(&next)?;
            summary.settings = true;
        }
        Ok(summary)
    }

    /// Adds pairs (from SyncToy, or anywhere else) without checking their folders.
    /// Names already taken get " (2)" and so on.
    pub fn add_pairs_unchecked(&self, new: Vec<FolderPair>) -> Result<Vec<FolderPair>, String> {
        let mut pairs = self.load_pairs()?;
        let mut added = vec![];
        for mut p in new {
            let base = p.name.trim().to_string();
            let mut name = base.clone();
            let mut n = 2;
            while pairs.iter().any(|x| x.name.eq_ignore_ascii_case(&name)) {
                name = format!("{base} ({n})");
                n += 1;
            }
            p.name = name;
            p.id = new_id();
            std::thread::sleep(std::time::Duration::from_micros(2));
            p.schedule_since = Some(chrono::Local::now().to_rfc3339());
            p.drives = drives_of(&p);
            pairs.push(p.clone());
            added.push(p);
        }
        self.save_pairs(&pairs)?;
        Ok(added)
    }

    pub fn delete_pair(&self, id: &str) -> Result<(), String> {
        let mut pairs = self.load_pairs()?;
        pairs.retain(|p| p.id != id);
        self.save_pairs(&pairs)?;
        let _ = fs::remove_file(self.history_path(id));
        let _ = fs::remove_file(self.verify_path(id));
        self.reset_history(id)
    }

    pub fn load_snapshot(&self, id: &str) -> Snapshot {
        fs::read(self.snapshot_path(id))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save_snapshot(&self, id: &str, snap: &Snapshot) -> Result<(), String> {
        write_atomic(&self.snapshot_path(id), &serde_json::to_vec(snap).map_err(|e| e.to_string())?)
    }

    /// Forgets what the pair looked like last time. The next run deletes nothing.
    pub fn reset_history(&self, id: &str) -> Result<(), String> {
        match fs::remove_file(self.snapshot_path(id)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Appends a timestamped line to the log (app events such as updates).
    pub fn log_line(&self, text: &str) {
        let path = self.log_path();
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(f, "[{}] {text}", chrono::Local::now().to_rfc3339());
        }
    }

    /// True if any pair is syncing right now, in this or any other process.
    pub fn any_pair_syncing(&self) -> bool {
        self.load_pairs().unwrap_or_default().iter().any(|p| self.lock_pair(&p.id).is_err())
    }

    /// Saves the result on the pair, adds it to the pair's run history and appends it to
    /// the log. `trigger` says what started the run: "app", "schedule" or "cli".
    pub fn record_run(&self, report: &RunReport, trigger: &str) -> Result<(), String> {
        let mut pairs = self.load_pairs()?;
        if let Some(p) = pairs.iter_mut().find(|p| p.id == report.pair_id) {
            // Make sure older runs are in the history file before this one goes after them.
            let _ = self.load_history(p);
            p.last_run = Some(LastRun { at: report.started_at.clone(), ok: report.ok(), summary: report.summary() });
            self.save_pairs(&pairs)?;
            let _ = self.append_history(&report.pair_id, &HistoryEntry::from_report(report, trigger));
        }
        let path = self.log_path();
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let mut f = OpenOptions::new().create(true).append(true).open(&path).map_err(|e| e.to_string())?;
        let mut text = format!("[{}] {}: {}\n", report.started_at, report.pair_name, report.summary());
        for e in &report.errors {
            text += &format!("    failed  {:?} on {}: {} — {}\n", e.action, e.target, e.rel, e.message);
        }
        for s in &report.skipped {
            text += &format!("    skipped {}: {}\n", s.rel, s.note);
        }
        f.write_all(text.as_bytes()).map_err(|e| e.to_string())
    }
}
