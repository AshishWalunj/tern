// Checks the Git panel and the branch button through the control socket (TERN_TEST=1): changed files
// as a list and a tree, the commit history with its graph, a commit's files and diff, switching
// branches (refused when local changes are in the way, then done, also from a remote branch), the
// panel following changes made outside Tern, and staging, reverting, committing and pushing.
// Build first: cargo build --features test-support   Usage: node tests/git.mjs [binary]
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const bin = process.argv[2] ?? path.join(root, 'target/debug/tern');
const shots = process.env.TERN_SHOTS ?? os.tmpdir();
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-git-'));
const repo = path.join(work, 'repo');
const ud = path.join(work, 'ud');
fs.mkdirSync(ud);
fs.mkdirSync(repo);

// A small history with fixed dates: A ← B (feature), A ← C (tag v1.0) ← M merges B; F (fix/typo) and
// R (only on the remote) both start from M.
let clock = 1_700_000_000;
const git = (...args) => {
  clock += 60;
  const date = `${clock} +0000`;
  return execFileSync('git', ['-C', repo, ...args], { encoding: 'utf8', env: { ...process.env, GIT_AUTHOR_NAME: 'Ada', GIT_AUTHOR_EMAIL: 'ada@example.com', GIT_COMMITTER_NAME: 'Ada', GIT_COMMITTER_EMAIL: 'ada@example.com', GIT_AUTHOR_DATE: date, GIT_COMMITTER_DATE: date } });
};
const write = (f, text) => {
  fs.mkdirSync(path.dirname(path.join(repo, f)), { recursive: true });
  fs.writeFileSync(path.join(repo, f), text);
};
git('init', '-q', '-b', 'main');
write('README.md', '# Repo\n');
write('docs/guide/intro.md', 'intro\n');
write('src/lib/math.ts', 'export const two = 2;\n');
write('src/main.ts', 'main();\n');
git('add', '.'); git('commit', '-q', '-m', 'First commit');
git('switch', '-q', '-c', 'feature');
write('src/feature.ts', 'export const on = true;\n');
git('add', '.'); git('commit', '-q', '-m', 'Add feature');
git('switch', '-q', 'main');
write('src/util/helpers.ts', 'export const help = 1;\n');
git('add', '.'); git('commit', '-q', '-m', 'Add helpers');
git('tag', 'v1.0');
git('merge', '-q', '--no-ff', '-m', 'Merge feature', 'feature');
git('switch', '-q', '-c', 'fix/typo');
write('README.md', '# Repo!\n');
git('commit', '-q', '-am', 'Fix typo');
git('switch', '-q', 'main');
execFileSync('git', ['clone', '-q', '--bare', repo, path.join(work, 'origin.git')]);
git('remote', 'add', 'origin', path.join(work, 'origin.git'));
git('switch', '-q', '-c', 'remote-only');
write('remote.txt', 'r\n');
git('add', '.'); git('commit', '-q', '-m', 'Remote work');
git('push', '-q', 'origin', 'remote-only');
git('switch', '-q', 'main');
git('branch', '-q', '-D', 'remote-only');
git('fetch', '-q', 'origin');
// Uncommitted work: one staged change, two unstaged, one new file.
write('src/feature.ts', 'export const on = false;\n');
git('add', 'src/feature.ts');
write('README.md', '# Repo (edited)\n');
write('src/util/helpers.ts', 'export const help = 2;\n');
write('docs/notes/a.md', 'note\n');

const layout = { panel: 'git', panelWidth: 320, railWidth: 220, editorFraction: 0.5 };
fs.writeFileSync(path.join(ud, 'state.json'), JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'git', folder: repo, terminals: [{ id: 't1', cwd: repo }], activeTerminalId: 't1', openFiles: [], layout }] }));

const failures = [];
const check = (ok, what) => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`);
  if (!ok) failures.push(what);
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function connect() {
  for (let i = 0; i < 100; i++) {
    await sleep(100);
    try {
      const c = await new Promise((res, rej) => { const s = net.connect(path.join(ud, 'tern.sock'), () => res(s)); s.once('error', rej); });
      let buf = '';
      const w = [];
      c.on('data', (d) => { buf += d; let i; while ((i = buf.indexOf('\n')) >= 0) { const l = buf.slice(0, i); buf = buf.slice(i + 1); w.shift()(JSON.parse(l)); } });
      return { send: (o) => new Promise((r) => { w.push(r); c.write(JSON.stringify(o) + '\n'); }), close: () => c.end() };
    } catch {}
  }
  throw new Error('no control socket');
}

let child = spawn(bin, [], { env: { ...process.env, TERN_USER_DATA: ud, TERN_TEST: '1' }, stdio: 'ignore' });
try {
  let { send, close } = await connect();
  const state = async () => (await send({ cmd: 'state' })).workspaces[0];
  const waitFor = async (pred, ms = 6000) => {
    const t0 = Date.now();
    let s;
    while (Date.now() - t0 < ms) {
      s = await state();
      if (pred(s)) return s;
      await sleep(100);
    }
    return s;
  };
  const shot = (name) => send({ cmd: 'screenshot', path: path.join(shots, name) });
  const rows = (s) => JSON.stringify(s.gitRows);

  // Changed files in one list, staged ones marked, then as a tree.
  let s = await waitFor((w) => w.gitRows.length === 4);
  check(rows(s) === JSON.stringify(['README.md', 'docs/notes/a.md', 'src/feature.ts (staged)', 'src/util/helpers.ts']), `changed files as one list (${rows(s)})`);
  check(s.branch.label === 'main', `the branch button shows the branch (${JSON.stringify(s.branch)})`);
  await send({ cmd: 'git', op: 'tree', value: true });
  s = await state();
  check(
    rows(s) === JSON.stringify(['docs/notes/', '  a.md', 'src/', '  util/', '    helpers.ts', '  feature.ts (staged)', 'README.md']),
    `changed files as a tree, single-folder chains joined (${rows(s)})`,
  );
  await shot('git-1-tree.png');
  await send({ cmd: 'git', op: 'dir', value: 'src/util' });
  s = await state();
  check(rows(s).includes('"  util/","  feature.ts (staged)"'), `closing a folder hides its files (${rows(s)})`);

  // History: every branch, with the graph.
  await send({ cmd: 'git', op: 'tab', value: 'history' });
  s = await waitFor((w) => w.gitRows.length >= 6);
  const hist = s.gitRows;
  const subj = (r) => r.replace(/^\d+[@*] /, '').replace(/ \[.*\]$/, '');
  check(JSON.stringify(hist.map(subj)) === JSON.stringify(['Remote work', 'Fix typo', 'Merge feature', 'Add feature', 'Add helpers', 'First commit']), `history lists every branch's commits, children first (${JSON.stringify(hist)})`);
  check(hist.some((r) => /^\d+@ Merge feature \[main\*\]$/.test(r)), 'the checked-out commit is marked, with its branch first');
  check(hist.some((r) => r.endsWith('Add helpers [tag v1.0]')) && hist.some((r) => r.endsWith('Remote work [origin/remote-only]')) && hist.some((r) => r.endsWith('Fix typo [fix/typo]')), `tags, other branches and remote-only branches are labelled; a remote copy at the same commit is left out (${JSON.stringify(hist)})`);
  check(hist.some((r) => /^[1-9]/.test(r)), 'branches that run side by side get their own lane');
  await shot('git-2-history.png');

  // A commit's files, and its diff.
  await send({ cmd: 'git', op: 'tree', value: false });
  const featureIx = hist.findIndex((r) => r.includes('Add feature'));
  await send({ cmd: 'git', op: 'commit', value: featureIx });
  s = await waitFor((w) => w.gitRows.some((r) => r.startsWith('    ') && r.trim() !== '…'));
  check(s.gitRows[featureIx + 1] === '    A src/feature.ts', `clicking a commit lists the files it changed (${s.gitRows[featureIx + 1]})`);
  await send({ cmd: 'git', op: 'commit_file', value: 0 });
  s = await waitFor((w) => w.tabs.includes('diff:feature.ts'));
  check(s.tabs.includes('diff:feature.ts'), `clicking one opens what the commit changed in it (${s.tabs})`);
  await shot('git-3-commit-diff.png');

  // A commit's files as a list, then as a tree like Changes, with the same commit still open.
  const firstIx = hist.findIndex((r) => r.includes('First commit'));
  await send({ cmd: 'git', op: 'commit', value: firstIx });
  s = await waitFor((w) => w.gitRows.length === hist.length + 4);
  const commitFiles = (w) => JSON.stringify(w.gitRows.slice(firstIx + 1));
  check(
    commitFiles(s) === JSON.stringify(['    A README.md', '    A docs/guide/intro.md', '    A src/lib/math.ts', '    A src/main.ts']),
    `a commit's files as one list (${commitFiles(s)})`,
  );
  await send({ cmd: 'git', op: 'tree', value: true });
  s = await state();
  check(
    commitFiles(s) === JSON.stringify(['    docs/guide/', '      A intro.md', '    src/', '      lib/', '        A math.ts', '      A main.ts', '    A README.md']) && s.gitRows[firstIx].includes('First commit'),
    `the same commit's files as a tree, single-folder chains joined (${commitFiles(s)})`,
  );
  await shot('git-3b-commit-tree.png');
  await send({ cmd: 'git', op: 'commit_dir', value: 'src' });
  s = await state();
  check(commitFiles(s) === JSON.stringify(['    docs/guide/', '      A intro.md', '    src/', '    A README.md']), `closing a folder of the commit hides its files (${commitFiles(s)})`);
  await send({ cmd: 'git', op: 'commit_file', value: 1 });
  s = await waitFor((w) => w.tabs.includes('diff:intro.md'));
  check(s.tabs.includes('diff:intro.md'), `a file in the tree opens what the commit changed in it (${s.tabs})`);
  await send({ cmd: 'git', op: 'tab', value: 'changes' });
  s = await state();
  check(rows(s).includes('"  util/","  feature.ts (staged)"'), `a folder closed in Changes stays closed there, apart from the commit's (${rows(s)})`);
  await send({ cmd: 'git', op: 'tab', value: 'history' });

  // Switching branches: refused while a change is in the way, then done.
  await send({ cmd: 'branch', op: 'open', value: true });
  s = await waitFor((w) => w.branch.branches.length > 0);
  check(JSON.stringify(s.branch.branches) === JSON.stringify(['fix/typo', 'main*', 'feature', 'origin/remote-only']), `the branch list: local by date, the current one marked, then remote (${JSON.stringify(s.branch.branches)})`);
  await shot('git-4-branches.png');
  await send({ cmd: 'branch', op: 'switch', value: 'feature' });
  s = await waitFor((w) => w.branch.error);
  check(/would be overwritten/.test(s.branch.error ?? '') && s.branch.label === 'main' && s.branch.open, `git's reason is shown when it refuses to switch (${s.branch.error})`);
  await shot('git-5-refused.png');
  execFileSync('git', ['-C', repo, 'checkout', '--', 'src/util/helpers.ts']);
  await send({ cmd: 'branch', op: 'switch', value: 'feature' });
  s = await waitFor((w) => w.branch.label === 'feature' && w.terminals[0].branch === 'feature');
  check(s.branch.label === 'feature' && !s.branch.open, `switching closes the list and the button shows the new branch (${s.branch.label})`);
  check(s.terminals[0].branch === 'feature', `the terminal list shows the new branch too (${s.terminals[0].branch})`);
  s = await waitFor((w) => w.gitRows.some((r) => /^\d+@ Add feature/.test(r)));
  check(s.gitRows.some((r) => /^\d+@ Add feature \[feature\*\]$/.test(r)), 'the history marks the new checked-out commit');

  await send({ cmd: 'branch', op: 'open', value: true });
  await waitFor((w) => w.branch.branches.length > 0);
  await send({ cmd: 'branch', op: 'switch', value: 'origin/remote-only' });
  s = await waitFor((w) => w.branch.label === 'remote-only');
  const upstream = execFileSync('git', ['-C', repo, 'rev-parse', '--abbrev-ref', 'remote-only@{upstream}'], { encoding: 'utf8' }).trim();
  check(s.branch.label === 'remote-only' && upstream === 'origin/remote-only', `a remote branch is checked out as a local branch that tracks it (${s.branch.label}, ${upstream})`);

  // Changes made outside Tern show up on their own, with no refresh.
  await send({ cmd: 'git', op: 'tree', value: false });
  await send({ cmd: 'git', op: 'tab', value: 'changes' });
  execFileSync('git', ['-C', repo, 'reset', '-q', '--hard']);
  execFileSync('git', ['-C', repo, 'clean', '-qfd']);
  s = await waitFor((w) => w.gitRows.length === 0, 4000);
  check(s.gitRows.length === 0, `a reset in a terminal empties the list without a refresh (${rows(s)})`);
  write('live.txt', 'live\n');
  s = await waitFor((w) => rows(w) === '["live.txt"]', 4000);
  check(rows(s) === '["live.txt"]', `a file another program creates shows up by itself (${rows(s)})`);

  // Stage, unstage and revert one file.
  await send({ cmd: 'git', op: 'stage', value: 'live.txt' });
  s = await waitFor((w) => rows(w) === '["live.txt (staged)"]');
  check(rows(s) === '["live.txt (staged)"]', `the + button stages a file (${rows(s)})`);
  await shot('git-6-staged.png');
  await send({ cmd: 'git', op: 'unstage', value: 'live.txt' });
  s = await waitFor((w) => rows(w) === '["live.txt"]');
  check(rows(s) === '["live.txt"]', `the − button unstages it (${rows(s)})`);
  await send({ cmd: 'git', op: 'discard', value: 'live.txt' });
  s = await waitFor((w) => w.gitRows.length === 0);
  check(s.gitRows.length === 0 && !fs.existsSync(path.join(repo, 'live.txt')), 'reverting a new file deletes it');

  // An open diff follows the file as it changes, and reverting brings the file back.
  write('remote.txt', 'r2\n');
  s = await waitFor((w) => rows(w) === '["remote.txt"]', 4000);
  await send({ cmd: 'git_open', path: 'remote.txt' });
  s = await waitFor((w) => (w.activePatch ?? '').includes('+r2'));
  check((s.activePatch ?? '').includes('+r2'), 'clicking a changed file opens its changes since the last commit');
  write('remote.txt', 'r3\n');
  s = await waitFor((w) => (w.activePatch ?? '').includes('+r3'), 4000);
  check((s.activePatch ?? '').includes('+r3'), `the open diff updates when the file changes again (${JSON.stringify(s.activePatch)})`);
  await shot('git-7-live-diff.png');
  await send({ cmd: 'git', op: 'discard', value: 'remote.txt' });
  s = await waitFor((w) => w.gitRows.length === 0 && w.activePatch === '');
  check(fs.readFileSync(path.join(repo, 'remote.txt'), 'utf8') === 'r\n' && s.activePatch === '', 'reverting a changed file restores the committed version, and its diff empties');

  // Commit only what is staged; commit everything when nothing is; commit and push.
  write('a.txt', 'a\n');
  write('b.txt', 'b\n');
  await waitFor((w) => w.gitRows.length === 2, 4000);
  await send({ cmd: 'git', op: 'stage', value: 'a.txt' });
  await waitFor((w) => w.gitRows.includes('a.txt (staged)'));
  await send({ cmd: 'git', op: 'commit_changes', value: false });
  s = await waitFor((w) => w.gitInfo.error);
  check(s.gitInfo.error === 'Write a commit message first.', `a commit needs a message (${s.gitInfo.error})`);
  await send({ cmd: 'git', op: 'message', value: 'Add a' });
  await shot('git-8-commit-box.png');
  await send({ cmd: 'git', op: 'commit_changes', value: false });
  s = await waitFor((w) => w.gitInfo.done && rows(w) === '["b.txt"]');
  check(/^Committed [0-9a-f]+: Add a$/.test(s.gitInfo.done ?? '') && rows(s) === '["b.txt"]' && s.gitInfo.message === '', `Commit commits only the staged file and clears the message (${s.gitInfo.done}, ${rows(s)})`);
  await send({ cmd: 'git', op: 'message', value: 'Add b' });
  await send({ cmd: 'git', op: 'commit_changes', value: true });
  s = await waitFor((w) => w.gitInfo.done || w.gitInfo.error, 10000);
  const pushed = execFileSync('git', ['--git-dir', path.join(work, 'origin.git'), 'log', '-1', '--format=%s', 'remote-only'], { encoding: 'utf8' }).trim();
  check(s.gitInfo.done === 'Committed and pushed to origin/remote-only.' && pushed === 'Add b', `Commit & Push commits everything when nothing is staged, then pushes (${s.gitInfo.done ?? s.gitInfo.error}; remote has "${pushed}")`);
  s = await waitFor((w) => w.gitRows.length === 0);
  check(s.gitRows.length === 0, 'nothing is left to commit');

  // A commit made in a terminal: the history shows it by itself, and Push sends it.
  await send({ cmd: 'git', op: 'tab', value: 'history' });
  await waitFor((w) => w.gitRows.some((r) => r.includes('Add b')));
  git('commit', '-q', '--allow-empty', '-m', 'Made in a terminal');
  s = await waitFor((w) => w.gitRows.some((r) => r.includes('Made in a terminal')), 4000);
  check(s.gitRows.some((r) => r.includes('Made in a terminal')), 'a commit made outside Tern shows up in the history by itself');
  await send({ cmd: 'git', op: 'tab', value: 'changes' });
  await shot('git-9-push.png');
  await send({ cmd: 'git', op: 'push' });
  s = await waitFor((w) => w.gitInfo.done || w.gitInfo.error, 10000);
  const pushed2 = execFileSync('git', ['--git-dir', path.join(work, 'origin.git'), 'log', '-1', '--format=%s', 'remote-only'], { encoding: 'utf8' }).trim();
  check(s.gitInfo.done === 'Pushed to origin/remote-only.' && pushed2 === 'Made in a terminal', `Push sends commits waiting to be pushed (${s.gitInfo.done ?? s.gitInfo.error})`);

  await send({ cmd: 'quit' });
  close();
  await new Promise((r) => child.once('exit', r));
  const saved = JSON.parse(fs.readFileSync(path.join(ud, 'state.json'), 'utf8')).workspaces[0];
  check(saved.layout.gitTree === false, 'the list/tree choice is saved with the workspace (list, picked last)');
} catch (e) {
  console.error(e);
  failures.push(String(e));
} finally {
  child.kill();
  if (!process.env.TERN_KEEP) fs.rmSync(work, { recursive: true, force: true });
}
console.log(failures.length ? `\n${failures.length} check(s) failed` : '\nAll checks passed');
process.exit(failures.length ? 1 : 0);
