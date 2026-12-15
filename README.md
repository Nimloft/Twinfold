<p align="center">
  <img src="src/logo.svg" alt="Twinfold logo" width="96" height="96">
</p>

<h1 align="center">Twinfold</h1>

<p align="center">
  Keep pairs of folders in sync on Windows. A modern replacement for Microsoft SyncToy.<br>
  <a href="https://github.com/minimalhandle/Twinfold/releases/latest"><b>Download for Windows</b></a>
</p>

<p align="center">
  <img src="docs/screenshots/preview-dark.png" alt="Twinfold previewing a sync: every copy, rename and delete listed before anything runs" width="820">
</p>

## What it does

- **Folder pairs:** pick two folders, such as your Pictures folder and a backup drive, and choose how changes flow.
- **Preview first:** see every copy, rename and delete before anything happens, and untick what you don't want.
- **Runs by itself:** on a schedule (even when Twinfold is closed), when the backup drive is plugged in, or in real time as files change.
- **Safe by default:**
  - the first run never deletes anything
  - deleted files go to the Recycle Bin or a dated archive folder
  - a run that would delete an unusually large share of a folder asks first
- **Restore:** browse old versions of any file and put one back in a click.
- **Check your backup:** compare file contents byte for byte to catch corruption and failing drives.
- **Conflicts:** when a file changed on both sides, choose which copy to keep, or keep both.
- **Overview:** every pair at a glance, with warnings for missed runs, stale backups and full drives.
- **Fast:** copies several files at once, shows speed and time left, can be paused, and finishes an interrupted large copy where it stopped.
- **Copies files in use:** open files, such as an Outlook data file, can be copied from a shadow copy of the drive.
- **Follows your backup drive** when it comes back under a different drive letter.
- **Switching from SyncToy:** import your SyncToy folder pairs in a few clicks, and move all your settings to another PC with export and import.
- **More control:** size and date limits, and commands to run before or after each sync.
- **Updates itself:** signed updates install with one click, or automatically.

<p align="center">
  <img src="docs/screenshots/overview-dark.png" alt="The Overview: each folder pair's last successful sync, size, recent runs, content checks and free space on its backup drive" width="820">
</p>

## The three modes

| | Synchronize | Echo | Contribute |
|---|---|---|---|
| New or changed on the left | copied → | copied → | copied → |
| New or changed on the right | copied ← | left alone | left alone |
| Renamed on the left | renamed → | renamed → | renamed → |
| Deleted on the left | deleted → | deleted → | never deleted |
| Changed on both sides | newer wins | left wins | left wins |

## Install

Download `Twinfold_x.y.z_x64-setup.exe` from the [latest release](https://github.com/minimalhandle/Twinfold/releases/latest) and run it. After that, Twinfold keeps itself up to date (Settings → Updates).

## Command line

```
twinfold-cli list                  show pairs, and any with missed scheduled runs
twinfold-cli preview "Photos"      show what a run would do
twinfold-cli run "Photos"          sync one pair (or --all)
twinfold-cli export settings.json  save every pair and setting to a file
twinfold-cli import settings.json  add the pairs from such a file
```

## Development

Needs Rust (MSVC toolchain) and Node.

```
npm install
npm run dev               run the app
npm test                  engine tests
node scripts/serve.mjs    UI only, in a browser, with a mock backend
```

GitHub Actions tests every push. Running the **Release** workflow (`gh workflow run release.yml -f bump=patch`) builds, signs and publishes a new version, and installed copies update from it. Signing needs the `TAURI_SIGNING_PRIVATE_KEY` repository secret; keep a backup of `%USERPROFILE%\.tauri\twinfold.key`.
