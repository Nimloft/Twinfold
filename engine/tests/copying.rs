//! Size and date limits, copying several files at once, finishing interrupted copies,
//! files in use, before/after commands, and exporting and importing settings.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use tempfile::TempDir;
use twinfold_engine::*;

struct Fx {
    tmp: TempDir,
    left: PathBuf,
    right: PathBuf,
    store: Store,
    pair: FolderPair,
}

const T0: i64 = 1_735_689_600;

fn fx(mode: Mode) -> Fx {
    let tmp = TempDir::new().unwrap();
    let left = tmp.path().join("L");
    let right = tmp.path().join("R");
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
    Fx { tmp, left, right, store, pair }
}

fn put_bytes(root: &Path, rel: &str, body: &[u8], secs: i64) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(&p, body).unwrap();
    filetime::set_file_mtime(&p, filetime::FileTime::from_unix_time(T0 + secs, 0)).unwrap();
}

fn put(root: &Path, rel: &str, body: &str, secs: i64) {
    put_bytes(root, rel, body.as_bytes(), secs);
}

fn read(root: &Path, rel: &str) -> Option<String> {
    fs::read_to_string(root.join(rel)).ok()
}

impl Fx {
    fn sync(&self) -> RunReport {
        let r = sync_now(&self.pair, &self.store, &mut |_| {}, &AtomicBool::new(false));
        assert!(r.errors.is_empty() && r.failure.is_none(), "{:?} {:?}", r.errors, r.failure);
        r
    }
}

#[test]
fn size_limits_leave_big_files_alone() {
    let mut f = fx(Mode::Echo);
    f.pair.options.max_size = 50;
    put(&f.left, "small.txt", "small", 0);
    put(&f.left, "big.txt", &"x".repeat(100), 0);
    let plan = preview(&f.pair, &f.store).unwrap();
    assert_eq!(plan.held, 1);
    assert!(plan.notes.iter().any(|n| n.contains("1 file is left alone")), "{:?}", plan.notes);
    f.sync();
    assert_eq!(read(&f.right, "small.txt").as_deref(), Some("small"));
    assert!(read(&f.right, "big.txt").is_none(), "over the size limit");

    f.pair.options.max_size = 0;
    f.pair.options.min_size = 10;
    put(&f.left, "small.txt", "still small", 10);
    let plan = preview(&f.pair, &f.store).unwrap();
    assert!(plan.ops.iter().any(|o| o.rel == "big.txt"), "no size limit now");
    assert!(!plan.ops.iter().any(|o| o.rel == "small.txt"), "under the minimum");
}

/// A file that drops out of "changed in the last N days" must not look deleted: Echo
/// would otherwise delete the backup copy.
#[test]
fn date_limits_never_turn_into_deletes() {
    let mut f = fx(Mode::Echo);
    put(&f.left, "old.txt", "from 2025", 0);
    f.sync();
    assert!(read(&f.right, "old.txt").is_some());

    f.pair.options.max_age_days = 30;
    put(&f.left, "new.txt", "today", 0);
    filetime::set_file_mtime(f.left.join("new.txt"), filetime::FileTime::now()).unwrap();
    let plan = preview(&f.pair, &f.store).unwrap();
    assert!(plan.ops.iter().all(|o| o.action != Action::Delete), "{:#?}", plan.ops);
    assert!(plan.ops.iter().any(|o| o.rel == "new.txt"));
    f.sync();
    assert!(read(&f.right, "old.txt").is_some(), "kept although it's older than the limit");

    // Even deleting it on the left: the right copy is outside the limit, so it's left alone.
    fs::remove_file(f.left.join("old.txt")).unwrap();
    f.sync();
    assert!(read(&f.right, "old.txt").is_some());

    // Without the limit, the delete goes through as usual.
    f.pair.options.max_age_days = 0;
    f.sync();
    assert!(read(&f.right, "old.txt").is_none());
}

#[test]
fn copies_many_files_several_at_a_time() {
    let mut f = fx(Mode::Synchronize);
    f.pair.options.parallel_copies = 8;
    for i in 0..300 {
        put(&f.left, &format!("dir{}/f{i}.txt", i % 7), &"y".repeat(i), i as i64);
    }
    put(&f.right, "from-right.txt", "r", 0);
    let mut seen = 0;
    let mut last = None;
    let r = sync_now(
        &f.pair,
        &f.store,
        &mut |p| {
            seen += 1;
            last = Some((p.done, p.total, p.bytes_done, p.bytes_total));
        },
        &AtomicBool::new(false),
    );
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(r.counts.copied, 301);
    assert_eq!(r.bytes, (0..300u64).sum::<u64>() + 1);
    let (done, total, bytes, bytes_total) = last.unwrap();
    assert_eq!(done, total);
    assert_eq!(bytes, bytes_total);
    assert!(seen >= 2);
    for i in 0..300 {
        assert_eq!(read(&f.right, &format!("dir{}/f{i}.txt", i % 7)).unwrap().len(), i);
    }
    assert_eq!(read(&f.left, "from-right.txt").as_deref(), Some("r"));
    assert!(preview(&f.pair, &f.store).unwrap().ops.is_empty());
}

fn big(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 31 % 251) as u8).collect()
}

#[test]
fn an_interrupted_big_copy_carries_on_where_it_stopped() {
    let f = fx(Mode::Echo);
    let body = big(RESUME_MIN as usize * 2);
    put_bytes(&f.left, "video.mp4", &body, 0);
    // What a stopped copy leaves: the first part, stamped with the source's time. Its
    // first byte is changed so we can tell it was kept rather than copied again.
    let mut partial = body[..RESUME_MIN as usize + 1000].to_vec();
    partial[0] ^= 0xFF;
    put_bytes(&f.right, "video.mp4.twinfold-tmp", &partial, 0);
    let r = f.sync();
    assert_eq!(r.counts.copied, 1);
    let got = fs::read(f.right.join("video.mp4")).unwrap();
    assert_eq!(got.len(), body.len());
    assert_eq!(got[0], body[0] ^ 0xFF, "the kept part wasn't copied again");
    assert_eq!(got[1..], body[1..]);
    assert!(!f.right.join("video.mp4.twinfold-tmp").exists());
}

#[test]
fn a_partial_copy_of_another_version_is_started_again() {
    let f = fx(Mode::Echo);
    let body = big(RESUME_MIN as usize * 2);
    put_bytes(&f.left, "video.mp4", &body, 0);
    let mut partial = body[..RESUME_MIN as usize + 1000].to_vec();
    partial[0] ^= 0xFF;
    // Left by a copy of an older version: different time.
    put_bytes(&f.right, "video.mp4.twinfold-tmp", &partial, -500);
    f.sync();
    assert_eq!(fs::read(f.right.join("video.mp4")).unwrap(), body);
}

#[cfg(windows)]
#[test]
fn files_in_use_are_reported_as_in_use() {
    use std::os::windows::fs::OpenOptionsExt;
    let mut f = fx(Mode::Echo);
    put(&f.left, "open.pst", "mail", 0);
    put(&f.left, "free.txt", "free", 0);
    // Like Outlook: open, sharing nothing.
    let held = fs::OpenOptions::new().read(true).write(true).share_mode(0).open(f.left.join("open.pst")).unwrap();
    let r = sync_now(&f.pair, &f.store, &mut |_| {}, &AtomicBool::new(false));
    assert_eq!(r.counts.copied, 1, "the other file still copies");
    assert_eq!(r.errors.len(), 1, "{:?}", r.errors);
    assert!(r.errors[0].in_use);
    assert!(r.errors[0].message.contains("Copy files that are in use"), "{}", r.errors[0].message);

    // With the option on: copied from a shadow copy when Twinfold runs as administrator,
    // otherwise a clear reason why not.
    f.pair.options.copy_in_use = true;
    let r = sync_now(&f.pair, &f.store, &mut |_| {}, &AtomicBool::new(false));
    if r.errors.is_empty() {
        assert_eq!(read(&f.right, "open.pst").as_deref(), Some("mail"));
    } else {
        assert!(r.errors[0].in_use);
        assert!(r.errors[0].message.contains("shadow copy"), "{}", r.errors[0].message);
    }
    drop(held);
    f.sync();
    assert_eq!(read(&f.right, "open.pst").as_deref(), Some("mail"));
}

#[cfg(windows)]
#[test]
fn before_and_after_commands_run_around_the_sync() {
    let mut f = fx(Mode::Echo);
    let after = f.tmp.path().join("after.txt");
    // Runs in the left folder, before the scan, so its file is synced too.
    f.pair.options.before_run = "echo made by the command> before.txt".into();
    f.pair.options.after_run = format!("echo %TWINFOLD_RESULT% %TWINFOLD_PAIR%> \"{}\"", after.display());
    f.sync();
    assert_eq!(read(&f.right, "before.txt").map(|s| s.trim().to_string()).as_deref(), Some("made by the command"));
    assert_eq!(fs::read_to_string(&after).unwrap().trim(), "ok Test");

    f.pair.options.before_run = "echo drive not ready 1>&2 & exit 3".into();
    put(&f.left, "x.txt", "x", 0);
    let r = sync_now(&f.pair, &f.store, &mut |_| {}, &AtomicBool::new(false));
    let failure = r.failure.expect("stopped");
    assert!(failure.contains("exit code 3") && failure.contains("drive not ready"), "{failure}");
    assert!(read(&f.right, "x.txt").is_none(), "didn't sync");
    assert_eq!(fs::read_to_string(&after).unwrap().trim(), "failed Test", "the after command still runs");

    f.pair.options.stop_if_before_fails = false;
    let r = sync_now(&f.pair, &f.store, &mut |_| {}, &AtomicBool::new(false));
    assert!(r.failure.is_none());
    assert!(r.warnings.iter().any(|w| w.contains("synced anyway")), "{:?}", r.warnings);
    assert_eq!(read(&f.right, "x.txt").as_deref(), Some("x"));
}

#[test]
fn settings_export_and_import() {
    let f = fx(Mode::Echo);
    let mut pair = f.pair.clone();
    pair.id = String::new();
    pair.options.exclude = vec!["*.tmp".into()];
    let saved = f.store.upsert_pair(pair).unwrap();
    let mut settings = f.store.load_settings();
    settings.stale_days = 3;
    settings.last_version = "0.2.2".into();
    f.store.save_settings(&settings).unwrap();
    let json = f.store.export_json().unwrap();
    assert!(json.contains("twinfold-settings"));

    let other = Store::at(f.tmp.path().join("other"));
    let s = other.import_json(&json, true).unwrap();
    assert_eq!(s.added.len(), 1);
    assert!(s.settings);
    let got = other.load_pairs().unwrap();
    assert_eq!(got[0].name, "Test");
    assert_eq!(got[0].options.exclude, vec!["*.tmp"]);
    assert_ne!(got[0].id, saved.id, "a new id");
    assert!(got[0].last_run.is_none());
    assert_eq!(other.load_settings().stale_days, 3);
    assert_eq!(other.load_settings().last_version, "", "not taken from the export");

    let again = other.import_json(&json, false).unwrap();
    assert!(again.added.is_empty());
    assert_eq!(again.skipped, vec!["Test"]);
    assert!(other.import_json("{\"pairs\": []}", false).is_err());
    assert!(other.import_json("hello", false).is_err());
}

#[test]
fn imported_pairs_get_unique_names() {
    let f = fx(Mode::Echo);
    let mut a = f.pair.clone();
    a.id = String::new();
    let added = f.store.add_pairs_unchecked(vec![a.clone(), a]).unwrap();
    assert_eq!(added[0].name, "Test");
    assert_eq!(added[1].name, "Test (2)");
    assert_ne!(added[0].id, added[1].id);
}
