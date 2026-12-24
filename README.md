<p align="center">
  <img src="src/logo.svg" alt="Twinfold logo" width="96" height="96">
</p>

<h1 align="center">Twinfold</h1>

<p align="center">
  Keep pairs of folders in sync on Windows. A modern replacement for Microsoft SyncToy.<br>
  <a href="https://github.com/Nimloft/Twinfold/releases/latest"><b>Download for Windows</b></a>
</p>

<p align="center">
  <img src="docs/screenshots/preview-dark.png" alt="Twinfold previewing a sync: every copy, rename and delete listed before anything runs" width="820">
</p>

## What it does

- **Folder pairs:** pick two folders, such as your Pictures folder and a backup drive, and choose how changes flow.
- **Preview first:** see every copy, rename and delete before anything happens, step by step or grouped by folder, and untick what you don't want.
- **Runs by itself:** on a schedule (even when Twinfold is closed), when the backup drive is plugged in, or in real time as files change.
- **Safe by default:**
  - the first run never deletes anything
  - deleted files go to the Recycle Bin or a dated archive folder
  - a run that would delete an unusually large share of a folder asks first, and only copies new files until you've reviewed it
- **Restore:** browse old versions of any file and put one back in a click.
- **Check your backup:** compare file contents byte for byte to catch corruption and failing drives.
- **Conflicts:** when a file changed on both sides, choose which copy to keep, or keep both.
- **Overview:** every pair at a glance, with warnings for failed or missed runs, runs waiting for your review, stale backups and full drives.
- **Fast:** copies several files at once, shows speed and time left, can be paused, and finishes an interrupted large copy where it stopped.
- **Copies files in use:** open files, such as an Outlook data file, can be copied from a shadow copy of the drive.
- **Follows your backup drive** when it comes back under a different drive letter.
- **Switching from SyncToy:** import your SyncToy folder pairs in a few clicks, and move all your settings to another PC with export and import.
- **More control:** size and date limits, an offer to leave out build and dependency folders such as `node_modules`, and commands to run before or after each sync.
- **Updates itself:** signed updates install with one click, or automatically.

<p align="center">
  <img src="docs/screenshots/overview-dark.png" alt="The Overview: each folder pair's last successful sync, size, recent runs, content checks and free space on its backup drive" width="820">
</p>

## Sync controls and recovery

Enter comma-separated **Sync profiles** when editing a pair. The sidebar runs all active pairs in the selected profile. A pair can belong to multiple profiles.

### When a run needs your review

If a scheduled or automatic run would delete an unusually large share of a folder, or the changes look like ransomware, Twinfold copies the new files and holds back the rest. Overview and the tray icon show that the pair needs attention.

Open the pair and choose **Preview**. The warning names the folders that would lose files. Open a folder to look inside, untick anything you want to keep, then run it.

<p align="center">
  <img src="docs/screenshots/review-dark.png" alt="A held run: a large delete warning above the changes grouped by folder, with a deleted folder marked as no longer on the left" width="820">
</p>

Twinfold can also send a Windows notification. If Windows is blocking them, **Settings** says so and links to the page that turns them on.

### Automatic runs

Under **Also run automatically**, set idle time, power and Windows network requirements. Scheduled runs skip an occurrence if a requirement is unmet. Drive and real-time runs check again every minute. Manual runs ignore these requirements.

### Filters and options

Under **Filters and options** you can adjust the following settings.

- **Copying** limits the combined speed of the pair's parallel transfers in MiB/s. Use the same start and end hour for an all-day limit.
- **Keep old versions** can save full restore points. Each point uses space on the destination for a copy of the files included by the pair. In **Restore**, choose a time and side, then select a location outside the pair. Twinfold creates a new folder there. Files excluded by filters and changes made before enabling points aren't recoverable this way.
- **Retention** keeps all recent runs plus the latest archive and restore point in each selected calendar period, including the current one. Setting the overall day limit to zero keeps everything. Ordinary archives contain only replaced or deleted files from that run.
- **Safety** flags five or more known files whose originals are gone and replaced by the same name with an added extension, or at least 20 replacements or renames affecting 40% or more of the previous file count. It also flags five or more files that look encrypted when their earlier versions or originals didn't. Inspect the preview before approving. Until then, automatic runs copy new files but hold back deletes, renames, replacements and suspicious new files. This check can miss threats or flag legitimate bulk edits. Keep a separate offline backup.

**Overview** estimates remaining drive space using the change in free space over up to 30 days, including other programs' writes. It needs samples from at least three different days.

## The three modes

| | Synchronize | Echo | Contribute |
|---|---|---|---|
| New or changed on the left | copied → | copied → | copied → |
| New or changed on the right | copied ← | left alone | left alone |
| Renamed on the left | renamed → | renamed → | renamed → |
| Deleted on the left | deleted → | deleted → | never deleted |
| Changed on both sides | newer wins | left wins | left wins |

## Install

Download `Twinfold_x.y.z_x64-setup.exe` from the [latest release](https://github.com/Nimloft/Twinfold/releases/latest) and run it. After that, Twinfold keeps itself up to date (Settings → Updates).

## Command line

```
twinfold-cli list                  show pairs, and any with missed scheduled runs
twinfold-cli preview "Photos"      show what a run would do
twinfold-cli run "Photos"          sync one pair (or --all)
twinfold-cli export settings.json  save every pair and setting to a file
twinfold-cli import settings.json  add the pairs from such a file
```

## Privacy

Your files and folder pairs stay on your PC and your own drives. The [privacy policy](https://nimloft.com/privacy#more-apps) lists everything Twinfold connects to.

## How it's made

AI tools write most of Nimloft's code. We decide what each app should do and test it by hand on real PCs, which has taken hundreds of hours across our apps so far. If something doesn't work as it should, open an [issue](https://github.com/Nimloft/Twinfold/issues).

## Development

Needs Rust (MSVC toolchain) and Node.

```
npm install
npm run dev               run the app
npm test                  engine and front-end tests
node scripts/serve.mjs    UI only, in a browser, with a mock backend
```

GitHub Actions tests every push. Running the **Release** workflow (`gh workflow run release.yml -f bump=patch`) builds, signs and publishes a new version, and installed copies update from it. Signing needs the `TAURI_SIGNING_PRIVATE_KEY` repository secret; keep a backup of `%USERPROFILE%\.tauri\twinfold.key`.
