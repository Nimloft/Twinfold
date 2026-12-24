//! Folders that build tools and package managers can make again, so backups usually
//! skip them.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Keep in step with BUILD_DIRS in src/app.js.
pub const BUILD_DIRS: [&str; 14] = [
    "node_modules", "target", "dist", "obj", "__pycache__", ".venv", "venv", ".gradle", ".next", ".nuxt", ".turbo",
    ".parcel-cache", ".pytest_cache", ".mypy_cache",
];

fn build_dir(name: &str) -> Option<&'static str> {
    BUILD_DIRS.into_iter().find(|d| d.eq_ignore_ascii_case(name))
}

/// Whether any folder on the way to `rel` is a build or dependency folder.
pub fn in_build_dir(rel: &str) -> bool {
    rel.rsplit_once('/').is_some_and(|(dirs, _)| dirs.split('/').any(|d| build_dir(d).is_some()))
}

/// Build and dependency folders under `root`, most common name first. Looks from the
/// top down and stops when `budget` runs out, so a huge folder gives a partial answer.
pub fn find_build_dirs(root: &Path, budget: Duration) -> Vec<(String, usize)> {
    let started = Instant::now();
    let mut found: HashMap<&'static str, usize> = HashMap::new();
    let mut queue: VecDeque<PathBuf> = VecDeque::from([root.to_path_buf()]);
    while let Some(dir) = queue.pop_front() {
        let Ok(items) = std::fs::read_dir(&dir) else { continue };
        for item in items.flatten() {
            if started.elapsed() > budget {
                queue.clear();
                break;
            }
            // Links and junctions aren't folders here, so they can't lead in circles.
            if !item.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let name = item.file_name();
            let name = name.to_string_lossy();
            if let Some(d) = build_dir(&name) {
                *found.entry(d).or_default() += 1;
            } else if name != ".git" && name != crate::ARCHIVE_DIR {
                queue.push_back(item.path());
            }
        }
    }
    let mut out: Vec<(String, usize)> = found.into_iter().map(|(n, c)| (n.to_string(), c)).collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}
