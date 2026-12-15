//! Pausing a run. In its own test file (its own process): pausing holds every run in
//! the process, so it mustn't share one with other tests.

use std::fs;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};
use tempfile::TempDir;
use twinfold_engine::*;

#[test]
fn a_paused_run_waits_then_finishes() {
    let tmp = TempDir::new().unwrap();
    let (left, right) = (tmp.path().join("L"), tmp.path().join("R"));
    fs::create_dir_all(&left).unwrap();
    fs::create_dir_all(&right).unwrap();
    for i in 0..40 {
        fs::write(left.join(format!("f{i}.bin")), vec![7u8; 300_000]).unwrap();
    }
    let pair = FolderPair {
        id: "p".into(),
        name: "P".into(),
        left: left.to_string_lossy().into(),
        right: right.to_string_lossy().into(),
        mode: Mode::Echo,
        options: Options { parallel_copies: 2, ..Options::default() },
        active: true,
        last_run: None,
        schedule: Schedule::default(),
        schedule_since: None,
        auto: AutoRun::default(),
        drives: Drives::default(),
    };
    let store = Store::at(tmp.path().join("home"));
    let resumer = std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(700));
        set_paused(false);
    });
    let started = Instant::now();
    let mut paused_seen = false;
    let mut pausing = true;
    let r = sync_now(
        &pair,
        &store,
        &mut |p| {
            if pausing {
                pausing = false;
                set_paused(true);
            }
            paused_seen |= p.paused;
        },
        &AtomicBool::new(false),
    );
    resumer.join().unwrap();
    assert!(r.ok(), "{:?}", r.errors);
    assert_eq!(r.counts.copied, 40);
    assert!(paused_seen, "progress said it was paused");
    assert!(started.elapsed() >= Duration::from_millis(600), "waited while paused");
    assert!(!is_paused(), "a finished run doesn't stay paused");

    // Cancelling a paused run stops it.
    for i in 0..5 {
        fs::write(left.join(format!("g{i}.bin")), vec![1u8; 1000]).unwrap();
    }
    let cancel = AtomicBool::new(false);
    let mut first = true;
    let r = sync_now(
        &pair,
        &store,
        &mut |_| {
            if first {
                first = false;
                set_paused(true);
                cancel.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        },
        &cancel,
    );
    assert!(r.cancelled);
    assert!(!is_paused());
}
