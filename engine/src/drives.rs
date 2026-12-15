//! Following a drive whose letter changes: a USB drive that was E: last week can come
//! back as F:. Each side of a pair remembers the drive's volume serial number, and a
//! folder that's missing is looked for on whichever drive now has that serial number.

use crate::model::{DriveId, FolderPair, Side};
use std::path::Path;

/// "E:\Backup\Photos" → ('E', "Backup\Photos"). Only drive-letter paths can move.
fn split(path: &str) -> Option<(char, &str)> {
    let p = path.strip_prefix(r"\\?\").unwrap_or(path);
    let b = p.as_bytes();
    (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':')
        .then(|| ((b[0] as char).to_ascii_uppercase(), p[2..].trim_start_matches(['\\', '/'])))
}

#[cfg(windows)]
fn volume_of(letter: char) -> Option<DriveId> {
    use windows_sys::Win32::Storage::FileSystem::GetVolumeInformationW;
    let root: Vec<u16> = format!("{letter}:\\").encode_utf16().chain([0]).collect();
    let mut label = [0u16; 261];
    let mut serial = 0u32;
    // SAFETY: the buffers are valid for the lengths given; the null pointers are optional outputs.
    let ok = unsafe {
        GetVolumeInformationW(
            root.as_ptr(),
            label.as_mut_ptr(),
            label.len() as u32,
            &mut serial,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
        )
    };
    if ok == 0 || serial == 0 {
        return None;
    }
    let end = label.iter().position(|&c| c == 0).unwrap_or(label.len());
    Some(DriveId { serial, label: String::from_utf16_lossy(&label[..end]) })
}

#[cfg(not(windows))]
fn volume_of(_letter: char) -> Option<DriveId> {
    None
}

#[cfg(windows)]
fn letters() -> Vec<char> {
    // SAFETY: no arguments; returns a bit mask of drive letters in use.
    let mask = unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() };
    (0..26).filter(|i| mask & (1 << i) != 0).map(|i| (b'A' + i as u8) as char).collect()
}

#[cfg(not(windows))]
fn letters() -> Vec<char> {
    vec![]
}

/// The drive a folder is on, if it's a local drive with a letter.
pub fn drive_of(path: &str) -> Option<DriveId> {
    let (letter, _) = split(path)?;
    volume_of(letter)
}

/// Where a missing folder is now: the same path on the drive that has its old drive's
/// serial number, if that's somewhere else and the folder is there.
pub fn find_moved(path: &str, drive: &DriveId) -> Option<String> {
    if Path::new(path).is_dir() {
        return None;
    }
    let (old, rest) = split(path)?;
    letters().into_iter().filter(|l| *l != old).find_map(|l| {
        let candidate = if rest.is_empty() { format!("{l}:\\") } else { format!("{l}:\\{rest}") };
        (volume_of(l).is_some_and(|v| v.serial == drive.serial) && Path::new(&candidate).is_dir()).then_some(candidate)
    })
}

/// The pair with any folder whose drive changed letter pointed at its new letter, plus
/// a line saying what moved. None if nothing moved.
pub fn relocated(pair: &FolderPair) -> Option<(FolderPair, Vec<String>)> {
    let mut next = pair.clone();
    let mut notes = vec![];
    for side in [Side::Left, Side::Right] {
        let (path, drive) = match side {
            Side::Left => (&pair.left, &pair.drives.left),
            Side::Right => (&pair.right, &pair.drives.right),
        };
        let Some(drive) = drive else { continue };
        let Some(moved) = find_moved(path, drive) else { continue };
        let name = if drive.label.is_empty() { "The drive".to_string() } else { format!("The drive \"{}\"", drive.label) };
        notes.push(format!(
            "{name} is now {}: instead of {}:, so the {side} folder is now {moved}.",
            split(&moved).map(|(l, _)| l).unwrap_or('?'),
            split(path).map(|(l, _)| l).unwrap_or('?'),
        ));
        match side {
            Side::Left => next.left = moved,
            Side::Right => next.right = moved,
        }
    }
    (!notes.is_empty()).then_some((next, notes))
}

/// The pair's current folders, following drives that changed letter. For checking
/// whether a pair's folders are available.
pub fn current_paths(pair: &FolderPair) -> (String, String) {
    match relocated(pair) {
        Some((p, _)) => (p.left, p.right),
        None => (pair.left.clone(), pair.right.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_drive_letter_paths() {
        assert_eq!(split(r"e:\Backup\Photos"), Some(('E', r"Backup\Photos")));
        assert_eq!(split(r"F:\"), Some(('F', "")));
        assert_eq!(split(r"\\nas\share"), None);
    }

    #[cfg(windows)]
    #[test]
    fn the_system_drive_has_a_serial_number() {
        let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        let id = drive_of(&format!("{sys}\\Windows")).expect("system drive readable");
        assert_ne!(id.serial, 0);
        // A folder that exists never "moves".
        assert_eq!(find_moved(&format!("{sys}\\Windows"), &id), None);
    }
}
