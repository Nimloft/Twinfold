# Twinfold

A modern replacement for Microsoft SyncToy 2.1. You set up **folder pairs**, choose how changes flow, check a **preview**, and run. There's a desktop app plus a command-line tool for Task Scheduler.

## The three modes (same meaning as in SyncToy)

| | Synchronize | Echo | Contribute |
|---|---|---|---|
| New / changed on left | copied → | copied → | copied → |
| New / changed on right | copied ← | left alone | left alone |
| Renamed on left | renamed → | renamed → | renamed → |
| Deleted on left | deleted → | deleted → | **never deletes** |
| Changed on both sides | newer copy wins | left wins | left wins |

## Safety

- **The first run of a pair never deletes anything.** Twinfold has to see both folders together once before it can tell "deleted here" from "new there".
- **History lives in `%APPDATA%\Twinfold\state`**, not inside your folders. Changing a pair's folders clears its history.
- **If a folder is suddenly empty** but had files last time (unplugged drive, remapped share), the run stops instead of deleting everything on the other side.
- **Folders that can't be read are left alone.** "Couldn't read" is never treated as "deleted".
- **Every overwrite and delete re-checks the target first.** If the file changed after the preview, that step is skipped.
- **Copies are written to a temporary file and then renamed into place**, so an interrupted copy can't leave a half-written file.
- **Deleting a file on one side while editing it on the other keeps the edit.**
- **Deleted files go to the Recycle Bin** (default; you can turn it off per pair).
- **Or keep old versions in an archive:** with "Keep old versions" on, deleted and replaced files move into `_Twinfold_Archive\<date time>\` at the top of the folder being changed. This works on USB and network drives, where the Recycle Bin doesn't. Archives older than a set number of days (default 30) are removed after each run. The archive folder itself is never synced.
- **Large deletes need a yes.** If a run would delete more than a pair's limit (default 25% of a folder's files, and at least 50 files), the preview warns you and Run asks first. Scheduled and command-line runs stop instead and report why.
- **Symlinks and junctions are skipped.**

## Filters

- **Exclude presets** in each pair's options: *Build & dependency folders* (`node_modules`, `target`, `dist`, `obj`, `__pycache__`, `.venv` and similar) and *Temporary & system files*.
- **The preview suggests it:** when 100 or more steps are inside build or dependency folders, a banner offers to exclude them and preview again.
- Excluding something never deletes copies already on the other side; they're just left alone.

## Run history

Each pair has a **History** tab. It shows run counts for the last 30 days, a bar per run (data copied; red for problems), missed scheduled runs, and a list of every run with what started it (app, schedule or command line). History is kept in `%APPDATA%\Twinfold\history`, and runs from before it existed are recovered from the log.

## Schedules, tray and startup

- **Schedules** (in each pair's Edit dialog): every day, on chosen days, every few hours, or when you sign in to Windows.
  - Each schedule is a Windows Task Scheduler task under `\Twinfold\` that runs `Twinfold.exe --run <pair-id>` with no window, so it works even when Twinfold is closed.
  - Missed runs happen as soon as the PC is back on, and "Wake the PC" can wake it from sleep.
  - **Conditions:** "Only when plugged in" and "Only when connected to a network". Windows Task Scheduler has no "unmetered network" condition, so Twinfold can't offer one.
  - If `Twinfold.exe` moves, the tasks are re-pointed the next time the app starts.
  - **Running from a build folder** (`target\release`): the tasks run a copy at `%LOCALAPPDATA%\Twinfold\scheduled\Twinfold.exe`, so `cargo clean` or a failed rebuild can't break them. An installed Twinfold runs itself.
- **Overdue warnings:** Twinfold works out when each schedule should have run and compares that with the runs it recorded. It also reads the task back from Task Scheduler. If runs were missed, or the task is missing, turned off, points at a missing program or reported an error, the pair gets a red banner explaining why, with **Repair schedule** and **Run now** buttons. The sidebar and tray tooltip show it too.
  - While Twinfold is open or in the notification area, it checks every 15 minutes.
  - If Twinfold is closed and Windows can't start it, nothing can report the problem until you open Twinfold or run `twinfold-cli list`. Use "Start with Windows" to keep the checks running.
- **Notifications** (Settings): a Windows notification when a scheduled run fails, stops before a large delete, or is overdue. Optionally also after every successful scheduled run.
- **Settings → Close to the notification area** keeps Twinfold running next to the clock when you close the window. The tray icon menu has **Open Twinfold**, **Run all active pairs** and **Quit Twinfold**.
- **Settings → Start with Windows** starts Twinfold hidden in the notification area (`--tray`) when you sign in.
- **Twinfold.exe switches:**
  - `--tray` starts hidden in the notification area.
  - `--run <id>` syncs one pair with no window and exits.
  - `--run-all` syncs every active pair with no window and exits.
- **Only one copy runs at a time.** Launching it again brings the open window forward, and a pair that's already syncing (for example a scheduled run) can't be started twice.

## Updates

**Settings → Updates** has three choices:

- **Ask me** (default): Twinfold checks GitHub every few hours. When a new version is out, a card in the sidebar (and a notification) offers **Update now**.
- **Update automatically:** Twinfold also downloads new versions in the background. It installs them when the window is closed to the notification area and nothing is syncing, or when you quit from the tray.
- **Don't check:** Twinfold only checks when you press **Check now**.

Safeguards:

- An update never interrupts a sync, including a scheduled run in another process.
- Every update is signed. Twinfold refuses a download that isn't signed with the project's key, or that claims a different version than it was signed for.
- Updating restarts Twinfold and keeps your folder pairs, schedules and history.
- A copy running from a build folder checks for updates but never installs them.

## Releasing

GitHub Actions does all of it. Push your changes to `main`, then start the **Release** workflow, either from the Actions tab (Release → Run workflow) or with:

```
gh workflow run release.yml -f bump=patch     # or minor / major, or -f version=1.0.0
```

`.github/workflows/release.yml` then:

1. works out the next version from the newest `v*` tag
2. runs the tests
3. builds and signs the installer
4. writes release notes from the commits since the last release
5. tags the commit and **publishes** the release with the installer, its `.sig` and `latest.json`
6. checks that the updater's `latest.json` now announces the new version

Installed copies pick the update up on their next check (Settings → Updates).

- **Version numbers:** the workflow sets the version only in its own checkout and never commits. Git tags record what was released; the version in the files is just the starting point.
- **Other ways to start it:** pushing a tag such as `v0.2.1` releases that commit as that version. `-f dry_run=true` does everything except publishing and keeps the files as a workflow artifact.
- **CI:** `.github/workflows/ci.yml` tests every push to `main` and every pull request.
- **One-time setup:** the repository secret `TAURI_SIGNING_PRIVATE_KEY` holds the contents of the private key. Set it with `Get-Content "$env:USERPROFILE\.tauri\twinfold.key" -Raw | gh secret set TAURI_SIGNING_PRIVATE_KEY --repo minimalhandle/Twinfold`.
- **Building locally:** `npm run package` builds the same files on your PC, in `target\release\bundle\nsis`.

The updater's public key is in `tauri.conf.json`. **Back up the private key** (`%USERPROFILE%\.tauri\twinfold.key`). If it's lost, installed copies can't verify new releases, and everyone has to reinstall by hand.

## Command line

```
twinfold-cli list
twinfold-cli preview "Photos backup"
twinfold-cli run "Photos backup"
twinfold-cli run --all
twinfold-cli run "Photos backup" --allow-mass-delete
```

Exit code 0 means everything succeeded, and 1 means something failed. `list` also flags overdue scheduled pairs, and exits with 3 when there are any. To schedule runs, point a Task Scheduler action at `twinfold-cli.exe run --all`. Results go to `%APPDATA%\Twinfold\logs\twinfold.log` and show up in the app.

## Development

Needs Rust (MSVC toolchain) and Node.

```
npm install
npm test          # engine tests
npm run dev       # run the app
npm run build     # release exe, no installer → target\release\Twinfold.exe
npm run package   # signed NSIS installer + latest.json (see Releasing)
node scripts/serve.mjs   # UI only, in a browser, with a mock backend
cargo test -p twinfold-app   # registers and removes real test tasks in Task Scheduler
```

Layout: `engine/` (scan, plan, execute, snapshot; no UI), `cli/`, `src-tauri/` (desktop shell), `src/` (HTML/CSS/JS front end).
