#!/usr/bin/env node
// Builds the Tauri updater manifest (latest.json) from the signed update artifacts of a release.
// Usage: node scripts/make-latest-json.mjs --dir <assets> --repo <owner/name> --tag <vX.Y.Z> [--version <X.Y.Z>] [--notes-file <file>] [--out latest.json]
// Every platform needs its update file plus the matching ".sig"; a missing one is an error.
import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const ARTIFACTS = [
  { platforms: ['windows-x86_64'], pattern: /_x64-setup\.exe$/ },
  { platforms: ['darwin-aarch64', 'darwin-x86_64'], pattern: /\.app\.tar\.gz$/ },
  { platforms: ['linux-x86_64'], pattern: /_amd64\.AppImage$/ },
];

// `version` is the app version announced to the updater (default: the tag without its "v"); pre-release tags
// such as v0.3.2-beta.1 may announce 0.3.2.
export function buildLatest({ names, readSig, repo, tag, version = tag.replace(/^v/, ''), notes = '', date = new Date() }) {
  if (!tag.startsWith('v')) throw new Error(`invalid tag: ${tag}`);
  if (!/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(version)) throw new Error(`invalid tag: ${tag}`);
  const platforms = {};
  for (const { platforms: keys, pattern } of ARTIFACTS) {
    const matches = names.filter(n => pattern.test(n));
    if (matches.length !== 1) throw new Error(`expected exactly one asset matching ${pattern}, found ${matches.length}`);
    const [name] = matches;
    if (!names.includes(`${name}.sig`)) throw new Error(`missing signature ${name}.sig`);
    const signature = readSig(`${name}.sig`).trim();
    if (!signature) throw new Error(`empty signature ${name}.sig`);
    const url = `https://github.com/${repo}/releases/download/${encodeURIComponent(tag)}/${encodeURIComponent(name)}`;
    for (const key of keys) platforms[key] = { signature, url };
  }
  return { version, notes, pub_date: date.toISOString(), platforms };
}

function arg(name) {
  const i = process.argv.indexOf(`--${name}`);
  return i > 0 ? process.argv[i + 1] : undefined;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const dir = arg('dir');
  const repo = arg('repo');
  const tag = arg('tag');
  if (!dir || !repo || !tag) throw new Error('--dir, --repo and --tag are required');
  const notesFile = arg('notes-file');
  const latest = buildLatest({
    names: readdirSync(dir),
    readSig: n => readFileSync(join(dir, n), 'utf8'),
    repo,
    tag,
    version: arg('version'),
    notes: notesFile ? readFileSync(notesFile, 'utf8') : '',
  });
  writeFileSync(arg('out') || 'latest.json', `${JSON.stringify(latest, null, 2)}\n`);
}
