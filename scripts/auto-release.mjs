#!/usr/bin/env node
// Makes the next version of Tern from main, so everyone gets it: the GitHub release is what the app's updater, the
// Homebrew cask, the website's Tern.dmg button and scripts/install.sh all download.
// .github/workflows/auto-release.yml runs it when someone starts that workflow by hand, and pushes what it made; the
// tag then starts .github/workflows/release.yml, which builds Tern.app and publishes the release.
//
// It releases only when the app changed since the last version: src/, Cargo.toml, Cargo.lock, assets/, bin/ or
// scripts/bundle.sh. Docs, tests, the website or CI alone would make everyone download the same app again.
// By default the version goes up a minor step when a feat/ branch was merged since the last one (0.4.1 → 0.5.0),
// else a patch step (0.4.1 → 0.4.2); --bump=patch, minor or major picks the step instead.
//
// It sets the version in Cargo.toml, Cargo.lock and the website's description of the app, commits "Release vX.Y.Z"
// and tags it. It pushes nothing.
//
//   node scripts/auto-release.mjs --dry-run    say what the next release would be, change nothing
//   node scripts/auto-release.mjs              make the commit and the tag
//   --bump=auto|patch|minor|major              the version step; auto (the default) as above
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';

const dry = process.argv.includes('--dry-run');
const bump = process.argv.find((a) => a.startsWith('--bump='))?.slice('--bump='.length) || 'auto';
if (!['auto', 'patch', 'minor', 'major'].includes(bump)) {
  console.error(`--bump is auto, patch, minor or major, not ${bump}.`);
  process.exit(2);
}
const repo = process.env.GITHUB_REPOSITORY || 'Nirmitee-tech/tern';
const APP = /^(src\/|assets\/|bin\/|Cargo\.toml$|Cargo\.lock$|scripts\/bundle\.sh$)/;

const git = (...a) => execFileSync('git', a, { encoding: 'utf8' }).trim();
const output = (key, value) => process.env.GITHUB_OUTPUT && fs.appendFileSync(process.env.GITHUB_OUTPUT, `${key}=${value}\n`);
const parse = (v) => v.replace(/^v/, '').split('.').map(Number);
const compare = (a, b) => parse(a).reduce((r, n, i) => r || n - parse(b)[i], 0);

// The last version: the highest vX.Y.Z tag, or Cargo.toml's if a release commit's tag never got pushed.
const tags = git('tag', '--list', 'v*').split('\n').filter((t) => /^v\d+\.\d+\.\d+$/.test(t)).sort(compare);
if (!tags.length) {
  console.error('No version tag such as v1.2.3 here: fetch the tags first (git fetch --tags).');
  process.exit(2);
}
const lastTag = tags[tags.length - 1];
const cargoToml = fs.readFileSync('Cargo.toml', 'utf8');
const inCargo = /^version = "(\d+\.\d+\.\d+)"/m.exec(cargoToml)?.[1];
if (!inCargo) {
  console.error('Cargo.toml has no version = "X.Y.Z" line.');
  process.exit(2);
}
const last = compare(inCargo, lastTag) > 0 ? inCargo : lastTag.slice(1);
if (last !== lastTag.slice(1)) console.log(`Cargo.toml says ${inCargo} but the last tag is ${lastTag}: counting from ${last}.`);

const changed = git('diff', '--name-only', `${lastTag}..HEAD`).split('\n').filter(Boolean);
const app = changed.filter((f) => APP.test(f));
if (!app.length) {
  console.log(`Nothing in the app changed since ${lastTag}${changed.length ? ` (only ${changed.length} other files)` : ''}: no release.`);
  output('version', '');
  process.exit(0);
}

// The pull requests merged since the last version, to tell a feature from a fix by their branch names.
const headers = { accept: 'application/vnd.github+json', 'user-agent': 'tern-auto-release' };
const token = process.env.GITHUB_TOKEN || process.env.GH_TOKEN;
if (token) headers.authorization = `Bearer ${token}`;
const prs = new Map();
let lookedUp = true;
for (const sha of git('log', '--format=%H', `${lastTag}..HEAD`).split('\n').filter(Boolean)) {
  try {
    const res = await fetch(`https://api.github.com/repos/${repo}/commits/${sha}/pulls`, { headers });
    if (!res.ok) throw new Error(`GitHub answered ${res.status}`);
    for (const pr of await res.json()) if (pr.merged_at) prs.set(pr.number, pr.head.ref);
  } catch (e) {
    lookedUp = false;
    console.log(`Couldn't read the pull request of ${sha.slice(0, 7)} (${e.message}); it counts as a fix.`);
  }
}
const feature = [...prs.values()].some((ref) => ref.startsWith('feat/'));
const step = bump === 'auto' ? (feature ? 'minor' : 'patch') : bump;
const [major, minor, patch] = parse(last);
const next = { major: `${major + 1}.0.0`, minor: `${major}.${minor + 1}.0`, patch: `${major}.${minor}.${patch + 1}` }[step];

console.log(`Last version ${lastTag}; the app changed in ${app.length} file(s): ${app.slice(0, 8).join(', ')}${app.length > 8 ? ', …' : ''}`);
console.log(`Pull requests since: ${prs.size ? [...prs].map(([n, ref]) => `#${n} (${ref})`).join(', ') : lookedUp ? 'none found' : 'unknown'}`);
const why = bump !== 'auto' ? `${step}, as asked` : feature ? 'a feature was merged: minor' : 'fixes only: patch';
console.log(`Next version: ${next} (${why})`);
output('version', next);
if (dry) process.exit(0);

// Every edit is made in memory first, so a file that doesn't look as expected stops the release before anything
// is written. Cargo.toml's first version line is the package's own; Cargo.lock keeps the same number for it.
const once = (file, text, pattern, to) => {
  const n = (text.match(new RegExp(pattern.source, pattern.flags + 'g')) ?? []).length;
  if (n !== 1) throw new Error(`${file}: expected one match for ${pattern}, found ${n}`);
  return text.replace(pattern, to);
};
const writes = {
  'Cargo.toml': once('Cargo.toml', cargoToml, /^version = "[^"]+"/m, `version = "${next}"`),
  'Cargo.lock': once('Cargo.lock', fs.readFileSync('Cargo.lock', 'utf8'), /(\[\[package\]\]\nname = "tern"\nversion = ")[^"]+"/, `$1${next}"`),
};
// The website's description of the app for search engines: its version, date and release notes. Optional: a
// release doesn't wait for it.
const site = 'site/index.html';
const appInfo = /("softwareVersion": ")[^"]*(",\s*"dateModified": ")[^"]*(",\s*"releaseNotes": "https:\/\/github\.com\/[^"]+\/releases\/tag\/v)[^"]*"/;
try {
  writes[site] = once(site, fs.readFileSync(site, 'utf8'), appInfo, `$1${next}$2${new Date().toISOString().slice(0, 10)}$3${next}"`);
} catch (e) {
  console.log(`The website's version was left as it is (${e.message}).`);
}
for (const [file, text] of Object.entries(writes)) fs.writeFileSync(file, text);
const files = Object.keys(writes);
git('commit', '-q', '-m', `Release v${next}`, '--', ...files);
git('tag', '-a', `v${next}`, '-m', `Tern ${next}`);
console.log(`Committed "Release v${next}" and tagged v${next}. Push both: git push --atomic origin HEAD:main v${next}`);
