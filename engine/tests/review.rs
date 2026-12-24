//! Runs that a safety check blocks: new files are still copied, the rest waits.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;
use tempfile::TempDir;
use twinfold_engine::*;

struct Fx {
    _tmp: TempDir,
    left: PathBuf,
    right: PathBuf,
    store: Store,
    pair: FolderPair,
}

const T0: i64 = 1_735_689_600;

fn fx(mode: Mode) -> Fx {
    let tmp = TempDir::new().unwrap();
    let (left, right) = (tmp.path().join("L"), tmp.path().join("R"));
    fs::create_dir_all(&left).unwrap();
    fs::create_dir_all(&right).unwrap();
    let store = Store::at(tmp.path().join("home"));
    let pair = FolderPair {
        id: "test".into(),
        name: "Test".into(),
        left: left.to_string_lossy().into(),
        right: right.to_string_lossy().into(),
        mode,
        options: Options { use_recycle_bin: false, ..Options::default() },
        active: true,
        last_run: None,
        schedule: Schedule::default(),
        schedule_since: None,
        auto: AutoRun::default(),
        drives: Drives::default(),
    };
    Fx { _tmp: tmp, left, right, store, pair }
}

fn put(root: &Path, rel: &str, body: impl AsRef<[u8]>, secs: i64) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(&p, body).unwrap();
    filetime::set_file_mtime(&p, filetime::FileTime::from_unix_time(T0 + secs, 0)).unwrap();
}

/// What an encrypted file looks like: noise.
fn noise(seed: u64) -> Vec<u8> {
    let mut x = 0x9E37_79B9_7F4A_7C15 ^ (seed + 1).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    (0..8192)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 32) as u8
        })
        .collect()
}

fn prose(i: i64) -> String {
    format!("Meeting notes, part {i}. Nothing unusual here. ").repeat(100)
}

impl Fx {
    fn preview(&self) -> Plan {
        preview(&self.pair, &self.store).unwrap()
    }
    fn unattended(&self) -> RunReport {
        sync_now(&self.pair, &self.store, &mut |_| {}, &AtomicBool::new(false))
    }
    fn reviewed(&self, plan: &Plan) -> RunReport {
        run(&self.pair, plan, &HashSet::new(), &self.store, &mut |_| {}, &AtomicBool::new(false))
    }
}

#[test]
fn a_blocked_run_copies_new_files_and_holds_everything_else() {
    let f = fx(Mode::Echo);
    for i in 0..80 { put(&f.left, &format!("old/{i}.txt"), "x", i); }
    put(&f.left, "edited.txt", "before", 0);
    put(&f.left, "moved.txt", "this one moves", 500);
    assert!(f.unattended().ok());
    fs::remove_dir_all(f.left.join("old")).unwrap();
    put(&f.left, "edited.txt", "after!", 900);
    fs::rename(f.left.join("moved.txt"), f.left.join("elsewhere.txt")).unwrap();
    put(&f.left, "new/a.txt", "new", 0);

    let r = f.unattended();
    assert!(!r.ok() && r.failure.is_none() && r.errors.is_empty(), "{r:?}");
    assert!(r.held.as_deref().unwrap().contains("would delete 80 of the"), "{:?}", r.held);
    assert!(r.summary().starts_with("New files only: 1 copied"), "{}", r.summary());
    assert_eq!((r.counts.copied, r.counts.deleted, r.counts.renamed), (1, 0, 0));
    assert_eq!(fs::read(f.right.join("new/a.txt")).unwrap(), b"new");
    assert_eq!(fs::read(f.right.join("edited.txt")).unwrap(), b"before");
    assert!(f.right.join("old/5.txt").exists() && f.right.join("moved.txt").exists());

    // Everything held back is offered again, and goes through once someone has looked.
    let plan = f.preview();
    let count = |a: Action| plan.ops.iter().filter(|o| o.action == a).count();
    assert_eq!((count(Action::Delete), count(Action::Copy), count(Action::Rename)), (80, 1, 1));
    assert!(f.reviewed(&plan).ok());
    assert!(!f.right.join("old").exists() && f.right.join("elsewhere.txt").exists());
    assert!(f.preview().ops.is_empty());
    assert!(f.store.load_snapshot("test").review.is_none(), "back to normal");
}

#[test]
fn copying_new_files_never_wears_the_delete_limit_down() {
    let f = fx(Mode::Echo);
    for i in 0..200 { put(&f.left, &format!("{i}.txt"), "x", i); }
    assert!(f.unattended().ok());
    for i in 0..60 { fs::remove_file(f.left.join(format!("{i}.txt"))).unwrap(); } // 30%
    for night in 0..5 {
        // After the first night, 60 deletes would be well under 25% of what's there.
        for i in 0..200 { put(&f.left, &format!("night {night}/{i}.txt"), "new", i); }
        let r = f.unattended();
        assert!(r.held.is_some() && r.counts.copied == 200, "night {night}: {}", r.summary());
    }
    assert_eq!((0..60).filter(|i| f.right.join(format!("{i}.txt")).exists()).count(), 60);

    // Putting the files back settles it without a review.
    for i in 0..60 { put(&f.left, &format!("{i}.txt"), "x", i); }
    assert!(f.unattended().ok());
    assert!(f.store.load_snapshot("test").review.is_none());
}

#[test]
fn copying_new_files_never_wears_the_change_limit_down() {
    let f = fx(Mode::Echo);
    for i in 0..50 { put(&f.left, &format!("{i}.txt"), "good", i); }
    assert!(f.unattended().ok());
    for i in 0..25 { put(&f.left, &format!("{i}.txt"), "altered", 100 + i); }
    for night in 0..3 {
        for i in 0..200 { put(&f.left, &format!("night {night}/{i}.txt"), "new", i); }
        assert!(f.unattended().held.is_some(), "night {night}");
    }
    assert_eq!(fs::read(f.right.join("3.txt")).unwrap(), b"good");
}

#[test]
fn suspicious_new_files_are_held_back_every_night() {
    let f = fx(Mode::Echo);
    for i in 0..40 { put(&f.left, &format!("{i}.docx"), prose(i), i); }
    assert!(f.unattended().ok());
    for i in 0..10 {
        fs::remove_file(f.left.join(format!("{i}.docx"))).unwrap();
        put(&f.left, &format!("{i}.docx.locked"), noise(i as u64), 100 + i);
    }
    for night in 0..3 {
        put(&f.left, &format!("holiday {night}.txt"), "new", night);
        let r = f.unattended();
        assert_eq!(r.counts.copied, 1, "night {night}: {}", r.summary());
        assert!(r.held.unwrap().contains(".locked"));
        assert!(f.right.join("3.docx").exists() && !f.right.join("3.docx.locked").exists());
    }
}

#[test]
fn files_encrypted_in_place_are_noticed() {
    let f = fx(Mode::Echo);
    for i in 0..60 { put(&f.left, &format!("{i}.docx"), prose(i), i); }
    let photo = |i: i64, encrypted: bool| {
        let mut b = noise(1000 + i as u64);
        if !encrypted { b[..4].copy_from_slice(b"\xFF\xD8\xFF\xE0"); }
        b
    };
    for i in 0..5 { put(&f.left, &format!("{i}.jpg"), photo(i, false), i); }
    assert!(f.unattended().ok());

    // Far fewer than 40% of the files, same names.
    for i in 0..3 { put(&f.left, &format!("{i}.docx"), noise(i as u64), 100 + i); }
    assert_eq!(f.preview().change_alert, None, "a few could be anything");
    for i in 0..2 { put(&f.left, &format!("{i}.jpg"), photo(i, true), 100 + i); }
    let alert = f.preview().change_alert.unwrap();
    assert!(alert.contains("5 files look encrypted") && alert.contains("0.docx"), "{alert}");
    assert!(!f.unattended().ok());
    assert_eq!(fs::read(f.right.join("1.docx")).unwrap(), prose(1).as_bytes());
}

#[test]
fn encrypted_copies_next_to_the_originals_are_noticed_and_held() {
    let f = fx(Mode::Synchronize);
    for i in 0..60 { put(&f.left, &format!("{i}.docx"), prose(i), i); }
    assert!(f.unattended().ok());
    for i in 0..8 { put(&f.right, &format!("{i}.docx.crypt"), noise(i as u64), 100 + i); }
    put(&f.right, "fine.txt", "new", 0);
    let r = f.unattended();
    assert!(r.held.as_deref().is_some_and(|h| h.contains("8 files look encrypted")), "{r:?}");
    assert!(f.left.join("fine.txt").exists() && !f.left.join("0.docx.crypt").exists());
}

#[test]
fn compressed_files_are_not_taken_for_encrypted_ones() {
    let f = fx(Mode::Echo);
    for i in 0..60 {
        put(&f.left, &format!("{i}.js"), prose(i), i);
        put(&f.left, &format!("{i}.dat"), prose(i), i);
        put(&f.left, &format!("{i}.vault"), noise(i as u64), i);
    }
    assert!(f.unattended().ok());
    for i in 0..20 {
        let mut gz = noise(500 + i as u64);
        gz[..2].copy_from_slice(b"\x1F\x8B");
        put(&f.left, &format!("{i}.js.gz"), &gz, 100 + i);
        put(&f.left, &format!("{i}.js.br"), noise(600 + i as u64), 100 + i);
        put(&f.left, &format!("{i}.dat"), &gz, 100 + i);
        // Encrypted before as well.
        put(&f.left, &format!("{i}.vault"), noise(700 + i as u64), 100 + i);
    }
    assert_eq!(f.preview().change_alert, None);
    assert!(f.unattended().ok());
}

#[test]
fn a_large_delete_says_what_it_contains() {
    let f = fx(Mode::Echo);
    for i in 0..60 { put(&f.left, &format!("Site/dist/{i}.js"), "x", 0); }
    for i in 0..20 { put(&f.left, &format!("Thesis/{i}.txt"), "x", 0); }
    put(&f.left, "Site/index.html", "x", 0);
    assert!(f.unattended().ok());
    fs::remove_dir_all(f.left.join("Site/dist")).unwrap();
    fs::remove_dir_all(f.left.join("Thesis")).unwrap();
    let alert = f.preview().delete_alert.unwrap();
    for part in ["80 of the 81 files", "Deleted from: Site (60), Thesis (20).", "No longer on the left: Thesis.", "60 of them are in build or dependency folders."] {
        assert!(alert.contains(part), "{part:?} missing from {alert:?}");
    }
    let r = f.unattended();
    assert!(r.failure.unwrap().starts_with("Stopped before changing anything"), "nothing new to copy");
}

#[test]
fn a_blocked_run_does_not_make_restore_points() {
    let mut f = fx(Mode::Echo);
    for i in 0..80 { put(&f.left, &format!("{i}.txt"), "x", i); }
    assert!(f.unattended().ok());
    f.pair.options.archive = true;
    f.pair.options.restore_points = true;
    for i in 0..70 { fs::remove_file(f.left.join(format!("{i}.txt"))).unwrap(); }
    put(&f.left, "new.txt", "new", 0);
    assert!(f.unattended().held.is_some());
    assert!(!f.right.join(ARCHIVE_DIR).exists());
}

#[test]
fn a_held_run_in_the_log_is_not_a_success() {
    let e = HistoryEntry::from_summary("2026-12-24T00:00:00Z", "New files only: 12 copied (3.0 KB), 1 folder created. The rest needs your review. This run would delete 80 of the 81 files.");
    assert_eq!((e.ok, e.copied, e.created), (false, 12, 1));
}

#[test]
fn build_folders_are_found_but_not_searched() {
    let tmp = TempDir::new().unwrap();
    for d in ["a/node_modules/x/node_modules", "b/c/Node_Modules", "b/target/debug", "photos/2024"] {
        fs::create_dir_all(tmp.path().join(d)).unwrap();
    }
    fs::write(tmp.path().join("dist"), "a file, not a folder").unwrap();
    let found = find_build_dirs(tmp.path(), Duration::from_secs(5));
    assert_eq!(found, [("node_modules".to_string(), 2), ("target".to_string(), 1)]);
    assert!(in_build_dir("b/target/debug/x.exe") && !in_build_dir("b/target"));
}
