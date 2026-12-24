//! Is a pair keeping to its schedule? And what happened on each past run?
//!
//! Scheduled runs are started by Windows Task Scheduler, so when Windows can't start
//! Twinfold at all (the exe moved, the task was deleted) nothing gets recorded. The only
//! way to notice is to work out when the schedule *should* have fired and compare that
//! with the runs that were actually recorded.

use crate::exec::RunReport;
use crate::model::{FolderPair, Repeat, Schedule};
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Serialize};

/// How late a run may start before it counts as missed. Task Scheduler catches up
/// within minutes of the PC waking or starting, so an hour is generous.
pub const GRACE_MINUTES: i64 = 60;

/// Never list more missed runs than this.
const MAX_DUE: usize = 1000;

/// The current local wall-clock time.
pub fn now_local() -> NaiveDateTime {
    Local::now().naive_local()
}

/// An RFC 3339 time (any offset) as local wall-clock time.
pub fn parse_local(s: &str) -> Option<NaiveDateTime> {
    DateTime::parse_from_rfc3339(s).ok().map(|t| t.with_timezone(&Local).naive_local())
}

fn to_iso(t: NaiveDateTime) -> String {
    match t.and_local_timezone(Local).earliest() {
        Some(t) => t.to_rfc3339(),
        None => t.format("%Y-%m-%dT%H:%M:%S").to_string(),
    }
}

impl Schedule {
    fn start(&self) -> Option<NaiveTime> {
        NaiveTime::parse_from_str(&self.time, "%H:%M").ok()
    }

    /// Fire times of the trigger that starts on `day`. An "every N hours" trigger
    /// starts at the chosen time and repeats for one day, so it can spill past midnight.
    fn fires_from(&self, day: NaiveDate) -> Vec<NaiveDateTime> {
        let Some(t) = self.start() else { return vec![] };
        let first = day.and_time(t);
        match self.repeat {
            Repeat::Daily => vec![first],
            Repeat::Weekly => {
                let wd = day.weekday().num_days_from_sunday() as u8;
                if self.days.contains(&wd) {
                    vec![first]
                } else {
                    vec![]
                }
            }
            Repeat::Hourly => {
                let n = self.every_hours.clamp(1, 23) as i64;
                (0..).map(|k| k * n).take_while(|h| *h < 24).map(|h| first + Duration::hours(h)).collect()
            }
            Repeat::Logon => vec![],
        }
    }

    /// Times the schedule should have fired after `from` and up to `to`, oldest first.
    /// Sign-in schedules have no fixed times, so they never have any.
    pub fn due_between(&self, from: NaiveDateTime, to: NaiveDateTime) -> Vec<NaiveDateTime> {
        if !self.enabled || self.repeat == Repeat::Logon || to <= from {
            return vec![];
        }
        // Don't walk years of days for a pair that hasn't run in ages.
        let from = from.max(to - Duration::days(400));
        let mut out = vec![];
        let mut day = from.date() - Duration::days(1);
        while day <= to.date() {
            for t in self.fires_from(day) {
                if t > from && t <= to {
                    out.push(t);
                }
            }
            day += Duration::days(1);
        }
        out.sort();
        out.dedup();
        if out.len() > MAX_DUE {
            out.drain(..out.len() - MAX_DUE);
        }
        out
    }
}

/// A scheduled pair whose runs haven't been happening.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Overdue {
    /// Scheduled runs that should have happened since the last recorded one.
    pub missed: usize,
    /// The first and the latest of those (RFC 3339).
    pub first_missed: String,
    pub last_missed: String,
}

/// Works out whether `pair` has missed scheduled runs as of `now` (local time).
pub fn overdue(pair: &FolderPair, now: NaiveDateTime) -> Option<Overdue> {
    let s = &pair.schedule;
    if !s.enabled || s.repeat == Repeat::Logon {
        return None;
    }
    // Count from the later of the last run and the moment the schedule was set up.
    let last = pair.last_run.as_ref().and_then(|r| parse_local(&r.at));
    let since = pair.schedule_since.as_deref().and_then(parse_local);
    let from = match (last, since) {
        (Some(a), Some(b)) => a.max(b),
        (Some(a), None) | (None, Some(a)) => a,
        (None, None) => return None,
    };
    let due = s.due_between(from, now - Duration::minutes(GRACE_MINUTES));
    Some(Overdue {
        missed: due.len(),
        first_missed: to_iso(*due.first()?),
        last_missed: to_iso(*due.last()?),
    })
}

/// One past run, kept in `history\<pair id>.jsonl`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct HistoryEntry {
    pub at: String,
    pub ok: bool,
    /// "app", "schedule" or "cli". Empty for runs recovered from the log.
    pub trigger: String,
    pub duration_ms: u64,
    pub copied: usize,
    pub created: usize,
    pub renamed: usize,
    pub deleted: usize,
    pub skipped: usize,
    pub failed: usize,
    pub bytes: u64,
    pub cancelled: bool,
    pub failure: Option<String>,
    pub summary: String,
}

impl HistoryEntry {
    pub fn from_report(r: &RunReport, trigger: &str) -> HistoryEntry {
        HistoryEntry {
            at: r.started_at.clone(),
            ok: r.ok(),
            trigger: trigger.to_string(),
            duration_ms: r.duration_ms,
            copied: r.counts.copied,
            created: r.counts.created,
            renamed: r.counts.renamed,
            deleted: r.counts.deleted,
            skipped: r.skipped.len(),
            failed: r.errors.len(),
            bytes: r.bytes,
            cancelled: r.cancelled,
            failure: r.failure.clone(),
            summary: r.summary(),
        }
    }

    /// Rebuilds an entry from a log line's summary ("2,441 copied (890.5 MB), 564 folders created").
    pub fn from_summary(at: &str, summary: &str) -> HistoryEntry {
        let mut e = HistoryEntry { at: at.to_string(), summary: summary.to_string(), ..Default::default() };
        if let Some(f) = summary.strip_prefix("Didn't run: ") {
            e.failure = Some(f.to_string());
            return e;
        }
        let held = summary.strip_prefix(crate::exec::HELD_PREFIX);
        let mut text = held.map_or(summary, |s| s.split(". The rest needs").next().unwrap_or(s));
        if let Some(rest) = text.strip_prefix("Cancelled — ") {
            e.cancelled = true;
            text = rest;
        }
        for part in text.split(", ") {
            let mut words = part.split_whitespace();
            let Some(n) = words.next().and_then(|w| w.replace(',', "").parse::<usize>().ok()) else { continue };
            match words.next().unwrap_or_default() {
                "copied" => {
                    e.copied = n;
                    e.bytes = parse_bytes(part).unwrap_or(0);
                }
                "folder" | "folders" => e.created = n,
                "renamed" => e.renamed = n,
                "deleted" => e.deleted = n,
                "skipped" => e.skipped = n,
                "failed" => e.failed = n,
                _ => {}
            }
        }
        e.ok = !e.cancelled && e.failed == 0 && held.is_none();
        e
    }
}

/// "(890.5 MB)" inside `s` → bytes.
fn parse_bytes(s: &str) -> Option<u64> {
    let inner = s.split_once('(')?.1.split_once(')')?.0;
    let (num, unit) = inner.split_once(' ')?;
    let v: f64 = num.parse().ok()?;
    let mult = match unit {
        "B" => 1.0,
        "KB" => 1024.0,
        "MB" => 1024.0 * 1024.0,
        "GB" => 1024.0 * 1024.0 * 1024.0,
        "TB" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some((v * mult) as u64)
}

/// Scheduled times between the first recorded run and `now` that no run answered:
/// no run started between that time and the next one. Shown as gaps in the history.
pub fn missed_runs(pair: &FolderPair, history: &[HistoryEntry], now: NaiveDateTime) -> Vec<String> {
    let s = &pair.schedule;
    let mut runs: Vec<NaiveDateTime> = history.iter().filter_map(|h| parse_local(&h.at)).collect();
    runs.sort();
    let Some(first) = runs.first().copied() else { return vec![] };
    let since = pair.schedule_since.as_deref().and_then(parse_local);
    let from = since.map_or(first, |s| s.max(first));
    let due = s.due_between(from, now - Duration::minutes(GRACE_MINUTES));
    let mut out = vec![];
    for (i, d) in due.iter().enumerate() {
        let next = due.get(i + 1).copied().unwrap_or(now);
        if !runs.iter().any(|r| r >= d && *r < next) {
            out.push(to_iso(*d));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    fn sched(repeat: Repeat, time: &str) -> Schedule {
        Schedule { enabled: true, repeat, time: time.into(), ..Schedule::default() }
    }

    fn pair(s: Schedule, last: Option<&str>) -> FolderPair {
        FolderPair {
            id: "p".into(),
            name: "P".into(),
            left: "L".into(),
            right: "R".into(),
            mode: Mode::Echo,
            options: Options::default(),
            active: true,
            last_run: last.map(|t| LastRun { at: to_iso(at(t)), ok: true, summary: String::new() }),
            schedule: s,
            schedule_since: None,
            auto: Default::default(),
            drives: Default::default(),
        }
    }

    #[test]
    fn daily_due_times() {
        let s = sched(Repeat::Daily, "00:00");
        let due = s.due_between(at("2026-12-08 00:00"), at("2026-12-15 12:00"));
        assert_eq!(due.len(), 7, "{due:?}");
        assert_eq!(due[0], at("2026-12-09 00:00"));
        assert_eq!(due[6], at("2026-12-15 00:00"));
    }

    #[test]
    fn weekly_due_times() {
        // 2026-12-14 is a Monday.
        let s = Schedule { days: vec![1, 3], ..sched(Repeat::Weekly, "18:00") };
        let due = s.due_between(at("2026-12-13 00:00"), at("2026-12-20 00:00"));
        assert_eq!(due, vec![at("2026-12-14 18:00"), at("2026-12-16 18:00")]);
    }

    #[test]
    fn hourly_spills_past_midnight() {
        let s = Schedule { every_hours: 8, ..sched(Repeat::Hourly, "20:00") };
        let due = s.due_between(at("2026-12-14 19:00"), at("2026-12-15 13:00"));
        assert_eq!(due, vec![at("2026-12-14 20:00"), at("2026-12-15 04:00"), at("2026-12-15 12:00")]);
    }

    #[test]
    fn overdue_counts_missed_runs() {
        let p = pair(sched(Repeat::Daily, "00:00"), Some("2026-12-08 00:00"));
        let o = overdue(&p, at("2026-12-15 12:06")).unwrap();
        assert_eq!(o.missed, 7);
        // Within the grace period after a due time, it isn't missed yet.
        let p = pair(sched(Repeat::Daily, "00:00"), Some("2026-12-14 00:00"));
        assert!(overdue(&p, at("2026-12-15 00:30")).is_none());
        assert_eq!(overdue(&p, at("2026-12-15 01:30")).unwrap().missed, 1);
    }

    #[test]
    fn overdue_ignores_logon_off_and_new_schedules() {
        assert!(overdue(&pair(sched(Repeat::Logon, "00:00"), Some("2026-01-01 00:00")), at("2026-12-15 12:00")).is_none());
        let off = Schedule { enabled: false, ..sched(Repeat::Daily, "00:00") };
        assert!(overdue(&pair(off, Some("2026-01-01 00:00")), at("2026-12-15 12:00")).is_none());
        let mut p = pair(sched(Repeat::Daily, "00:00"), Some("2026-12-01 00:00"));
        p.schedule_since = Some(to_iso(at("2026-12-15 09:00")));
        assert!(overdue(&p, at("2026-12-15 12:00")).is_none());
    }

    #[test]
    fn summary_round_trip() {
        let e = HistoryEntry::from_summary(
            "2026-12-05T00:00:16+00:00",
            "8,037 copied (2.5 GB), 1,538 folders created, 130,609 deleted, 84 skipped, 1 failed",
        );
        assert_eq!((e.copied, e.created, e.deleted, e.skipped, e.failed), (8037, 1538, 130_609, 84, 1));
        assert!(e.bytes > 2_600_000_000 && e.bytes < 2_700_000_000);
        assert!(!e.ok);
        let e = HistoryEntry::from_summary("x", "Didn't run: The left folder is empty");
        assert_eq!(e.failure.as_deref(), Some("The left folder is empty"));
        assert!(HistoryEntry::from_summary("x", "Already in sync").ok);
    }

    #[test]
    fn missed_runs_are_the_gaps() {
        let p = pair(sched(Repeat::Daily, "00:00"), None);
        let h: Vec<HistoryEntry> = ["2026-12-01 00:00", "2026-12-02 00:00", "2026-12-04 00:01"]
            .iter()
            .map(|t| HistoryEntry { at: to_iso(at(t)), ..Default::default() })
            .collect();
        let missed = missed_runs(&p, &h, at("2026-12-05 12:00"));
        assert_eq!(missed.len(), 2, "{missed:?}"); // 3rd and 5th
        assert!(missed[0].starts_with("2026-12-03T00:00"));
        assert!(missed[1].starts_with("2026-12-05T00:00"));
    }
}
