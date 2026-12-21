//! Daily drive-space observations. Count all disk usage, including other apps.
use crate::backup::{destinations, space};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};
use twinfold_engine::{FolderPair, Side, Store};
#[derive(Serialize, Deserialize)]
struct Reading {
    day: i64,
    free: u64,
    total: u64,
    root: String,
}

fn path(store: &Store, pair: &FolderPair, side: Side) -> PathBuf {
    store
        .home
        .join("history")
        .join(format!("{}-{side}-space.json", pair.id))
}
fn load(file: &Path) -> Vec<Reading> {
    fs::read(file)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}
pub fn sample(store: &Store, pair: &FolderPair) {
    let day = chrono::Utc::now().timestamp() / 86400;
    let _ = fs::create_dir_all(store.home.join("history"));
    for (side, root) in destinations(pair) {
        let Some(s) = space(Path::new(&root)) else {
            continue;
        };
        let file = path(store, pair, side);
        let mut readings = load(&file);
        readings
            .retain(|r| r.day < day && day - r.day <= 30 && r.root == root && r.total == s.total);
        readings.push(Reading {
            day,
            free: s.free,
            total: s.total,
            root,
        });
        if let Ok(bytes) = serde_json::to_vec(&readings) {
            let _ = fs::write(file, bytes);
        }
    }
}

fn trend(data: &[Reading], free: u64) -> String {
    if data.len() < 3 {
        return format!("Forecast needs 3 days of syncs ({} of 3)", data.len());
    }
    let first = &data[0];
    let last = data.last().unwrap();
    let days = last.day - first.day;
    if days <= 0 || first.free <= last.free {
        return format!("No net growth over {days} days");
    }
    let rate = (first.free - last.free) as f64 / days as f64;
    let left = (free as f64 / rate).ceil() as u64;
    format!(
        "About {left} days left at {}/day · {days}-day trend",
        twinfold_engine::human_bytes(rate as u64)
    )
}
pub fn estimate(store: &Store, pair: &FolderPair, side: Side, root: &str) -> Option<String> {
    let s = space(Path::new(root))?;
    let mut readings = load(&path(store, pair, side));
    let today = chrono::Utc::now().timestamp() / 86400;
    readings
        .retain(|r| r.root == root && r.total == s.total && (0..=30).contains(&(today - r.day)));
    Some(trend(&readings, s.free))
}
#[test]
fn forecast_examples() {
    let reading = |day, free| Reading {
        day,
        free,
        total: 1000,
        root: String::new(),
    };
    assert!(trend(&[], 0).contains("3 days"));
    assert!(trend(&[reading(0, 100), reading(1, 80), reading(3, 70)], 60).contains("6 days left"));
    assert!(
        trend(&[reading(0, 100), reading(1, 80), reading(3, 100)], 100).contains("No net growth")
    );
}
