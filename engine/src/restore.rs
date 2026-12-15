//! Old versions kept in `_Twinfold_Archive`: listing them and putting one back.
//!
//! Layout: `<side root>\_Twinfold_Archive\<YYYY-MM-DD HHMMSS>\<path from the root>`, one
//! dated folder per run that replaced or deleted something on that side.

use crate::exec::ARCHIVE_STAMP;
use crate::model::{FolderPair, Side, ARCHIVE_DIR};
use crate::scan::{abs, stamp_of, TMP_SUFFIX};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

/// Listing stops here, so a huge archive can't stall the window.
pub const ARCHIVE_LIST_LIMIT: usize = 50_000;

/// One archived version of a file.
#[derive(Debug, Clone, Serialize)]
pub struct ArchivedFile {
    /// The side whose archive holds it (where it was deleted or replaced).
    pub side: Side,
    /// The archive folder's name, which is when the run put it there.
    pub version: String,
    /// The same moment as `version`, as "2026-12-15T14:05:00".
    pub archived_at: String,
    /// Its path from the side's root, with `/` separators.
    pub rel: String,
    pub size: u64,
    /// Last modified time of the file itself (milliseconds since 1970).
    pub mtime: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ArchiveListing {
    pub files: Vec<ArchivedFile>,
    /// True when there were more than [`ARCHIVE_LIST_LIMIT`] files.
    pub truncated: bool,
}

fn root_of(pair: &FolderPair, side: Side) -> PathBuf {
    PathBuf::from(match side {
        Side::Left => &pair.left,
        Side::Right => &pair.right,
    })
}

fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, fs::Metadata)>, limit: usize) {
    let Ok(items) = fs::read_dir(dir) else { return };
    for item in items.flatten() {
        if out.len() >= limit {
            return;
        }
        let name = item.file_name().to_string_lossy().into_owned();
        let rel = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
        let Ok(md) = item.metadata() else { continue };
        if md.is_dir() {
            walk(&item.path(), &rel, out, limit);
        } else if !name.ends_with(TMP_SUFFIX) {
            out.push((rel, md));
        }
    }
}

/// Every archived version on both sides, newest first.
pub fn archived_files(pair: &FolderPair) -> ArchiveListing {
    let mut files = vec![];
    let mut truncated = false;
    for side in [Side::Left, Side::Right] {
        let base = root_of(pair, side).join(ARCHIVE_DIR);
        let Ok(versions) = fs::read_dir(&base) else { continue };
        for v in versions.flatten() {
            let version = v.file_name().to_string_lossy().into_owned();
            let Ok(at) = chrono::NaiveDateTime::parse_from_str(&version, ARCHIVE_STAMP) else { continue };
            let mut found = vec![];
            let room = ARCHIVE_LIST_LIMIT + 1 - files.len().min(ARCHIVE_LIST_LIMIT);
            walk(&v.path(), "", &mut found, room);
            for (rel, md) in found {
                if files.len() >= ARCHIVE_LIST_LIMIT {
                    truncated = true;
                    break;
                }
                let s = stamp_of(&md);
                files.push(ArchivedFile {
                    side,
                    version: version.clone(),
                    archived_at: at.format("%Y-%m-%dT%H:%M:%S").to_string(),
                    rel,
                    size: s.size,
                    mtime: s.mtime,
                });
            }
        }
    }
    files.sort_by(|a, b| b.archived_at.cmp(&a.archived_at).then_with(|| a.rel.cmp(&b.rel)));
    ArchiveListing { files, truncated }
}

/// Rejects anything that could point outside the archive (`..`, drive letters, roots).
fn safe_rel(rel: &str) -> Result<(), String> {
    let bad = rel.is_empty()
        || rel.contains(':')
        || rel.contains('\\')
        || rel.starts_with('/')
        || rel.split('/').any(|p| p.is_empty() || p == "." || p == "..");
    if bad {
        Err(format!("\"{rel}\" isn't a file in the archive."))
    } else {
        Ok(())
    }
}

/// Copies `src` to `dst` through a temporary file, keeping its modified time.
fn copy_into_place(src: &Path, dst: &Path) -> Result<(), String> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Couldn't create {}: {e}", parent.display()))?;
    }
    let name = dst.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dst.with_file_name(format!("{name}{TMP_SUFFIX}"));
    let result = fs::copy(src, &tmp)
        .map_err(|e| format!("Couldn't copy it: {e}"))
        .and_then(|_| {
            let md = fs::metadata(src).map_err(|e| e.to_string())?;
            let t = filetime::FileTime::from_last_modification_time(&md);
            filetime::set_file_mtime(&tmp, t).map_err(|e| e.to_string())?;
            fs::rename(&tmp, dst).map_err(|e| format!("Couldn't put it in place: {e}"))
        });
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// "Report.docx" → "Report (restored 2026-12-15).docx" (or "… 2" etc. if that's taken).
fn unused_restored_name(path: &Path) -> PathBuf {
    if fs::symlink_metadata(path).is_err() {
        return path.to_path_buf();
    }
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let day = chrono::Local::now().format("%Y-%m-%d");
    (1..)
        .map(|n| {
            let extra = if n == 1 { String::new() } else { format!(" {n}") };
            path.with_file_name(format!("{stem} (restored {day}{extra}){ext}"))
        })
        .find(|p| fs::symlink_metadata(p).is_err())
        .expect("some name is free")
}

/// Where a restored file goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreTo<'a> {
    /// Its own path on one side of the pair (Echo and Contribute restore to the left,
    /// so the next run copies it to the backup again).
    Side(Side),
    /// A folder of your choice, under the file's name.
    Folder(&'a Path),
}

/// Puts the version archived on `side` back.
///
/// Whatever is at the destination now is archived first (or, in a folder you chose, the
/// restored copy gets a new name), so restoring never loses anything. The archived copy
/// itself stays where it is.
pub fn restore_file(pair: &FolderPair, side: Side, version: &str, rel: &str, to: RestoreTo) -> Result<PathBuf, String> {
    safe_rel(rel)?;
    chrono::NaiveDateTime::parse_from_str(version, ARCHIVE_STAMP)
        .map_err(|_| format!("\"{version}\" isn't an archive folder."))?;
    let src = abs(&root_of(pair, side).join(ARCHIVE_DIR).join(version), rel);
    if !src.is_file() {
        return Err(format!("{} is no longer in the archive.", src.display()));
    }
    let to_side = match to {
        RestoreTo::Folder(folder) => {
            let name = rel.rsplit('/').next().unwrap_or(rel);
            let dst = unused_restored_name(&folder.join(name));
            copy_into_place(&src, &dst)?;
            return Ok(dst);
        }
        RestoreTo::Side(s) => s,
    };
    let root = root_of(pair, to_side);
    let dst = abs(&root, rel);
    if let Ok(md) = fs::metadata(&dst) {
        if md.is_dir() {
            return Err(format!("There's a folder at {} now, so the file can't go back there.", dst.display()));
        }
        // Keep what's there now, the same way a run would.
        let stamp = chrono::Local::now().format(ARCHIVE_STAMP).to_string();
        let keep = abs(&root.join(ARCHIVE_DIR).join(&stamp), rel);
        if let Some(parent) = keep.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Couldn't create the archive folder: {e}"))?;
        }
        if fs::symlink_metadata(&keep).is_err() {
            fs::rename(&dst, &keep).map_err(|e| format!("Couldn't archive the current copy first: {e}"))?;
        } else {
            fs::copy(&dst, unused_restored_name(&keep)).map_err(|e| format!("Couldn't archive the current copy first: {e}"))?;
        }
    }
    copy_into_place(&src, &dst)?;
    Ok(dst)
}
