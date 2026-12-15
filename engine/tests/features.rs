//! Conflict choices, restoring archived versions and verifying contents.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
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
    Fx { _tmp: tmp, left, right, store, pair }
}

fn put(root: &Path, rel: &str, body: &str, secs: i64) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(&p, body).unwrap();
    filetime::set_file_mtime(&p, filetime::FileTime::from_unix_time(T0 + secs, 0)).unwrap();
}

fn read(root: &Path, rel: &str) -> Option<String> {
    fs::read_to_string(root.join(rel)).ok()
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

impl Fx {
    fn sync(&self) -> RunReport {
        let r = sync_now(&self.pair, &self.store, &mut |_| {}, &AtomicBool::new(false));
        assert!(r.errors.is_empty() && r.failure.is_none(), "{:?} {:?}", r.errors, r.failure);
        r
    }
    fn run_plan(&self, plan: &Plan) -> RunReport {
        let r = run(&self.pair, plan, &HashSet::new(), &self.store, &mut |_| {}, &AtomicBool::new(false));
        assert!(r.errors.is_empty() && r.failure.is_none(), "{:?} {:?}", r.errors, r.failure);
        r
    }
    /// Both sides hold "base" for a.txt, then each side edits it.
    fn conflicted(mode: Mode, ask: bool) -> Fx {
        let mut f = fx(mode);
        if ask {
            f.pair.options.on_conflict = ConflictPolicy::Ask;
        }
        put(&f.left, "a.txt", "base", 0);
        f.sync();
        put(&f.left, "a.txt", "left edit", 100);
        put(&f.right, "a.txt", "right edit!", 200);
        f
    }
}

fn conflict_op(plan: &Plan) -> &Op {
    plan.ops.iter().find(|o| o.conflict.is_some()).expect("a conflict step")
}

#[test]
fn conflicts_carry_both_versions_and_default_to_newer() {
    let f = Fx::conflicted(Mode::Synchronize, false);
    let plan = preview(&f.pair, &f.store).unwrap();
    let op = conflict_op(&plan);
    let c = op.conflict.as_ref().unwrap();
    assert_eq!(c.choice, Choice::Right, "the right copy is newer");
    assert_eq!(op.target, Side::Left);
    assert_eq!(c.left.size, 9);
    assert_eq!(c.right.size, 11);
    f.run_plan(&plan);
    assert_eq!(read(&f.left, "a.txt").as_deref(), Some("right edit!"));
}

#[test]
fn choosing_the_older_copy_overrides_newer_wins() {
    let f = Fx::conflicted(Mode::Synchronize, false);
    let mut plan = preview(&f.pair, &f.store).unwrap();
    let id = conflict_op(&plan).id;
    plan.choose(id, Choice::Left).unwrap();
    f.run_plan(&plan);
    assert_eq!(read(&f.left, "a.txt").as_deref(), Some("left edit"));
    assert_eq!(read(&f.right, "a.txt").as_deref(), Some("left edit"));
}

#[test]
fn keep_both_saves_the_losing_copy_under_a_new_name() {
    let f = Fx::conflicted(Mode::Synchronize, false);
    let mut plan = preview(&f.pair, &f.store).unwrap();
    let id = conflict_op(&plan).id;
    plan.choose(id, Choice::Both).unwrap();
    f.run_plan(&plan);
    assert_eq!(read(&f.left, "a.txt").as_deref(), Some("right edit!"), "the newer copy takes the name");
    let kept: Vec<String> = names(&f.left).into_iter().filter(|n| n.contains("conflict copy")).collect();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(read(&f.left, &kept[0]).as_deref(), Some("left edit"));
    // The next run takes the conflict copy to the other side too.
    f.sync();
    assert_eq!(read(&f.right, &kept[0]).as_deref(), Some("left edit"));
}

#[test]
fn ask_leaves_conflicts_alone_until_someone_chooses() {
    let f = Fx::conflicted(Mode::Synchronize, true);
    let report = f.sync();
    assert_eq!(read(&f.left, "a.txt").as_deref(), Some("left edit"), "unattended runs don't pick a side");
    assert_eq!(read(&f.right, "a.txt").as_deref(), Some("right edit!"));
    assert!(report.skipped.iter().any(|s| s.note.contains("choose which copy")), "{:?}", report.skipped);
    // Still a conflict next time, and choosing resolves it.
    let mut plan = preview(&f.pair, &f.store).unwrap();
    assert_eq!(conflict_op(&plan).conflict.as_ref().unwrap().choice, Choice::Undecided);
    let id = conflict_op(&plan).id;
    plan.choose(id, Choice::Right).unwrap();
    f.run_plan(&plan);
    assert_eq!(read(&f.left, "a.txt").as_deref(), Some("right edit!"));
}

#[test]
fn echo_conflict_can_keep_the_right_copy() {
    let f = Fx::conflicted(Mode::Echo, false);
    let mut plan = preview(&f.pair, &f.store).unwrap();
    assert_eq!(conflict_op(&plan).conflict.as_ref().unwrap().choice, Choice::Left, "Echo: left wins by default");
    let id = conflict_op(&plan).id;
    plan.choose(id, Choice::Right).unwrap();
    assert_eq!(conflict_op(&plan).target, Side::Right, "Echo never writes left");
    f.run_plan(&plan);
    assert_eq!(read(&f.right, "a.txt").as_deref(), Some("right edit!"));
    assert_eq!(read(&f.left, "a.txt").as_deref(), Some("left edit"));
}

#[test]
fn archived_versions_are_listed_and_restored() {
    let mut f = fx(Mode::Echo);
    f.pair.options.archive = true;
    put(&f.left, "docs/a.txt", "v1", 0);
    put(&f.left, "b.txt", "gone", 0);
    f.sync();
    put(&f.left, "docs/a.txt", "v2", 100);
    fs::remove_file(f.left.join("b.txt")).unwrap();
    f.sync();

    let list = archived_files(&f.pair);
    assert!(!list.truncated);
    let rels: Vec<&str> = list.files.iter().map(|a| a.rel.as_str()).collect();
    assert!(rels.contains(&"docs/a.txt") && rels.contains(&"b.txt"), "{rels:?}");
    assert!(list.files.iter().all(|a| a.side == Side::Right));

    // In place: the deleted file comes back.
    let b = list.files.iter().find(|a| a.rel == "b.txt").unwrap();
    restore_file(&f.pair, b.side, &b.version, &b.rel, RestoreTo::Side(Side::Right)).unwrap();
    assert_eq!(read(&f.right, "b.txt").as_deref(), Some("gone"));

    // In place over a newer copy: v1 comes back and v2 is archived, not lost.
    let a = list.files.iter().find(|a| a.rel == "docs/a.txt").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100)); // a new archive folder name
    restore_file(&f.pair, a.side, &a.version, &a.rel, RestoreTo::Side(Side::Right)).unwrap();
    assert_eq!(read(&f.right, "docs/a.txt").as_deref(), Some("v1"));
    let again = archived_files(&f.pair);
    assert!(again.files.iter().any(|x| x.rel == "docs/a.txt" && x.size == 2 && x.version != a.version));

    // To another folder: a copy under the file's name.
    let out = f._tmp.path().join("out");
    fs::create_dir_all(&out).unwrap();
    let to = restore_file(&f.pair, a.side, &a.version, &a.rel, RestoreTo::Folder(&out)).unwrap();
    assert_eq!(to, out.join("a.txt"));
    let to2 = restore_file(&f.pair, a.side, &a.version, &a.rel, RestoreTo::Folder(&out)).unwrap();
    assert_ne!(to2, to, "an existing file isn't overwritten");

    // Nothing outside the archive can be reached.
    assert!(restore_file(&f.pair, a.side, &a.version, "../L/docs/a.txt", RestoreTo::Side(Side::Right)).is_err());
    assert!(restore_file(&f.pair, a.side, "not a date", &a.rel, RestoreTo::Side(Side::Right)).is_err());

    // Echo: back into the left folder, and the next run copies it to the backup again.
    fs::remove_file(f.right.join("b.txt")).unwrap();
    restore_file(&f.pair, b.side, &b.version, &b.rel, RestoreTo::Side(Side::Left)).unwrap();
    assert_eq!(read(&f.left, "b.txt").as_deref(), Some("gone"));
    f.sync();
    assert_eq!(read(&f.right, "b.txt").as_deref(), Some("gone"));
}

#[test]
fn verify_finds_silent_corruption_and_repair_fixes_it() {
    let f = fx(Mode::Echo);
    put(&f.left, "photo.jpg", "AAAAAAAAAA", 0);
    put(&f.left, "ok.txt", "fine", 0);
    f.sync();
    // Same size and date, different bytes: what bit rot looks like.
    put(&f.right, "photo.jpg", "AAAAABAAAA", 0);
    put(&f.left, "new.txt", "not synced yet", 50);

    let r = verify(&f.pair, &mut |_| {}, &AtomicBool::new(false)).unwrap();
    assert_eq!(r.checked, 2);
    assert_eq!(r.different, vec!["photo.jpg".to_string()]);
    assert!(r.unreadable.is_empty());
    assert!(!r.ok());
    f.store.save_verify(&r).unwrap();
    assert_eq!(f.store.load_verify("test").unwrap().different.len(), 1);

    assert!(repair_plan(&f.pair, &r.different, Side::Right).is_err(), "Echo can't copy right to left");
    let plan = repair_plan(&f.pair, &r.different, Side::Left).unwrap();
    assert_eq!(plan.ops.len(), 1);
    f.run_plan(&plan);
    assert_eq!(read(&f.right, "photo.jpg").as_deref(), Some("AAAAAAAAAA"));
    let again = verify(&f.pair, &mut |_| {}, &AtomicBool::new(false)).unwrap();
    assert!(again.different.is_empty());
}

#[test]
fn pair_size_comes_from_the_snapshot() {
    let f = fx(Mode::Echo);
    assert!(f.store.pair_size(&f.pair).is_none(), "never run");
    put(&f.left, "a.txt", "12345", 0);
    put(&f.left, "sub/b.txt", "123", 0);
    f.sync();
    let (l, r) = f.store.pair_size(&f.pair).unwrap();
    assert_eq!((l.files, l.bytes), (2, 8));
    assert_eq!((r.files, r.bytes), (2, 8));
}
