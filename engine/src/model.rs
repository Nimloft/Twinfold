//! Data shared by the engine, the CLI and the app (all of it serialises to JSON).

use serde::{Deserialize, Serialize};
use std::fmt;

/// The three SyncToy actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// New, changed, renamed and deleted files go both ways.
    Synchronize,
    /// Left to right, including renames and deletes made on the left.
    Echo,
    /// Left to right, including renames, but nothing is ever deleted.
    Contribute,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::Synchronize => "Synchronize",
            Mode::Echo => "Echo",
            Mode::Contribute => "Contribute",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub fn other(self) -> Side {
        match self {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        }
    }
}

impl fmt::Display for Side {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Side::Left => "left",
            Side::Right => "right",
        })
    }
}

/// Size and modified time (milliseconds since 1970) of a file. Folders use zeros.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub struct Stamp {
    pub size: u64,
    pub mtime: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// Only files matching one of these are synced (empty = all files).
    pub include: Vec<String>,
    /// Files and folders matching any of these are ignored.
    pub exclude: Vec<String>,
    pub skip_hidden: bool,
    pub skip_system: bool,
    pub skip_read_only: bool,
    /// Compare file contents (hash) instead of size + modified time.
    pub compare_contents: bool,
    /// Send deleted and overwritten-by-delete files to the Recycle Bin.
    pub use_recycle_bin: bool,
    /// Move deleted and overwritten files into `_Twinfold_Archive\<date time>` on the
    /// side being changed, instead of the Recycle Bin. Works on external and network drives.
    pub archive: bool,
    /// Archive folders older than this many days are removed after a run (0 = keep forever).
    pub archive_keep_days: u32,
    pub archive_daily: u32,
    pub archive_weekly: u32,
    pub archive_monthly: u32,
    pub restore_points: bool,
    pub guard_changes: bool,
    pub limit_mib: u32,
    pub limit_start: u32,
    pub limit_end: u32,
    pub idle_minutes: u32,
    pub require_ac: bool,
    pub network: String,
    pub profiles: Vec<String>,
    /// Stop before a run that deletes more than this percentage of one side's files
    /// (and at least [`MASS_DELETE_MIN`] files). 0 turns the check off.
    pub max_delete_percent: u32,
    /// What happens to a file changed on both sides since the last run.
    pub on_conflict: ConflictPolicy,
    /// Files bigger than this many bytes aren't synced (0 = no limit).
    pub max_size: u64,
    /// Files smaller than this many bytes aren't synced (0 = no limit).
    pub min_size: u64,
    /// Only files modified in the last this many days are synced (0 = all files).
    pub max_age_days: u32,
    /// How many files are copied at the same time (1 = one after another).
    pub parallel_copies: u32,
    /// Copy files another program has open, from a Windows shadow copy of the drive.
    /// Needs administrator rights.
    pub copy_in_use: bool,
    /// Command run before each sync (not before a preview), with cmd.exe.
    pub before_run: String,
    /// Command run after each sync. %TWINFOLD_RESULT% is "ok" or "failed".
    pub after_run: String,
    /// Don't sync if the before-sync command fails (exits with a code other than 0).
    pub stop_if_before_fails: bool,
}

/// What happens to a file changed on both sides since the last run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ConflictPolicy {
    /// Synchronize: the newer copy wins. Echo and Contribute: the left copy wins.
    #[default]
    Newer,
    /// Leave it alone until you choose in Twinfold. Unattended runs skip it.
    Ask,
}

/// Which copy of a conflicting file to keep.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Choice {
    /// Nobody has chosen yet: the step is skipped.
    Undecided,
    /// The left copy replaces the right one.
    Left,
    /// The right copy replaces the left one (Echo and Contribute: the right copy is kept as it is).
    Right,
    /// The winning copy takes the name; the other is kept next to it as a "conflict copy".
    Both,
}

/// Both versions of a file that changed on both sides.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Conflict {
    pub left: Stamp,
    pub right: Stamp,
    pub choice: Choice,
}

/// Runs that Twinfold starts by itself while it's running (in the window or the tray).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoRun {
    /// Run when both folders become available, e.g. the backup drive is plugged in.
    pub on_connect: bool,
    /// Run shortly after files change.
    pub watch: bool,
    /// How long things must stay quiet after a change before the run starts.
    pub watch_delay_secs: u32,
}

impl Default for AutoRun {
    fn default() -> Self {
        AutoRun { on_connect: false, watch: false, watch_delay_secs: 60 }
    }
}

/// The drive a folder is on, so a drive that comes back under another letter
/// (E: one day, F: the next) is still recognised.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriveId {
    /// The volume serial number Windows gives the drive when it's formatted.
    pub serial: u32,
    pub label: String,
}

/// The drives a pair's folders were last seen on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Drives {
    pub left: Option<DriveId>,
    pub right: Option<DriveId>,
}

/// Deleting fewer files than this never counts as a mass delete.
pub const MASS_DELETE_MIN: usize = 50;

/// Folder (at the top of a side) that holds archived versions. Never synced.
pub const ARCHIVE_DIR: &str = "_Twinfold_Archive";

impl Default for Options {
    fn default() -> Self {
        Options {
            include: vec![],
            exclude: vec![],
            skip_hidden: false,
            skip_system: true,
            skip_read_only: false,
            compare_contents: false,
            use_recycle_bin: true,
            archive: false,
            archive_keep_days: 30,
            archive_daily: 0,
            archive_weekly: 0,
            archive_monthly: 0,
            restore_points: false,
            guard_changes: true,
            limit_mib: 0,
            limit_start: 0,
            limit_end: 0,
            idle_minutes: 0,
            require_ac: false,
            network: String::new(),
            profiles: vec![],
            max_delete_percent: 25,
            on_conflict: ConflictPolicy::Newer,
            max_size: 0,
            min_size: 0,
            max_age_days: 0,
            parallel_copies: 4,
            copy_in_use: false,
            before_run: String::new(),
            after_run: String::new(),
            stop_if_before_fails: true,
        }
    }
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Repeat {
    #[default]
    Daily,
    Weekly,
    Hourly,
    Logon,
}

/// When a pair runs by itself. Carried out by Windows Task Scheduler, so it works
/// even when Twinfold isn't open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Schedule {
    pub enabled: bool,
    pub repeat: Repeat,
    /// "HH:MM", 24-hour. For Hourly, the first run of the day.
    pub time: String,
    /// Weekly: 0 = Sunday ... 6 = Saturday.
    pub days: Vec<u8>,
    pub every_hours: u32,
    /// Wake the PC from sleep to run.
    pub wake: bool,
    /// Don't start on battery power (and stop if the PC switches to battery).
    pub only_on_ac: bool,
    /// Only start when a network connection is available.
    pub needs_network: bool,
}

impl Default for Schedule {
    fn default() -> Self {
        Schedule { enabled: false, repeat: Repeat::Daily, time: "02:00".into(), days: vec![1, 2, 3, 4, 5], every_hours: 4, wake: false, only_on_ac: false, needs_network: false }
    }
}

impl Schedule {
    pub fn describe(&self) -> String {
        if !self.enabled {
            return "Not scheduled".into();
        }
        match self.repeat {
            Repeat::Daily => format!("Daily at {}", self.time),
            Repeat::Weekly => {
                const NAMES: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
                let mut days = self.days.clone();
                days.sort_by_key(|d| (d + 6) % 7); // Monday first
                let list: Vec<&str> = days.iter().filter_map(|d| NAMES.get(*d as usize).copied()).collect();
                format!("{} at {}", list.join(", "), self.time)
            }
            Repeat::Hourly => format!("Every {} h from {}", self.every_hours.max(1), self.time),
            Repeat::Logon => "When you sign in to Windows".into(),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if !self.enabled {
            return Ok(());
        }
        let ok_time = matches!(self.time.split_once(':'), Some((h, m))
            if h.parse::<u8>().is_ok_and(|h| h < 24) && m.len() == 2 && m.parse::<u8>().is_ok_and(|m| m < 60));
        if !ok_time && self.repeat != Repeat::Logon {
            return Err("Enter the schedule time as HH:MM, e.g. 02:30.".into());
        }
        if self.repeat == Repeat::Weekly && self.days.is_empty() {
            return Err("Pick at least one day for the weekly schedule.".into());
        }
        if self.repeat == Repeat::Hourly && !(1..=23).contains(&self.every_hours) {
            return Err("Hourly schedules repeat every 1 to 23 hours.".into());
        }
        Ok(())
    }
}

/// App-wide preferences (stored next to the folder pairs).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    /// Closing the window keeps Twinfold running in the notification area.
    pub close_to_tray: bool,
    /// Start Twinfold (in the tray) when you sign in to Windows.
    pub start_with_windows: bool,
    /// The exe that scheduled tasks were last pointed at, so they can be
    /// re-pointed if Twinfold moves.
    pub task_exe: String,
    /// Show a Windows notification when a scheduled run fails or is overdue.
    pub notify_problems: bool,
    /// Show a Windows notification after every scheduled run, even successful ones.
    pub notify_success: bool,
    /// What to do about new versions of Twinfold.
    pub updates: UpdateMode,
    /// The version that last ran, to notice when Twinfold has been updated.
    pub last_version: String,
    /// Warn when a pair hasn't synced successfully for this many days (0 = never).
    pub stale_days: u32,
    /// Warn when a destination drive has less than this percentage free (0 = never).
    pub low_space_percent: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum UpdateMode {
    /// Download in the background and install when Twinfold isn't in use.
    Auto,
    /// Check, and offer a one-click update.
    #[default]
    Ask,
    /// Never check by itself.
    Off,
}

impl Default for AppSettings {
    fn default() -> Self {
        AppSettings {
            close_to_tray: false,
            start_with_windows: false,
            task_exe: String::new(),
            notify_problems: true,
            notify_success: false,
            updates: UpdateMode::Ask,
            last_version: String::new(),
            stale_days: 7,
            low_space_percent: 10,
        }
    }
}

/// 138909 → "138,909".
pub fn count(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderPair {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub left: String,
    pub right: String,
    pub mode: Mode,
    #[serde(default)]
    pub options: Options,
    /// Included in "Run all".
    #[serde(default = "yes")]
    pub active: bool,
    #[serde(default)]
    pub last_run: Option<LastRun>,
    /// Runs Twinfold starts by itself while it's running.
    #[serde(default)]
    pub auto: AutoRun,
    #[serde(default)]
    pub schedule: Schedule,
    /// When the schedule was last set up or changed, so runs missed before then
    /// aren't reported as overdue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_since: Option<String>,
    /// The drives the folders are on, to follow a drive whose letter changes.
    #[serde(default)]
    pub drives: Drives,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LastRun {
    pub at: String,
    pub ok: bool,
    pub summary: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Copy,
    Mkdir,
    Rename,
    Delete,
    Rmdir,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    New,
    Changed,
    Conflict,
    Deleted,
    Renamed,
    Restored,
}

/// One step of a plan. `target` is the side that gets changed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Op {
    pub id: usize,
    pub action: Action,
    pub target: Side,
    pub rel: String,
    /// Rename: the old path on the target side.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_rel: Option<String>,
    pub size: u64,
    pub reason: Reason,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// What the target file looked like at preview time (None = it didn't exist).
    /// If it changed since, the step is skipped rather than clobbering new work.
    pub expect: Option<Stamp>,
    /// Set when the file changed on both sides; the choice can be changed before running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict: Option<Conflict>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Skip {
    pub rel: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Plan {
    pub pair_id: String,
    pub mode: Mode,
    pub left_root: String,
    pub right_root: String,
    pub created_at: String,
    /// False on the first run: nothing is deleted until both sides have been seen together.
    pub has_history: bool,
    pub left_count: usize,
    pub right_count: usize,
    pub ops: Vec<Op>,
    pub skipped: Vec<Skip>,
    pub warnings: Vec<String>,
    /// Set when the plan deletes far more than usual (see `Options::max_delete_percent`).
    /// Unattended runs stop instead of carrying it out.
    #[serde(default)]
    pub delete_alert: Option<String>,
    #[serde(default)]
    pub change_alert: Option<String>,
    /// Ids of steps that copy a suspicious new file. A blocked run leaves them out.
    #[serde(default)]
    pub suspicious: Vec<usize>,
    /// Files left alone because of the pair's size or date limits (both sides).
    #[serde(default)]
    pub held: usize,
    /// Things worth knowing that aren't problems, e.g. a drive that changed letter.
    #[serde(default)]
    pub notes: Vec<String>,
}

impl Plan {
    /// Changes which copy of a conflicting file a run keeps.
    pub fn choose(&mut self, op_id: usize, choice: Choice) -> Result<(), String> {
        let mode = self.mode;
        let op = self.ops.iter_mut().find(|o| o.id == op_id).ok_or("That step isn't in the preview.")?;
        let c = op.conflict.as_mut().ok_or("That step isn't a conflict.")?;
        c.choice = choice;
        let newer = if c.left.mtime >= c.right.mtime { Side::Left } else { Side::Right };
        // The copy that ends up under the file's name.
        let winner = match (mode, choice) {
            (_, Choice::Left) => Side::Left,
            (Mode::Synchronize, Choice::Right) => Side::Right,
            (Mode::Synchronize, _) => newer,
            // Echo and Contribute only write to the right.
            _ => Side::Left,
        };
        let (win, lose) = match winner {
            Side::Left => (c.left, c.right),
            Side::Right => (c.right, c.left),
        };
        op.target = winner.other();
        op.size = win.size;
        op.expect = Some(lose);
        Ok(())
    }
}

pub fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}
