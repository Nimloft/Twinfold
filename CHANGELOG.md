# Changelog

All notable changes to Twinfold. Downloads are on the [releases page](https://github.com/Nimloft/Twinfold/releases).

## [Unreleased]

## [1.0.3] - 2026-12-24

### Added
- The preview groups long lists by folder, with the copies, renames and deletes in each. Open a folder to look inside, or untick it to leave it out. Folders that are no longer on the other side are marked.
- Twinfold notices files that look encrypted when their earlier versions or originals didn't, even if they kept their names.
- A new folder pair offers to exclude build and dependency folders, such as `node_modules`, when it finds any.
- Settings says when Windows is blocking Twinfold's notifications, with a button to open the Windows page that turns them on.

### Changed
- When a large delete or suspicious changes block a scheduled or automatic run, Twinfold still copies new files. Deletes, renames, replacements and suspicious new files wait until you've reviewed the preview.
- The large delete warning names the folders it affects and says how much is in build or dependency folders. It no longer counts steps you've unticked.
- The tray icon's tooltip mentions pairs whose last run failed or was blocked.

### Fixed
- Rebuilt or newly added files such as `name.dll.lib` no longer pause a sync as possible ransomware. An added extension now counts only when the longer name is new and the original file is gone.
- Overview now flags a pair whose last run failed or was blocked, and shows why, instead of saying everything looks fine.

## [1.0.2] - 2026-12-21

### Added
- Twinfold pauses suspicious batches of file replacements, renames or added extensions so you can check for ransomware before syncing.
- Optional restore points save a full copy of the included destination files before a sync. Recover them to a new folder from Restore.
- Keep daily, weekly and monthly archives and restore points beyond the normal retention window.
- Limit the combined speed of parallel copies during selected hours or all day.
- Require idle time, AC power or a named Windows network for automatic runs.
- Overview estimates when a drive will fill up after syncs on three different days.
- Group active pairs into named profiles and run them from the sidebar.

### Changed
- Windows now lists Nimloft as Twinfold's publisher. Updates come from Nimloft's GitHub repository.
- Settings now includes About Twinfold with links to Nimloft and Ko-fi.
- You can read this version's release notes offline in Settings under What's new in this version.

### Fixed
- “No folder pairs yet” now fits on one line in the sidebar.

## [1.0.1] - 2026-12-15

### Fixed
- Twinfold's window could turn black when the web view that draws it crashed, which programs that add overlays to other apps (such as RivaTuner Statistics Server from MSI Afterburner) can cause. Twinfold now reloads the window or rebuilds it.

## [1.0.0] - 2026-12-15

The first stable release of Twinfold, a modern replacement for Microsoft SyncToy. It brings together everything from the earlier test versions.

### Syncing
- Synchronize, Echo and Contribute, with rename detection, include and exclude filters, and size and date limits.
- A preview of every copy, rename and delete before anything happens. Untick any step you don't want.
- Conflicts: when a file changed on both sides, keep the left copy, the right copy or both, or have Twinfold ask.
- Fast copies: several files at once, with the copy speed and time left. Pause and resume, and a large copy that's stopped part way carries on from where it got to.
- Copy files that are in use, such as an open Outlook data file, from a Windows shadow copy of the drive.
- Backup drives keep working when they come back under a different drive letter.
- Run a command before or after each sync.

### Keeping your files safe
- The first run of a pair never deletes anything. Empty or unreadable folders are left alone, files are checked again before being overwritten or deleted, copies are never left half-written, and deleted files go to the Recycle Bin.
- A run that would delete an unusually large share of a folder asks first. Scheduled and command line runs stop instead.
- An optional archive of deleted and replaced files, and a Restore tab to put any archived version back or save a copy anywhere.
- Check a backup's contents byte for byte to catch corruption and failing drives, and copy damaged files again.

### Running on its own
- Schedules through Windows Task Scheduler, with options to run only on mains power or with a network connection. Missed runs are explained in plain English, with Repair schedule and Run now.
- Run a pair when its backup drive is plugged in, or in real time as files change.
- Notifications when a run fails, stops or is overdue, and warnings when a pair hasn't synced for days or a backup drive is nearly full.
- Tray icon, close to tray and start with Windows.

### Seeing what happened
- An overview of every pair: last successful sync, size, recent runs, content checks and free space on the backup drive.
- A History tab for each pair, with 30-day totals, a chart of each run and missed runs.

### Moving in
- Import your folder pairs from SyncToy.
- Export and import every pair and setting, to move to another PC.
- twinfold-cli for scripted runs, previews, export and import.

### Updates
- Signed automatic updates: Ask me, Update automatically or Don't check. Twinfold checks when it starts and when you open its window, and shows what's new after it updates.

[Unreleased]: https://github.com/Nimloft/Twinfold/compare/v1.0.3...HEAD
[1.0.3]: https://github.com/Nimloft/Twinfold/compare/v1.0.2...v1.0.3
[1.0.2]: https://github.com/Nimloft/Twinfold/compare/v1.0.1...v1.0.2
[1.0.1]: https://github.com/Nimloft/Twinfold/compare/v1.0.0...v1.0.1
[1.0.0]: https://github.com/Nimloft/Twinfold/releases/tag/v1.0.0
