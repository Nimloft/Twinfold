//! The few things Twinfold does as administrator, each after Windows asks you (UAC):
//!
//! - copying files that are open in another program, from a shadow copy of the drive
//!   (`Twinfold.exe --copy-in-use <job file>`, a windowless helper that does just that);
//! - setting up the scheduled task of a pair that copies files in use, which has to run
//!   with the highest privileges you have.

use crate::{state, CREATE_NO_WINDOW};
use serde::{Deserialize, Serialize};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use tauri::AppHandle;
use twinfold_engine as eng;

/// PowerShell single-quoted string.
fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// Runs `program` with `args` as administrator and waits for it. Windows shows its
/// permission prompt first. Returns the program's exit code.
pub fn run_elevated(program: &Path, args: &[&str]) -> Result<i32, String> {
    let arg_line = args.iter().map(|a| format!("\"{a}\"")).collect::<Vec<_>>().join(" ");
    let script = format!(
        "$ErrorActionPreference='Stop'; \
         $p = Start-Process -FilePath {} -ArgumentList {} -Verb RunAs -Wait -PassThru -WindowStyle Hidden; \
         exit $p.ExitCode",
        ps_quote(&program.to_string_lossy()),
        ps_quote(&arg_line)
    );
    let out = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Couldn't start PowerShell: {e}"))?;
    let err = String::from_utf8_lossy(&out.stderr).to_lowercase();
    if err.contains("canceled by the user") || err.contains("cancelled by the user") {
        return Err("Windows asked for permission and it wasn't given, so nothing was done.".into());
    }
    match out.status.code() {
        Some(code) if err.trim().is_empty() || code != 1 => Ok(code),
        _ => Err(format!("Couldn't run it as administrator: {}", err.lines().next().unwrap_or("unknown error").trim())),
    }
}

/// One file to copy again, and the side it goes to.
#[derive(Serialize, Deserialize, Clone)]
pub struct Item {
    pub rel: String,
    pub target: eng::Side,
}

/// What the app hands the elevated helper.
#[derive(Serialize, Deserialize)]
struct Job {
    /// Twinfold's data folder: an administrator account that isn't you has another one.
    home: PathBuf,
    pair_id: String,
    items: Vec<Item>,
}

fn result_path(job: &Path) -> PathBuf {
    job.with_extension("result.json")
}

/// "Copy files in use as administrator": copies the given files from a shadow copy,
/// in a helper started as administrator, and returns its report.
#[tauri::command]
pub async fn copy_in_use_as_admin(app: AppHandle, id: String, items: Vec<Item>) -> Result<eng::RunReport, String> {
    let store = state(&app).store.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let dir = store.home.join("jobs");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let job_path = dir.join(format!("copy-in-use-{}.json", chrono::Local::now().format("%Y%m%d%H%M%S%f")));
        let job = Job { home: store.home.clone(), pair_id: id, items };
        std::fs::write(&job_path, serde_json::to_vec(&job).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let outcome = run_elevated(&crate::exe_path(), &["--copy-in-use", &job_path.to_string_lossy()]);
        let result = std::fs::read(result_path(&job_path));
        let _ = std::fs::remove_file(&job_path);
        let _ = std::fs::remove_file(result_path(&job_path));
        outcome?;
        let bytes = result.map_err(|_| "The administrator copy didn't report back. Check the log.".to_string())?;
        serde_json::from_slice::<eng::RunReport>(&bytes).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// `Twinfold.exe --copy-in-use <job file>`: the elevated helper. Exit code 0 when
/// everything was copied.
pub fn copy_in_use_helper(job_path: &str) -> i32 {
    let job_path = Path::new(job_path);
    let Ok(job) = std::fs::read(job_path).map_err(|e| e.to_string()).and_then(|b| serde_json::from_slice::<Job>(&b).map_err(|e| e.to_string()))
    else {
        return 2;
    };
    let store = eng::Store::at(&job.home);
    let report = match store.find_pair(&job.pair_id) {
        Ok(mut pair) => {
            pair.options.copy_in_use = true;
            let items: Vec<(String, eng::Side)> = job.items.iter().map(|i| (i.rel.clone(), i.target)).collect();
            match eng::retry_plan(&pair, &items) {
                Ok(plan) => {
                    let cancel = std::sync::atomic::AtomicBool::new(false);
                    eng::run(&pair, &plan, &Default::default(), &store, &mut |_| {}, &cancel)
                }
                Err(e) => eng::RunReport::failed(&pair.id, &pair.name, e),
            }
        }
        Err(e) => eng::RunReport::failed(&job.pair_id, &job.pair_id, e),
    };
    let _ = store.record_run(&report, "app");
    let _ = std::fs::write(result_path(job_path), serde_json::to_vec(&report).unwrap_or_default());
    if report.ok() {
        0
    } else {
        1
    }
}
