//! Runs Twinfold starts by itself while it's open or in the tray:
//!
//! - **When a drive is connected:** a pair runs when both its folders become available,
//!   e.g. its USB backup drive is plugged in or its network share comes back.
//! - **Real-time:** a pair runs once its folders have been quiet for a while after a change.
//!
//! Both use the same guarded run as scheduled tasks (a large delete stops the run).

use crate::{notify, state};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use twinfold_engine as eng;

const TICK: Duration = Duration::from_secs(2);
/// How often folders are checked for availability.
const CONNECT_EVERY: Duration = Duration::from_secs(10);
/// A busy folder still gets synced at least this often.
const WATCH_MAX_WAIT: Duration = Duration::from_secs(15 * 60);
/// Changes this soon after a run are Twinfold's own writes.
const SETTLE: Duration = Duration::from_secs(5);

struct Watch {
    roots: Vec<PathBuf>,
    _watcher: notify_crate::RecommendedWatcher,
}

#[derive(Default)]
struct Dirty {
    first: Option<Instant>,
    last: Option<Instant>,
}

struct Runner {
    app: AppHandle,
    /// Last known availability of each on-connect pair's folders.
    available: HashMap<String, bool>,
    watches: HashMap<String, Watch>,
    dirty: HashMap<String, Dirty>,
    /// Ignore change events for a pair until then (its own run just wrote files).
    ignore_until: HashMap<String, Instant>,
    /// Pairs waiting to run, with what started them.
    queue: Vec<(String, &'static str)>,
    events_tx: Sender<String>,
    events_rx: Receiver<String>,
    retry: HashMap<String, Instant>,
    last_connect_check: Instant,
}

pub fn start(app: AppHandle) {
    std::thread::spawn(move || {
        let (tx, rx) = channel();
        let mut r = Runner {
            app,
            available: HashMap::new(),
            watches: HashMap::new(),
            dirty: HashMap::new(),
            ignore_until: HashMap::new(),
            queue: vec![],
            events_tx: tx,
            events_rx: rx,
            retry: HashMap::new(),
            last_connect_check: Instant::now() - CONNECT_EVERY,
        };
        loop {
            r.tick();
            std::thread::sleep(TICK);
        }
    });
}

/// Ignores Twinfold's own working files.
fn interesting(path: &Path) -> bool {
    let s = path.to_string_lossy();
    !s.contains(eng::ARCHIVE_DIR) && !s.ends_with(".twinfold-tmp")
}

impl Runner {
    fn tick(&mut self) {
        let store = state(&self.app).store.clone();
        let pairs = store.load_pairs().unwrap_or_default();
        if self.last_connect_check.elapsed() >= CONNECT_EVERY {
            self.last_connect_check = Instant::now();
            self.check_connections(&pairs);
        }
        self.update_watches(&pairs);
        self.collect_events();
        for pair in pairs.iter().filter(|p| p.auto.watch) {
            let Some(d) = self.dirty.get(&pair.id) else { continue };
            let (Some(first), Some(last)) = (d.first, d.last) else { continue };
            let delay = Duration::from_secs(pair.auto.watch_delay_secs.clamp(5, 3600) as u64);
            if last.elapsed() >= delay || first.elapsed() >= WATCH_MAX_WAIT {
                self.dirty.remove(&pair.id);
                self.enqueue(&pair.id, "watch");
            }
        }
        self.run_queue(&store);
    }

    fn enqueue(&mut self, id: &str, trigger: &'static str) {
        if !self.queue.iter().any(|(q, _)| q == id) {
            self.queue.push((id.to_string(), trigger));
        }
    }

    fn check_connections(&mut self, pairs: &[eng::FolderPair]) {
        let wanted: HashSet<&str> = pairs.iter().filter(|p| p.auto.on_connect).map(|p| p.id.as_str()).collect();
        self.available.retain(|id, _| wanted.contains(id.as_str()));
        for pair in pairs.iter().filter(|p| p.auto.on_connect) {
            // Follows a backup drive that came back under another letter.
            let (left, right) = eng::current_paths(pair);
            let now = Path::new(&left).is_dir() && Path::new(&right).is_dir();
            // The first look only records the state: a drive that was already there
            // when Twinfold started wasn't "just connected".
            let before = self.available.insert(pair.id.clone(), now);
            if now && before == Some(false) {
                self.enqueue(&pair.id, "drive");
            }
        }
    }

    fn update_watches(&mut self, pairs: &[eng::FolderPair]) {
        let mut wanted: HashMap<&str, Vec<PathBuf>> = HashMap::new();
        for p in pairs.iter().filter(|p| p.auto.watch) {
            let mut roots = vec![PathBuf::from(&p.left)];
            if p.mode == eng::Mode::Synchronize {
                roots.push(PathBuf::from(&p.right));
            }
            wanted.insert(&p.id, roots);
        }
        self.watches.retain(|id, w| wanted.get(id.as_str()) == Some(&w.roots));
        self.dirty.retain(|id, _| wanted.contains_key(id.as_str()));
        for (id, roots) in wanted {
            if self.watches.contains_key(id) || !roots.iter().all(|r| r.is_dir()) {
                continue;
            }
            let tx = self.events_tx.clone();
            let pair_id = id.to_string();
            let watcher = notify_crate::recommended_watcher(move |res: notify_crate::Result<notify_crate::Event>| {
                if let Ok(ev) = res {
                    if !ev.kind.is_access() && ev.paths.iter().any(|p| interesting(p)) {
                        let _ = tx.send(pair_id.clone());
                    }
                }
            });
            let Ok(mut watcher) = watcher else { continue };
            use notify_crate::Watcher;
            if roots.iter().all(|r| watcher.watch(r, notify_crate::RecursiveMode::Recursive).is_ok()) {
                self.watches.insert(id.to_string(), Watch { roots, _watcher: watcher });
            }
        }
    }

    fn collect_events(&mut self) {
        while let Ok(id) = self.events_rx.try_recv() {
            if self.ignore_until.get(&id).is_some_and(|t| Instant::now() < *t) {
                continue;
            }
            if self.queue.iter().any(|(q, _)| *q == id) {
                continue;
            }
            let d = self.dirty.entry(id).or_default();
            let now = Instant::now();
            d.first.get_or_insert(now);
            d.last = Some(now);
        }
    }

    fn run_queue(&mut self, store: &eng::Store) {
        for _ in 0..self.queue.len() {
            let Some((id, trigger)) = self.queue.first().cloned() else { break };
            let st = state(&self.app);
            // Something else is syncing: try again on a later tick.
            if st.busy.load(Ordering::SeqCst) || store.lock_pair(&id).is_err() {
                return;
            }
            self.queue.remove(0);
            let Ok(pair) = store.find_pair(&id) else { continue };
            let (left, right) = eng::current_paths(&pair);
            if !Path::new(&left).is_dir() || !Path::new(&right).is_dir() {
                continue;
            }
            if (trigger == "drive" && !pair.auto.on_connect) || (trigger == "watch" && !pair.auto.watch) { continue; }
            if self.retry.get(&id).is_some_and(|t| *t > Instant::now()) {
                self.enqueue(&id, trigger);
                continue;
            }
            if let Some(reason) = crate::conditions::blocked(&pair.options) {
                if !self.retry.contains_key(&id) { store.log_line(&format!("{} waiting: {reason}", pair.name)); }
                self.retry.insert(id.clone(), Instant::now() + Duration::from_secs(60));
                self.enqueue(&id, trigger);
                continue;
            }
            self.retry.remove(&id);
            self.run_pair(store, &pair, trigger);
        }
    }

    fn run_pair(&mut self, store: &eng::Store, pair: &eng::FolderPair, trigger: &'static str) {
        let st = state(&self.app);
        if st.busy.swap(true, Ordering::SeqCst) {
            self.queue.insert(0, (pair.id.clone(), trigger));
            return;
        }
        st.cancel.store(false, Ordering::SeqCst);
        let cancel = st.cancel.clone();
        let _ = self.app.emit("auto-run", AutoRunEvent { pair_id: pair.id.clone(), trigger, done: false, summary: None });
        crate::set_tray_tooltip(&self.app, &format!("Twinfold — syncing {}", pair.name));
        let report = eng::sync_now(pair, store, &mut |_| {}, &cancel);
        crate::forecast::sample(store, pair);
        let _ = store.record_run(&report, trigger);
        st.busy.store(false, Ordering::SeqCst);
        crate::set_tray_tooltip(&self.app, &st.tray_base.lock().unwrap().clone());
        self.ignore_until.insert(pair.id.clone(), Instant::now() + SETTLE);
        // Events from the run itself.
        while self.events_rx.try_recv().is_ok() {}
        self.dirty.remove(&pair.id);

        let settings = store.load_settings();
        let summary = report.summary();
        if !report.ok() && settings.notify_problems {
            notify::show(&crate::problem_title(pair, &report), &summary);
        } else if report.ok() && trigger == "drive" {
            notify::show(
                &format!("{} is backed up", pair.name),
                &format!("{summary}. When Windows says it's safe, you can unplug the drive."),
            );
        } else if report.ok() && settings.notify_success {
            notify::show(&format!("{} synced", pair.name), &summary);
        }
        let _ = self.app.emit("auto-run", AutoRunEvent { pair_id: pair.id.clone(), trigger, done: true, summary: Some(summary) });
        let app = self.app.clone();
        std::thread::spawn(move || crate::check_health(&app));
    }
}

#[derive(Clone, serde::Serialize)]
struct AutoRunEvent {
    pair_id: String,
    trigger: &'static str,
    done: bool,
    summary: Option<String>,
}
