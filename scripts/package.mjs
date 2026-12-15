// Builds the signed installer and the update manifest for a GitHub release.
//
//   npm run package                       sign with %USERPROFILE%\.tauri\twinfold.key
//   npm run package -- --notes notes.md   put release notes in latest.json
//
// Output (target\release\bundle\nsis):
//   Twinfold_<version>_x64-setup.exe       the installer (also what the updater downloads)
//   Twinfold_<version>_x64-setup.exe.sig   its signature
//   latest.json                            the manifest Twinfold checks for updates
//
// Upload all three to a release tagged v<version>. The app looks for
// https://github.com/minimalhandle/Twinfold/releases/latest/download/latest.json,
// so the release must be published (not a draft or pre-release) to be picked up.

import { spawnSync } from 'node:child_process';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';

const root = resolve(import.meta.dirname, '..');
const REPO = 'minimalhandle/Twinfold';

const conf = JSON.parse(readFileSync(join(root, 'src-tauri', 'tauri.conf.json'), 'utf8').replace(/^﻿/, ''));
const version = conf.version;

const args = process.argv.slice(2);
const notesArg = args.indexOf('--notes');
const notes = notesArg >= 0 ? readFileSync(resolve(args[notesArg + 1]), 'utf8').trim() : `Twinfold ${version}`;

// The private key never lives in the repo. CI passes it in the environment; locally it's
// read from the file `tauri signer generate` wrote.
const env = { ...process.env };
if (!env.TAURI_SIGNING_PRIVATE_KEY) {
  const keyFile = join(homedir(), '.tauri', 'twinfold.key');
  if (!existsSync(keyFile)) {
    console.error(`No signing key: set TAURI_SIGNING_PRIVATE_KEY or create ${keyFile} (npx tauri signer generate -w "${keyFile}").`);
    process.exit(1);
  }
  env.TAURI_SIGNING_PRIVATE_KEY = readFileSync(keyFile, 'utf8').trim();
}
env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD ??= '';

const build = spawnSync('npx tauri build', { cwd: root, env, stdio: 'inherit', shell: true });
if (build.status !== 0) process.exit(build.status ?? 1);

const dir = join(root, 'target', 'release', 'bundle', 'nsis');
const setup = `Twinfold_${version}_x64-setup.exe`;
const sigFile = join(dir, `${setup}.sig`);
if (!existsSync(sigFile)) {
  console.error(`Missing ${sigFile}: was the build signed?`);
  process.exit(1);
}
const platform = {
  signature: readFileSync(sigFile, 'utf8').trim(),
  url: `https://github.com/${REPO}/releases/download/v${version}/${setup}`,
};
const manifest = {
  version,
  notes,
  pub_date: new Date().toISOString(),
  platforms: { 'windows-x86_64': platform, 'windows-x86_64-nsis': platform },
};
writeFileSync(join(dir, 'latest.json'), JSON.stringify(manifest, null, 2) + '\n');
console.log(`\nRelease files for v${version} in ${dir}:\n  ${setup}\n  ${setup}.sig\n  latest.json`);
