//! Commands a pair runs before and after each sync: close a program first, mount a
//! drive, or run a script afterwards.
//!
//! They run with cmd.exe (sh elsewhere), with no window, in the left folder, and with
//! these environment variables:
//!
//!   TWINFOLD_PAIR    the folder pair's name
//!   TWINFOLD_LEFT    the left folder
//!   TWINFOLD_RIGHT   the right folder
//!   TWINFOLD_RESULT  after the sync only: "ok" or "failed"

use crate::exec::RunReport;
use crate::model::FolderPair;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A command that runs longer than this is stopped.
pub const HOOK_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// Runs one command and waits for it. Ok(()) if it exited with 0.
fn run_command(pair: &FolderPair, command: &str, result: Option<&str>) -> Result<(), String> {
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new("cmd");
        // raw_arg keeps the user's quoting exactly as typed.
        c.arg("/D").arg("/S").arg("/C").raw_arg(format!("\"{command}\""));
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("sh");
        c.arg("-c").arg(command);
        c
    };
    cmd.env("TWINFOLD_PAIR", &pair.name).env("TWINFOLD_LEFT", &pair.left).env("TWINFOLD_RIGHT", &pair.right);
    if let Some(r) = result {
        cmd.env("TWINFOLD_RESULT", r);
    }
    if Path::new(&pair.left).is_dir() {
        cmd.current_dir(&pair.left);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("couldn't start it: {e}"))?;
    // Read output on threads so a chatty command can't fill the pipe and hang.
    let take = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut s = String::new();
            if let Some(mut r) = r {
                let mut buf = vec![];
                let _ = r.read_to_end(&mut buf);
                s = String::from_utf8_lossy(&buf).into_owned();
            }
            s
        })
    };
    let out = take(child.stdout.take().map(|r| Box::new(r) as Box<dyn Read + Send>));
    let err = take(child.stderr.take().map(|r| Box::new(r) as Box<dyn Read + Send>));
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if started.elapsed() > HOOK_TIMEOUT {
            let _ = child.kill();
            return Err(format!("it was still running after {} minutes, so it was stopped", HOOK_TIMEOUT.as_secs() / 60));
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let text = format!("{}\n{}", err.join().unwrap_or_default(), out.join().unwrap_or_default());
    if status.success() {
        return Ok(());
    }
    // The last thing it said is usually the reason.
    let said: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let tail = said.iter().rev().take(3).rev().copied().collect::<Vec<_>>().join(" / ");
    let code = status.code().map_or("no exit code".to_string(), |c| format!("exit code {c}"));
    Err(if tail.is_empty() { code } else { format!("{code}: {tail}") })
}

/// Runs the pair's before-sync command, if it has one. An Err means don't sync.
/// A failure the pair doesn't stop for comes back as Ok(Some(warning)).
pub fn before_sync(pair: &FolderPair) -> Result<Option<String>, String> {
    let command = pair.options.before_run.trim();
    if command.is_empty() {
        return Ok(None);
    }
    match run_command(pair, command, None) {
        Ok(()) => Ok(None),
        Err(e) if pair.options.stop_if_before_fails => Err(format!("The before-sync command failed ({e}), so the pair wasn't synced.")),
        Err(e) => Ok(Some(format!("The before-sync command failed ({e}); synced anyway."))),
    }
}

/// Runs the pair's after-sync command, if it has one. A failure becomes a warning on the report.
pub fn after_sync(pair: &FolderPair, report: &mut RunReport) {
    let command = pair.options.after_run.trim();
    if command.is_empty() {
        return;
    }
    let result = if report.ok() { "ok" } else { "failed" };
    if let Err(e) = run_command(pair, command, Some(result)) {
        report.warnings.push(format!("The after-sync command failed ({e})."));
    }
}
