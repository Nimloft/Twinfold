//! Per-pair schedules, carried out by Windows Task Scheduler.
//!
//! Each scheduled pair gets a task under \Twinfold\ that runs `Twinfold.exe --run <id>`.
//! That mode shows no window, syncs, records the result and exits, so schedules work
//! while the app is closed. Missed runs (PC off) start as soon as possible afterwards.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use twinfold_engine::{FolderPair, Repeat};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn task_name(pair: &FolderPair) -> String {
    let clean: String = pair
        .name
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) || c.is_control() { '_' } else { c })
        .collect();
    format!("\\{}\\{}", crate::APP_NAME, clean.trim().trim_end_matches('.'))
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn current_user() -> String {
    let user = std::env::var("USERNAME").unwrap_or_default();
    match std::env::var("USERDOMAIN") {
        Ok(d) if !d.is_empty() => format!("{d}\\{user}"),
        _ => user,
    }
}

pub fn task_xml(pair: &FolderPair, exe: &Path, user: &str, today: &str) -> String {
    let s = &pair.schedule;
    let start = format!("{today}T{}:00", s.time);
    let daily = "<ScheduleByDay><DaysInterval>1</DaysInterval></ScheduleByDay>";
    let trigger = match s.repeat {
        Repeat::Daily => format!(
            "<CalendarTrigger><StartBoundary>{start}</StartBoundary><Enabled>true</Enabled>{daily}</CalendarTrigger>"
        ),
        Repeat::Weekly => {
            const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
            let days: String = s.days.iter().filter_map(|d| DAYS.get(*d as usize)).map(|d| format!("<{d} />")).collect();
            format!(
                "<CalendarTrigger><StartBoundary>{start}</StartBoundary><Enabled>true</Enabled>\
                 <ScheduleByWeek><DaysOfWeek>{days}</DaysOfWeek><WeeksInterval>1</WeeksInterval></ScheduleByWeek></CalendarTrigger>"
            )
        }
        // Every N hours, restarting from the chosen time each day.
        Repeat::Hourly => format!(
            "<CalendarTrigger><Repetition><Interval>PT{}H</Interval><Duration>P1D</Duration>\
             <StopAtDurationEnd>false</StopAtDurationEnd></Repetition><StartBoundary>{start}</StartBoundary>\
             <Enabled>true</Enabled>{daily}</CalendarTrigger>",
            s.every_hours.clamp(1, 23)
        ),
        // A short delay gives USB drives and network shares time to appear.
        Repeat::Logon => format!(
            "<LogonTrigger><Enabled>true</Enabled><UserId>{}</UserId><Delay>PT2M</Delay></LogonTrigger>",
            esc(user)
        ),
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Author>Twinfold</Author>
    <Description>Twinfold: sync the folder pair "{name}" ({mode}).</Description>
  </RegistrationInfo>
  <Triggers>{trigger}</Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>{level}</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>{ac}</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>{ac}</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>{net}</RunOnlyIfNetworkAvailable>
    <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>{wake}</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>"{exe}"</Command>
      <Arguments>--run {id}</Arguments>
    </Exec>
  </Actions>
</Task>
"#,
        name = esc(&pair.name),
        mode = pair.mode.label(),
        user = esc(user),
        wake = s.wake,
        ac = s.only_on_ac,
        net = s.needs_network,
        exe = esc(&exe.to_string_lossy()),
        id = esc(&pair.id),
        // Copying files in use reads a shadow copy of the drive, which needs administrator rights.
        level = if pair.options.copy_in_use { "HighestAvailable" } else { "LeastPrivilege" },
    )
}

fn schtasks(args: &[&str]) -> Result<String, String> {
    let out = Command::new("schtasks")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Couldn't start Task Scheduler: {e}"))?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if out.status.success() {
        Ok(text)
    } else {
        Err(text.trim().trim_start_matches("ERROR: ").to_string())
    }
}

/// Creates or replaces the pair's task.
pub fn register(pair: &FolderPair, exe: &Path) -> Result<(), String> {
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let xml = task_xml(pair, exe, &current_user(), &today);
    // Task Scheduler expects UTF-16 with a byte-order mark.
    let mut bytes = vec![0xFF, 0xFE];
    for unit in xml.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let file = std::env::temp_dir().join(format!("twinfold-task-{}.xml", pair.id));
    std::fs::write(&file, bytes).map_err(|e| e.to_string())?;
    let name = task_name(pair);
    let path = file.to_string_lossy().into_owned();
    let mut result = schtasks(&["/Create", "/F", "/TN", &name, "/XML", &path]).map(|_| ());
    // A task that runs with your highest privileges can only be set up as administrator:
    // Windows asks once.
    if pair.options.copy_in_use && result.as_ref().is_err_and(|e| e.to_lowercase().contains("access")) {
        result = crate::elevate::run_elevated(Path::new("schtasks"), &["/Create", "/F", "/TN", &name, "/XML", &path])
            .and_then(|code| if code == 0 { Ok(()) } else { Err(format!("Task Scheduler said no (exit code {code})")) });
    }
    let _ = std::fs::remove_file(&file);
    result
}

/// Removes a task if it exists.
pub fn remove(name: &str) {
    let _ = schtasks(&["/Delete", "/F", "/TN", name]);
}

/// Makes Task Scheduler match the pair's schedule.
pub fn apply(pair: &FolderPair, exe: &Path) -> Result<(), String> {
    if pair.schedule.enabled {
        register(pair, exe)
    } else {
        remove(&task_name(pair));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use twinfold_engine::{FolderPair, Mode, Options, Schedule};

    /// Registers each kind of schedule with the real Task Scheduler, reads it back, deletes it.
    #[test]
    fn task_scheduler_accepts_every_schedule_kind() {
        let exe = std::env::current_exe().unwrap();
        for (repeat, expect) in [
            (Repeat::Daily, "Daily"),
            (Repeat::Weekly, "Weekly"),
            (Repeat::Hourly, "Daily"),
            (Repeat::Logon, "At logon"),
        ] {
            let pair = FolderPair {
                id: "selftest".into(),
                name: "zz Twinfold self-test <&>".into(),
                left: "C:\\a".into(),
                right: "C:\\b".into(),
                mode: Mode::Echo,
                options: Options::default(),
                active: true,
                last_run: None,
                schedule: Schedule {
                    enabled: true,
                    repeat,
                    time: "03:45".into(),
                    days: vec![1, 3, 5],
                    every_hours: 6,
                    wake: true,
                    only_on_ac: true,
                    needs_network: true,
                },
                schedule_since: None,
                auto: Default::default(),
                drives: Default::default(),
            };
            register(&pair, &exe).unwrap_or_else(|e| panic!("{repeat:?}: {e}"));
            let q = schtasks(&["/Query", "/TN", &task_name(&pair), "/V", "/FO", "LIST"]).unwrap();
            let info = query(&pair).expect("task readable");
            let xml = schtasks(&["/Query", "/TN", &task_name(&pair), "/XML"]).unwrap();
            remove(&task_name(&pair));
            assert!(q.contains(expect), "{repeat:?}:\n{q}");
            assert!(q.contains("--run selftest"), "{q}");
            assert_eq!(info.command.as_deref(), Some(exe.as_path()));
            assert!(info.enabled);
            assert_eq!(info.last_result.and_then(describe_result), None, "never run yet is fine");
            assert!(xml.contains("<DisallowStartIfOnBatteries>true"), "{xml}");
            assert!(xml.contains("<RunOnlyIfNetworkAvailable>true"), "{xml}");
            assert!(query(&pair).is_none(), "gone after remove");
            assert!(schtasks(&["/Query", "/TN", &task_name(&pair)]).is_err(), "task deleted");
        }
    }
}

/// Runs the pair's task right away (used to test a schedule).
pub fn run_now(pair: &FolderPair) -> Result<(), String> {
    schtasks(&["/Run", "/TN", &task_name(pair)]).map(|_| ())
}

/// What Task Scheduler currently holds for a pair.
#[derive(Debug, Clone)]
pub struct TaskInfo {
    /// The program the task starts (None if it couldn't be read reliably).
    pub command: Option<PathBuf>,
    pub enabled: bool,
    /// The exit code / error of the last attempt to start it.
    pub last_result: Option<u32>,
}

fn between<'a>(text: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let start = text.find(open)? + open.len();
    let len = text[start..].find(close)?;
    Some(&text[start..start + len])
}

/// Reads the pair's task back. None if there is no such task.
pub fn query(pair: &FolderPair) -> Option<TaskInfo> {
    let name = task_name(pair);
    let xml = schtasks(&["/Query", "/TN", &name, "/XML"]).ok()?;
    let command = between(&xml, "<Command>", "</Command>")
        .map(|c| c.trim().trim_matches('"').replace("&amp;", "&"))
        // Non-ASCII paths can come back mangled; don't judge a path we can't read.
        .filter(|c| !c.contains('\u{FFFD}'))
        .map(PathBuf::from);
    let enabled = xml
        .find("<Settings>")
        .and_then(|i| between(&xml[i..], "<Enabled>", "</Enabled>"))
        .is_none_or(|e| e.trim() != "false");
    // The CSV's "Task To Run" column isn't quoted properly, but the columns before it
    // are plain: host, name, next run, status, logon mode, last run, last result.
    let csv = schtasks(&["/Query", "/TN", &name, "/V", "/FO", "CSV", "/NH"]).ok();
    let last_result = csv.as_deref().and_then(|line| {
        let field = line.trim().split("\",\"").nth(6)?;
        field.trim_matches('"').parse::<i64>().ok().map(|n| n as u32)
    });
    Some(TaskInfo { command, enabled, last_result })
}

/// Plain-English meaning of a task's last result, if it's a problem.
pub fn describe_result(code: u32) -> Option<String> {
    Some(match code {
        // 0 = fine, 1 = the sync ran but some files failed (shown with the last run),
        // 0x41301 running, 0x41303 not run yet, 0x41306 stopped by the user.
        0 | 1 | 0x41301 | 0x41303 | 0x41306 => return None,
        2 => "Twinfold couldn't find this folder pair when the task ran.".into(),
        0x8007_0002 | 0x8007_0003 => {
            "Windows couldn't find the Twinfold program the task points at (error 0x80070002).".into()
        }
        0x8007_0005 => "Windows refused to start the task: access denied (0x80070005).".into(),
        0x8007_010B => "The task's start-in folder doesn't exist (0x8007010B).".into(),
        0x8007_10E0 => {
            "Windows declined to start the task, usually because a condition wasn't met \
             (on battery, offline) or the account wasn't signed in (0x800710E0)."
                .into()
        }
        0x0004_1325 => "The task is queued behind another instance (0x41325).".into(),
        0xC000_013A => "The run was stopped when Windows shut down or the user signed out (0xC000013A).".into(),
        other => format!("Task Scheduler reported error 0x{other:08X} the last time it tried to run Twinfold."),
    })
}
