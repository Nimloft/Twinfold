//! twinfold-cli — the SyncToyCmd replacement.
//!
//!   twinfold-cli list
//!   twinfold-cli preview <pair>
//!   twinfold-cli run <pair> [<pair>...]
//!   twinfold-cli run --all
//!   twinfold-cli run <pair> --allow-mass-delete
//!   twinfold-cli export <file>
//!   twinfold-cli import <file> [--with-settings]
//!
//! Uses the same folder pairs as the app. Exit code 0 = all good, 1 = something failed,
//! 3 = `list` found pairs whose scheduled runs are overdue.

use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use twinfold_engine::{self as eng, human_bytes, Action, Side};

const USAGE: &str = "\
Twinfold command line

  twinfold-cli list                     Show folder pairs, and any that missed scheduled runs
  twinfold-cli preview <pair>           Show what a run would do (changes nothing)
  twinfold-cli run <pair> [<pair>...]   Sync the named pairs
  twinfold-cli run --all                Sync every active pair

  twinfold-cli export <file>            Save every folder pair and setting to a file
  twinfold-cli import <file>            Add the folder pairs from such a file
                                        (--with-settings also takes its settings)

  --allow-mass-delete                   Run even if it deletes more than the pair's limit

<pair> is a folder pair's name (use quotes if it has spaces).
Exit codes: 0 all good, 1 something failed, 3 (list) a scheduled pair is overdue.
Results are also written to %APPDATA%\\Twinfold\\logs\\twinfold.log.";

fn arrow(target: Side) -> &'static str {
    match target {
        Side::Right => "→ right",
        Side::Left => "← left ",
    }
}

enum Outcome {
    Ok,
    Failed,
    Overdue,
}

fn list(store: &eng::Store) -> Result<Outcome, String> {
    let pairs = store.load_pairs()?;
    if pairs.is_empty() {
        println!("No folder pairs yet. Create one in the Twinfold app.");
    }
    let now = eng::now_local();
    let mut any_overdue = false;
    for p in pairs {
        println!("{}{}  [{}]", p.name, if p.active { "" } else { "  (inactive)" }, p.mode.label());
        println!("    {}\n    {}", p.left, p.right);
        if p.schedule.enabled {
            println!("    schedule: {}", p.schedule.describe());
        }
        if let Some(r) = &p.last_run {
            println!("    last run {}: {}", r.at, r.summary);
        }
        if let Some(o) = eng::overdue(&p, now) {
            any_overdue = true;
            println!(
                "    OVERDUE: {} scheduled run{} missed, the first at {}",
                o.missed,
                if o.missed == 1 { "" } else { "s" },
                o.first_missed
            );
        }
    }
    Ok(if any_overdue { Outcome::Overdue } else { Outcome::Ok })
}

fn preview(store: &eng::Store, name: &str) -> Result<Outcome, String> {
    let pair = store.find_pair(name)?;
    let plan = eng::preview(&pair, store)?;
    println!("{} [{}]: {} steps", pair.name, pair.mode.label(), plan.ops.len());
    if let Some(alert) = &plan.change_alert { println!("  WARNING: {alert}"); }
    if let Some(alert) = &plan.delete_alert {
        println!("  WARNING: {alert} `run` will only copy new files unless you add --allow-mass-delete.");
    }
    for op in &plan.ops {
        let what = match op.action {
            Action::Copy => format!("copy    {}  {}  ({})", arrow(op.target), op.rel, human_bytes(op.size)),
            Action::Mkdir => format!("mkdir   {}  {}", arrow(op.target), op.rel),
            Action::Rename => format!(
                "rename  on {}  {} → {}",
                op.target,
                op.from_rel.as_deref().unwrap_or_default(),
                op.rel
            ),
            Action::Delete => format!("delete  on {}  {}", op.target, op.rel),
            Action::Rmdir => format!("rmdir   on {}  {}", op.target, op.rel),
        };
        match &op.note {
            Some(n) => println!("  {what}   — {n}"),
            None => println!("  {what}"),
        }
    }
    for s in &plan.skipped {
        println!("  skip    {}   — {}", s.rel, s.note);
    }
    for w in &plan.warnings {
        println!("  warning: {w}");
    }
    for n in &plan.notes {
        println!("  note: {n}");
    }
    Ok(Outcome::Ok)
}

fn run(store: &eng::Store, args: &[String]) -> Result<Outcome, String> {
    let allow = args.iter().any(|a| a == "--allow-mass-delete");
    let names: Vec<&String> = args.iter().filter(|a| *a != "--allow-mass-delete").collect();
    let pairs = if names.iter().any(|n| *n == "--all") {
        store.load_pairs()?.into_iter().filter(|p| p.active).collect::<Vec<_>>()
    } else if names.is_empty() {
        return Err("Name a folder pair to run, or use --all.".into());
    } else {
        names.iter().map(|n| store.find_pair(n)).collect::<Result<Vec<_>, _>>()?
    };
    let cancel = AtomicBool::new(false);
    let mut all_ok = true;
    for pair in pairs {
        println!("{} [{}]", pair.name, pair.mode.label());
        let report = eng::sync_now_with(&pair, store, &mut |_| {}, &cancel, allow);
        let _ = store.record_run(&report, "cli");
        println!("  {} in {:.1}s", report.summary(), report.duration_ms as f64 / 1000.0);
        for e in &report.errors {
            println!("  FAILED {:?} on {}: {} — {}", e.action, e.target, e.rel, e.message);
        }
        for w in &report.warnings {
            println!("  warning: {w}");
        }
        all_ok &= report.ok();
    }
    Ok(if all_ok { Outcome::Ok } else { Outcome::Failed })
}

fn export(store: &eng::Store, path: &str) -> Result<Outcome, String> {
    std::fs::write(path, store.export_json()?).map_err(|e| format!("Couldn't save {path}: {e}"))?;
    println!("Saved {} folder pair(s) and settings to {path}", store.load_pairs()?.len());
    Ok(Outcome::Ok)
}

fn import(store: &eng::Store, args: &[String]) -> Result<Outcome, String> {
    let with_settings = args.iter().any(|a| a == "--with-settings");
    let path = args.iter().find(|a| !a.starts_with("--")).ok_or("Name the file to import.")?;
    let text = std::fs::read_to_string(path).map_err(|e| format!("Couldn't open {path}: {e}"))?;
    let s = store.import_json(&text, with_settings)?;
    for p in &s.added {
        println!("added    {}", p.name);
    }
    for n in &s.skipped {
        println!("skipped  {n} (a pair with that name already exists)");
    }
    if s.settings {
        println!("settings imported");
    }
    if s.added.iter().any(|p| p.schedule.enabled) {
        println!("Their schedules aren't set up yet: in Twinfold, choose Repair schedule on each scheduled pair.");
    }
    Ok(Outcome::Ok)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let store = eng::Store::open_default();
    let result = match args.first().map(String::as_str) {
        Some("list") => list(&store),
        Some("preview") if args.len() == 2 => preview(&store, &args[1]),
        Some("run") => run(&store, &args[1..]),
        Some("export") if args.len() == 2 => export(&store, &args[1]),
        Some("import") if args.len() >= 2 => import(&store, &args[1..]),
        _ => {
            println!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(Outcome::Ok) => ExitCode::SUCCESS,
        Ok(Outcome::Failed) => ExitCode::from(1),
        Ok(Outcome::Overdue) => ExitCode::from(3),
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}
