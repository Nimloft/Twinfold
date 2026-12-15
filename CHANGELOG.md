# Changelog

All notable changes to Twinfold. Downloads are on the [releases page](https://github.com/minimalhandle/Twinfold/releases).

## [Unreleased]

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

[Unreleased]: https://github.com/minimalhandle/Twinfold/compare/v1.0.1...HEAD
[1.0.1]: https://github.com/minimalhandle/Twinfold/compare/v1.0.0...v1.0.1
[1.0.0]: https://github.com/minimalhandle/Twinfold/releases/tag/v1.0.0
