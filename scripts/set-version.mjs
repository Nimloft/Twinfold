// Sets Twinfold's version everywhere it's recorded.
//
//   node scripts/set-version.mjs 0.2.1
//
// The release workflow runs this on its own checkout before building; it doesn't commit
// the result. Git tags (v0.2.1) are the record of what was released.

import { readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

const version = process.argv[2];
if (!/^\d+\.\d+\.\d+$/.test(version || '')) {
  console.error('Usage: node scripts/set-version.mjs <major.minor.patch>');
  process.exit(1);
}
const root = resolve(import.meta.dirname, '..');

const json = (rel, edit) => {
  const path = join(root, rel);
  const data = JSON.parse(readFileSync(path, 'utf8').replace(/^﻿/, ''));
  edit(data);
  writeFileSync(path, JSON.stringify(data, null, 2) + '\n');
};
json('package.json', (j) => { j.version = version; });
json('package-lock.json', (j) => { j.version = version; if (j.packages?.['']) j.packages[''].version = version; });
json('src-tauri/tauri.conf.json', (j) => { j.version = version; });

for (const rel of ['src-tauri/Cargo.toml', 'engine/Cargo.toml', 'cli/Cargo.toml']) {
  const path = join(root, rel);
  const text = readFileSync(path, 'utf8');
  // Only the [package] version: the first `version = "..."` line in the file.
  const next = text.replace(/^version = "[^"]*"/m, `version = "${version}"`);
  if (next === text && !text.includes(`version = "${version}"`)) {
    console.error(`No version line in ${rel}`);
    process.exit(1);
  }
  writeFileSync(path, next);
}
console.log(`Version set to ${version}`);
