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
- **Schedules:** run pairs daily, on chosen days, every few hours or at sign-in, even when Twinfold is closed. It warns you if scheduled runs stop happening.
- **Safe by default:**
  - the first run never deletes anything
  - deleted files go to the Recycle Bin or a dated archive folder
  - a run that would delete an unusually large share of a folder asks first
- **History:** a record of every run, including any scheduled runs that were missed.
- **Updates itself:** signed updates install with one click, or automatically.

<p align="center">
  <img src="docs/screenshots/history-dark.png" alt="Run history for a folder pair: runs per day, data copied and missed scheduled runs" width="820">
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
