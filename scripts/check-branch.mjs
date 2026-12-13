#!/usr/bin/env node
// Checks the two rules every change to Tern follows (AGENTS.md, CONTRIBUTING.md): work starts from an open issue,
// and the branch is named after it, <type>/<issue>-<a few words>. On a pull request (PR_BODY set) the description
// must also close that issue. GitHub Actions runs this on every pull request (.github/workflows/pr-rules.yml); run
// it yourself before you push:
//
//   node scripts/check-branch.mjs                  the branch you are on
//   node scripts/check-branch.mjs fix/42-foo       a name you are about to use
//   node scripts/check-branch.mjs --offline        the name only, without asking GitHub about the issue
//
// The issue is read from GitHub's API with GITHUB_TOKEN or GH_TOKEN when set, else with gh's login when gh is
// installed, else without signing in (60 requests an hour).
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';

const TYPES = ['feat', 'fix', 'perf', 'refactor', 'docs', 'test', 'chore', 'ci'];
const PATTERN = new RegExp(`^(${TYPES.join('|')})/([1-9][0-9]*)-[a-z0-9]+(-[a-z0-9]+)*$`);
const MAX_LENGTH = 60;
const REPO = process.env.GITHUB_REPOSITORY || 'Nirmitee-tech/tern';

const args = process.argv.slice(2);
const offline = args.includes('--offline');
const given = args.find((a) => !a.startsWith('--'));
const inActions = !!process.env.GITHUB_ACTIONS;

const problems = [];
const fail = (msg) => problems.push(msg);
const done = () => {
  if (!problems.length) {
    console.log(`ok: ${branch} follows the rules${offline ? ' (issue not checked: --offline)' : ''}.`);
    process.exit(0);
  }
  for (const p of problems) console.error(inActions ? `::error::${p.replace(/\n/g, '%0A')}` : `✗ ${p}\n`);
  if (inActions && process.env.GITHUB_STEP_SUMMARY) {
    fs.appendFileSync(process.env.GITHUB_STEP_SUMMARY, `### This pull request doesn't follow the rules yet\n\n${problems.map((p) => `- ${p.replace(/\n/g, ' ').replace(/</g, '&lt;').replace(/>/g, '&gt;')}`).join('\n')}\n\nSee [CONTRIBUTING.md](https://github.com/${REPO}/blob/main/CONTRIBUTING.md#how-a-change-gets-in).\n`);
  }
  console.error('The rules: CONTRIBUTING.md, "How a change gets in".');
  process.exit(1);
};

let branch = given;
if (!branch) {
  try {
    branch = execFileSync('git', ['rev-parse', '--abbrev-ref', 'HEAD'], { encoding: 'utf8' }).trim();
  } catch {
    console.error('Not in a git repository: give the branch name, e.g. node scripts/check-branch.mjs fix/42-foo');
    process.exit(2);
  }
}

// Dependabot names its own branches; its pull requests are checked by people instead.
if (branch.startsWith('dependabot/')) {
  console.log(`ok: ${branch} is Dependabot's.`);
  process.exit(0);
}
if (branch === 'main' || branch === 'HEAD') {
  fail(`You are on ${branch}. Changes never go to main directly: open an issue, then make a branch for it, e.g.\n  git switch -c fix/42-short-description`);
  done();
}

const m = PATTERN.exec(branch);
if (!m) {
  fail(`"${branch}" is not named <type>/<issue>-<a few words>, e.g. fix/42-long-branch-names or feat/57-split-terminal.\n` +
    `Types: ${TYPES.join(', ')}. Lowercase letters, digits and single hyphens.\n` +
    `Rename it with: git branch -m <new-name>  (a pull request's branch can't be renamed: push the new name and open a new pull request)`);
  done();
}
if (branch.length > MAX_LENGTH) fail(`"${branch}" is ${branch.length} characters; keep it to ${MAX_LENGTH}.`);
const issue = Number(m[2]);

if (process.env.PR_BODY !== undefined) {
  const repo = REPO.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const closes = new RegExp(`\\b(close[sd]?|fix(e[sd])?|resolve[sd]?):?\\s+(#|${repo}#|https://github\\.com/${repo}/issues/)${issue}\\b`, 'i');
  if (!closes.test(process.env.PR_BODY)) fail(`The pull request description must close the branch's issue: add a line "Closes #${issue}".`);
}

if (!offline) {
  const token = process.env.GITHUB_TOKEN || process.env.GH_TOKEN || (() => {
    try {
      return execFileSync('gh', ['auth', 'token'], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim();
    } catch {
      return '';
    }
  })();
  const headers = { accept: 'application/vnd.github+json', 'user-agent': 'tern-check-branch' };
  if (token) headers.authorization = `Bearer ${token}`;
  let res;
  try {
    res = await fetch(`https://api.github.com/repos/${REPO}/issues/${issue}`, { headers });
  } catch (e) {
    console.error(`Couldn't reach GitHub to check issue #${issue} (${e.cause?.code ?? e.message}). Run again with --offline to check only the name.`);
    process.exit(2);
  }
  if (res.status === 404) {
    fail(`Issue #${issue} doesn't exist in ${REPO}. Open the issue first (https://github.com/${REPO}/issues/new/choose), then name the branch after its number.`);
  } else if (res.status === 403 || res.status === 429) {
    console.error(`GitHub refused the request (${res.status}, probably its rate limit). Sign in with gh auth login or set GITHUB_TOKEN, or run with --offline.`);
    process.exit(2);
  } else if (!res.ok) {
    console.error(`GitHub answered ${res.status} for issue #${issue}. Try again, or run with --offline.`);
    process.exit(2);
  } else {
    const data = await res.json();
    if (data.pull_request) fail(`#${issue} is a pull request, not an issue. Name the branch after the issue it fixes.`);
    else if (data.state !== 'open') fail(`Issue #${issue} ("${data.title}") is closed. Reopen it if the work isn't finished, or open a new issue.`);
  }
}
done();
