#!/usr/bin/env node
// Commits and pull requests to Tern carry the names of the people who made them, never an AI tool's (AGENTS.md,
// CONTRIBUTING.md): no "Co-authored-by: Claude …", no "Generated with …" line, no 🤖, and no AI tool as the author.
//
//   node scripts/check-commits.mjs                 the commits on your branch (origin/main..HEAD)
//   node scripts/check-commits.mjs main..HEAD      another range
//   node scripts/check-commits.mjs --strip FILE    remove those lines from a commit message (the commit-msg hook)
//
// .githooks/commit-msg strips the lines from every commit once installed (git config core.hooksPath .githooks).
// GitHub Actions checks every pull request (.github/workflows/pr-rules.yml): with PR_NUMBER set it reads the pull
// request's commits from GitHub's API, and with PR_BODY set it checks the description too.
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import { isAi, isAiLine, strip } from './ai-attribution.mjs';

const repo = process.env.GITHUB_REPOSITORY || 'Nirmitee-tech/tern';
const inActions = !!process.env.GITHUB_ACTIONS;
const args = process.argv.slice(2);

if (args[0] === '--strip') {
  const file = args[1];
  const before = fs.readFileSync(file, 'utf8');
  const removed = before.split('\n').filter(isAiLine);
  if (removed.length) {
    fs.writeFileSync(file, strip(before));
    console.error(`Removed AI attribution from the commit message (AGENTS.md):\n${removed.map((l) => `  ${l.trim()}`).join('\n')}`);
  }
  process.exit(0);
}

/** Commits as { sha, author, committer, message }, from the pull request on GitHub or from git here. */
async function commits() {
  if (process.env.PR_NUMBER) {
    const headers = { accept: 'application/vnd.github+json', 'user-agent': 'tern-check-commits' };
    const token = process.env.GITHUB_TOKEN || process.env.GH_TOKEN;
    if (token) headers.authorization = `Bearer ${token}`;
    const all = [];
    for (let page = 1; ; page++) {
      const res = await fetch(`https://api.github.com/repos/${repo}/pulls/${process.env.PR_NUMBER}/commits?per_page=100&page=${page}`, { headers });
      if (!res.ok) {
        console.error(`GitHub answered ${res.status} for the pull request's commits.`);
        process.exit(2);
      }
      const batch = await res.json();
      all.push(...batch.map((c) => ({
        sha: c.sha.slice(0, 7), message: c.commit.message,
        author: [c.commit.author?.name ?? '', c.commit.author?.email ?? ''],
        committer: [c.commit.committer?.name ?? '', c.commit.committer?.email ?? ''],
      })));
      if (batch.length < 100) return all;
    }
  }
  let range = args[0];
  if (!range) {
    const has = (ref) => { try { execFileSync('git', ['rev-parse', '--verify', '--quiet', ref], { stdio: 'ignore' }); return true; } catch { return false; } };
    range = `${has('origin/main') ? 'origin/main' : 'main'}..HEAD`;
  }
  const out = execFileSync('git', ['log', '--format=%h%x1f%an%x1f%ae%x1f%cn%x1f%ce%x1f%B%x1e', range], { encoding: 'utf8' });
  return out.split('\x1e').map((r) => r.replace(/^\n/, '')).filter(Boolean).map((r) => {
    const [sha, an, ae, cn, ce, message] = r.split('\x1f');
    return { sha, author: [an, ae], committer: [cn, ce], message };
  });
}

const problems = [];
for (const c of await commits()) {
  for (const line of c.message.split('\n').filter(isAiLine)) problems.push(`commit ${c.sha}: "${line.trim()}"`);
  for (const [role, [name, email]] of [['author', c.author], ['committer', c.committer]]) {
    if (isAi(name, email)) problems.push(`commit ${c.sha}: its ${role} is an AI tool (${name} <${email}>)`);
  }
}
if (process.env.PR_BODY !== undefined) {
  for (const line of process.env.PR_BODY.split('\n').filter(isAiLine)) problems.push(`the pull request description: "${line.trim()}"`);
}

if (!problems.length) {
  console.log('ok: no AI attribution in the commits' + (process.env.PR_BODY !== undefined ? ' or the description.' : '.'));
  process.exit(0);
}
const fix = [
  'Commits carry the names of the people who made them, not an AI tool\'s. To fix the commits on your branch:',
  '  git config core.hooksPath .githooks                          # once: strips these lines from every commit',
  '  git rebase --exec "git commit --amend --no-edit" origin/main  # passes each commit through it again',
  '  git push --force-with-lease',
  'Set an author yourself with git config user.name and user.email. Edit the pull request description by hand.',
];
for (const p of problems) console.error(inActions ? `::error::AI attribution in ${p}` : `✗ AI attribution in ${p}`);
console.error(`\n${fix.join('\n')}`);
if (inActions && process.env.GITHUB_STEP_SUMMARY) {
  const esc = (s) => s.replace(/</g, '&lt;').replace(/>/g, '&gt;');
  fs.appendFileSync(process.env.GITHUB_STEP_SUMMARY, `### AI attribution found\n\n${problems.map((p) => `- ${esc(p)}`).join('\n')}\n\n\`\`\`\n${fix.slice(1, 4).join('\n')}\n\`\`\`\n`);
}
process.exit(1);
