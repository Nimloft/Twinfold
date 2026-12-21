//! Independent, pre-sync copies of each destination that will change.
//! Only completed directories are published. Never restore over a live tree.
use crate::{
    protection::Limiter, scan, Filter, FolderPair, Options, Plan, Progress, Side, ARCHIVE_DIR,
};
use chrono::{Datelike, NaiveDateTime};
use std::{
    collections::HashSet,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
const FORMAT: &str = "%Y-%m-%d %H%M%S%.9f";

#[derive(serde::Serialize)]
pub struct RestorePoint {
    pub side: Side,
    pub version: String,
    pub at: String,
}

fn base(pair: &FolderPair, side: Side) -> PathBuf {
    let root = if side == Side::Left {
        &pair.left
    } else {
        &pair.right
    };
    Path::new(root)
        .join(ARCHIVE_DIR)
        .join("Restore points")
        .join(blake3::hash(pair.id.as_bytes()).to_hex().as_str())
}

fn plain(md: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if md.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !md.file_type().is_symlink()
}

fn directory(path: &Path) -> io::Result<()> {
    let md = fs::symlink_metadata(path)?;
    if !md.is_dir() || !plain(&md) {
        return Err(io::Error::other(format!(
            "Expected a regular directory at {}",
            path.display()
        )));
    }
    Ok(())
}

pub fn restore_points(pair: &FolderPair) -> Vec<RestorePoint> {
    let mut list = vec![];
    for side in [Side::Left, Side::Right] {
        let dir = base(pair, side);
        if dir.ancestors().take(3).any(|p| directory(p).is_err()) {
            continue;
        }
        let Ok(items) = fs::read_dir(dir) else {
            continue;
        };
        for item in items.flatten() {
            let version = item.file_name().to_string_lossy().into_owned();
            if let Ok(t) = NaiveDateTime::parse_from_str(&version, FORMAT) {
                if directory(&item.path()).is_ok() {
                    list.push(RestorePoint {
                        side,
                        version,
                        at: t.format("%Y-%m-%dT%H:%M:%S").to_string(),
                    });
                }
            }
        }
    }
    list.sort_by(|a, b| b.version.cmp(&a.version));
    list
}

fn copy_tree(
    src: &Path,
    dst: &Path,
    filter: &Filter,
    limiter: &Limiter,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(&Progress),
    id: &str,
) -> io::Result<()> {
    directory(src)?;
    let tree = scan(src, filter)?;
    if !tree.warnings.is_empty() {
        return Err(io::Error::other(tree.warnings.join(", ")));
    }
    let mut p = Progress {
        pair_id: id.into(),
        done: 0,
        total: tree.entries.len(),
        bytes_done: 0,
        bytes_total: tree.entries.values().map(|e| e.stamp.size).sum(),
        current: String::new(),
        paused: false,
    };
    let mut buf = vec![0; 1024 * 1024];
    let mut last = std::time::Instant::now();
    for entry in tree.entries.values() {
        let from = crate::scan::abs(src, &entry.rel);
        let to = crate::scan::abs(dst, &entry.rel);
        if !plain(&fs::symlink_metadata(&from)?) {
            return Err(io::Error::other("Cannot copy links"));
        }
        p.current = format!("Restore point · {}", entry.rel);
        if entry.is_dir {
            fs::create_dir(&to)?
        } else {
            let mut reader = fs::File::open(&from)?;
            let mut writer = fs::File::create_new(&to)?;
            loop {
                if cancel.load(Ordering::Relaxed) {
                    return Err(io::Error::other("Cancelled"));
                }
                if last.elapsed().as_millis() > 150 || crate::is_paused() {
                    p.paused = crate::is_paused();
                    progress(&p);
                    last = std::time::Instant::now();
                    if p.paused {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        continue;
                    }
                }
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                limiter.wait(n, cancel).map_err(io::Error::other)?;
                writer.write_all(&buf[..n])?;
                p.bytes_done += n as u64;
            }
            let md = reader.metadata()?;
            if crate::scan::stamp_of(&md) != entry.stamp
                || writer.metadata()?.len() != entry.stamp.size
            {
                return Err(io::Error::other(format!(
                    "{} changed during capture",
                    entry.rel
                )));
            }
            writer.set_modified(md.modified()?)?;
        }
        p.done += 1;
    }
    progress(&p);
    Ok(())
}

pub fn capture(
    pair: &FolderPair,
    plan: &Plan,
    excluded: &HashSet<usize>,
    progress: &mut dyn FnMut(&Progress),
    cancel: &AtomicBool,
) -> Result<(), String> {
    let version = chrono::Local::now().format(FORMAT).to_string();
    let filter = Filter::new(&pair.options)?;
    for (side, root) in [(Side::Left, &pair.left), (Side::Right, &pair.right)] {
        if !plan
            .ops
            .iter()
            .any(|o| o.target == side && !excluded.contains(&o.id))
        {
            continue;
        }
        let dir = base(pair, side);
        let tmp = dir.join(format!("{version}.partial"));
        let mut create = || -> io::Result<()> {
            for d in dir
                .ancestors()
                .take(3)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
            {
                if !d.try_exists()? {
                    fs::create_dir(d)?
                }
                directory(d)?;
            }
            fs::create_dir(&tmp)?;
            copy_tree(
                Path::new(root),
                &tmp,
                &filter,
                &Limiter::new(&pair.options),
                cancel,
                progress,
                &pair.id,
            )
            .and_then(|_| fs::rename(&tmp, dir.join(&version)))
            .inspect_err(|_| {
                let _ = fs::remove_dir_all(&tmp);
            })
        };
        create().map_err(|e| format!("{side}: {e}"))?;
    }
    Ok(())
}

pub fn restore_point(
    pair: &FolderPair,
    side: Side,
    version: &str,
    parent: &Path,
) -> Result<PathBuf, String> {
    let point = restore_points(pair)
        .into_iter()
        .find(|p| p.side == side && p.version == version)
        .ok_or("Restore point unavailable")?;
    let src = base(pair, side).join(&point.version);
    let parent = parent.canonicalize().map_err(|e| e.to_string())?;
    for root in [&pair.left, &pair.right] {
        if let Ok(path) = Path::new(root).canonicalize() {
            if Path::new(&parent.to_string_lossy().to_lowercase())
                .starts_with(path.to_string_lossy().to_lowercase())
            {
                return Err("Choose a folder outside the synced pair.".into());
            }
        }
    }
    let dst = parent.join(format!("Twinfold {side} {version}"));
    let options = Options {
        skip_system: false,
        ..Default::default()
    };
    let filter = Filter::new(&options)?;
    fs::create_dir(&dst).map_err(|e| format!("Choose another location. {e}"))?;
    copy_tree(
        &src,
        &dst,
        &filter,
        &Limiter::new(&options),
        &AtomicBool::new(false),
        &mut |_| {},
        &pair.id,
    )
    .map_err(|e| format!("Incomplete restore in {}: {e}", dst.display()))?;
    Ok(dst)
}

// Retain all recent runs plus the latest run in each selected calendar period.
fn retained(times: &[NaiveDateTime], now: NaiveDateTime, o: &Options) -> HashSet<NaiveDateTime> {
    let mut seen = HashSet::new();
    let mut keep = HashSet::new();
    for &t in times {
        let age = now.date().signed_duration_since(t.date()).num_days();
        let months = (now.year() - t.year()) * 12 + now.month() as i32 - t.month() as i32;
        let weeks = (age + t.weekday().num_days_from_monday() as i64) / 7;
        let daily = age < i64::from(o.archive_daily) && seen.insert((0, age));
        let weekly = weeks < i64::from(o.archive_weekly) && seen.insert((1, weeks));
        let monthly =
            i64::from(months) < i64::from(o.archive_monthly) && seen.insert((2, months as i64));
        if o.archive_keep_days == 0
            || (now - t).num_days() < o.archive_keep_days as i64
            || daily
            || weekly
            || monthly
        {
            keep.insert(t);
        }
    }
    keep
}

pub fn prune(pair: &FolderPair, report: &mut crate::RunReport) {
    if !pair.options.archive || pair.options.archive_keep_days == 0 {
        return;
    }
    for side in [Side::Left, Side::Right] {
        let dir = base(pair, side);
        let archive = dir.parent().unwrap().parent().unwrap();
        for (root, fmt) in [
            (archive, crate::exec::ARCHIVE_STAMP),
            (dir.as_path(), FORMAT),
        ] {
            if root
                .ancestors()
                .take_while(|p| p.starts_with(archive))
                .any(|p| directory(p).is_err())
            {
                continue;
            }
            let Ok(entries) = fs::read_dir(root) else {
                continue;
            };
            let mut runs = vec![];
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if let Ok(t) = NaiveDateTime::parse_from_str(&name, fmt) {
                    if t.format(fmt).to_string() == name && directory(&entry.path()).is_ok() {
                        runs.push((t, entry.path()));
                    }
                }
            }
            runs.sort_by_key(|run| std::cmp::Reverse(run.0));
            let keep = retained(
                &runs.iter().map(|x| x.0).collect::<Vec<_>>(),
                chrono::Local::now().naive_local(),
                &pair.options,
            );
            for (t, path) in runs {
                if !keep.contains(&t) {
                    if let Err(e) = fs::remove_dir_all(&path) {
                        report
                            .warnings
                            .push(format!("Couldn't prune {}: {e}", path.display()))
                    }
                }
            }
        }
    }
}

#[test]
fn calendar_tiers_keep_latest_per_period() {
    let date = |s: &str| NaiveDateTime::parse_from_str(s, crate::exec::ARCHIVE_STAMP).unwrap();
    let now = date("2026-12-21 120000");
    let runs = [
        "2026-12-21 100000",
        "2026-12-19 180000",
        "2026-12-19 110000",
        "2026-12-18 110000",
        "2026-12-10 110000",
        "2026-11-25 110000",
        "2026-11-01 110000",
    ]
    .map(date);
    let options = Options {
        archive_keep_days: 1,
        archive_daily: 4,
        archive_weekly: 3,
        archive_monthly: 2,
        ..Default::default()
    };
    assert_eq!(
        retained(&runs, now, &options),
        HashSet::from([runs[0], runs[1], runs[3], runs[4], runs[5]])
    );
}
