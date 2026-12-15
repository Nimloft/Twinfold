# Changelog

All notable changes to Twinfold. Downloads are on the [releases page](https://github.com/minimalhandle/Twinfold/releases).

## [Unreleased]

## [0.3.1] - 2026-12-15

### Fixed
- An automatic update could stop with "Failed to kill Twinfold", leaving a black Twinfold window and the old version installed. The installer now waits for Twinfold to finish closing, Twinfold hides its window before updating, and it never starts two installers at once.

## [0.3.0] - 2026-12-15

### Added
- **Import from SyncToy**: Settings → Import from SyncToy finds the folder pairs saved by Microsoft SyncToy 2.x and recreates them. You check each pair's name and action before importing.
- **Copy files that are in use**, such as an open Outlook data file: Twinfold reads them from a Windows shadow copy of the drive. This needs administrator rights, so Windows asks first, and a run that hits open files offers **Copy files in use as administrator**.
- **Faster copies**: several files are copied at once (4 by default, adjustable per pair), and the progress shows the copy speed and time left.
- **Pause and resume** a sync. A large copy that's stopped part way carries on from where it got to next time, instead of starting again.
- **Backup drives keep working when their letter changes**: a USB drive that comes back as F: instead of E: is recognised by the drive itself, and the pair follows it without losing its sync history. Runs when a drive is plugged in follow it too.
- **Export and import your settings**: save every folder pair and setting to a file, and import it on another PC. Also `twinfold-cli export` and `twinfold-cli import`.
- **Size and date limits**: skip files over or under a size, or only sync files changed in the last so many days. Files outside the limits are left alone on both sides and are never deleted because of a limit.
- **Run a command before or after each sync**, for example to close a program first or run a script afterwards. A failing before-sync command can stop the sync.

### Changed
- Twinfold checks for updates as soon as it starts and whenever you open its window, so a new version is offered right away instead of only every few hours or after Settings → Check now.
- A check that fails, such as when Windows starts Twinfold before the network is ready, is retried within minutes instead of hours later.

## [0.2.2] - 2026-12-15

### Added
- **Restore** tab: browse every archived version of a file and put one back in a click, or save a copy anywhere.
- **Check backup contents**: compare files byte for byte to catch corruption and failing drives, and re-copy damaged ones.
- **Conflicts**: when a file changed on both sides, keep the left copy, the right copy or both, or have Twinfold ask.
- **Overview**: every pair's last successful sync, size, recent runs, content checks and free space on its backup drive.
- Warnings when a pair hasn't synced for days or a backup drive is nearly full.
- Run a pair when its backup drive is plugged in, or in real time as files change.

### Changed
- Release notes are shown inside Twinfold instead of opening GitHub.
- Release notes include the bullet points from each change.

## [0.2.1] - 2026-12-15

### Added
- "What's new" card after Twinfold updates itself.
- **Check for updates** in the tray menu.

### Changed
- Releases are built, signed and published by GitHub Actions from start to finish.
- Release notes list every change since the last release.
- Shorter README with logo and dark mode screenshots.
- CI fails on lint warnings.

### Fixed
- The old copy of Twinfold kept for scheduled tasks is removed once no task uses it.

## [0.2.0] - 2026-12-15

### Added
- Signed automatic updates from GitHub releases. Settings → Updates offers **Ask me** (a notification plus a one-click Update now card), **Update automatically** (installs when Twinfold is in the tray and nothing is syncing, or on Quit) and **Don't check**.
- Overdue schedule warnings: Twinfold works out when each schedule should have run and explains problems with the scheduled task in plain English, with **Repair schedule** and **Run now**. `twinfold-cli list` flags missed runs too.
- **History** tab for each pair: 30-day totals, a chart per run, missed runs and a run list.
- Mass-delete guard: a run that would delete an unusually large share of a folder (by default 25%, at least 50 files) asks first; scheduled and command line runs stop instead (`--allow-mass-delete` overrides).
- Exclude presets for build and dependency folders and temporary files.
- Optional archive of deleted and replaced files in `_Twinfold_Archive`, pruned by age.
- Windows notifications for failed, stopped or overdue scheduled runs.
- Schedule conditions: only on AC power, only with a network connection.

### Fixed
- Scheduled runs no longer stop silently when the folder Twinfold was built in is deleted: schedules run a stable copy instead.

### Security
- Updates are verified against Twinfold's signing key, and an installer announced under a different version than it was signed for is rejected.
- Installing an update waits while any pair is syncing.

## [0.1.0] - 2026-11-14

First version: a modern replacement for Microsoft SyncToy.

### Added
- Sync engine with **Synchronize**, **Echo** and **Contribute** modes, rename detection, include and exclude filters, and per-pair sync history.
- Safety checks: the first run never deletes, empty folders and unreadable folders are left alone, files are re-checked before being overwritten or deleted, copies are atomic, deletes go to the Recycle Bin, and a pair can't run twice at once.
- Desktop app with a preview of every step, per-step selection, progress and reports.
- Tray icon, close to tray, start with Windows, single instance.
- Per-pair schedules through Windows Task Scheduler.
- `twinfold-cli` for scripted runs.

[Unreleased]: https://github.com/minimalhandle/Twinfold/compare/v0.3.1...HEAD
[0.3.1]: https://github.com/minimalhandle/Twinfold/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/minimalhandle/Twinfold/compare/v0.2.2...v0.3.0
[0.2.2]: https://github.com/minimalhandle/Twinfold/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/minimalhandle/Twinfold/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/minimalhandle/Twinfold/releases/tag/v0.2.0
[0.1.0]: https://github.com/minimalhandle/Twinfold/commit/e3fb145
