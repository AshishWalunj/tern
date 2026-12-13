// Checks the Git panel's header and folder actions through the control socket (TERN_TEST=1): a long branch name
// (see the screenshot: cut with an ellipsis, the buttons beside it still showing), the commits to pull and to push
// beside it, counted against the remote after Refresh or a branch switch fetches (and nothing fetching on its own),
// (a branch left and come back to, as in a rebase, fetching nothing), ↓ pulling a commit pushed from elsewhere,
// ↑ pushing one made here, reverting one folder's changes while the rest stay, and Refresh saying why when the
// remote can't be reached.
// Build first: cargo build --features test-support   Usage: node tests/gitpanel.mjs [binary]
// Screenshots go to $TERN_SHOTS (default /tmp).
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const bin = process.argv[2] ?? path.join(root, 'target/debug/tern');
const shots = process.env.TERN_SHOTS ?? os.tmpdir();
fs.mkdirSync(shots, { recursive: true });
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-gitpanel-'));
const repo = path.join(work, 'repo');
const other = path.join(work, 'other');
const origin = path.join(work, 'origin.git');
const ud = path.join(work, 'ud');
for (const d of [ud, repo]) fs.mkdirSync(d);

const env = { ...process.env, GIT_AUTHOR_NAME: 'Ada', GIT_AUTHOR_EMAIL: 'ada@example.com', GIT_COMMITTER_NAME: 'Ada', GIT_COMMITTER_EMAIL: 'ada@example.com' };
const gitIn = (dir, ...args) => execFileSync('git', ['-C', dir, ...args], { encoding: 'utf8', env });
const git = (...args) => gitIn(repo, ...args);
const write = (dir, f, text) => {
  fs.mkdirSync(path.dirname(path.join(dir, f)), { recursive: true });
  fs.writeFileSync(path.join(dir, f), text);
};
const branch = 'feature/LAK-19-pulumi-project-k2-lab-gateway-with-a-much-longer-name';
git('init', '-q', '-b', branch);
write(repo, 'src/a.ts', 'a\n');
write(repo, 'src/lib/b.ts', 'b\n');
write(repo, 'README.md', '# Repo\n');
git('add', '.');
git('commit', '-q', '-m', 'First');
git('branch', '-q', 'second');
execFileSync('git', ['clone', '-q', '--bare', repo, origin]);
git('remote', 'add', 'origin', origin);
git('fetch', '-q', 'origin');
git('branch', '-q', '-u', `origin/${branch}`);
git('branch', '-q', '-u', 'origin/second', 'second');
execFileSync('git', ['clone', '-q', '-b', branch, origin, other]);

const layout = { panel: 'git', panelWidth: 300, railWidth: 220, editorFraction: 0.5 };
fs.writeFileSync(path.join(ud, 'state.json'), JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'gitpanel', folder: repo, terminals: [{ id: 't1', cwd: repo }], activeTerminalId: 't1', openFiles: [], layout }] }));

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

const child = spawn(bin, [], { env: { ...process.env, TERN_USER_DATA: ud, TERN_TEST: '1' }, stdio: 'ignore' });
try {
  const { send, close } = await connect();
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
  const info = (s) => JSON.stringify(s.gitInfo);

  // The branch and what is waiting to be pulled and pushed.
  let s = await waitFor((w) => w.gitInfo.upstream === `origin/${branch}`);
  check(s.gitInfo.upstream === `origin/${branch}` && s.gitInfo.ahead === 0 && s.gitInfo.behind === 0, `the header knows the upstream, with nothing to pull or push (${info(s)})`);
  check(s.branch.label === branch, 'the branch button keeps the full name (it shows the first 36 characters, its tooltip all of them)');
  await sleep(300);
  await send({ cmd: 'screenshot', path: path.join(shots, 'gitpanel-1-long-branch.png') });

  // A commit pushed from another clone: nothing fetches on its own, so it isn't counted until Refresh fetches;
  // then it is one to pull, and ↓ pulls it.
  write(other, 'README.md', '# Repo, from elsewhere\n');
  gitIn(other, 'commit', '-q', '-am', 'From elsewhere');
  gitIn(other, 'push', '-q');
  await sleep(1000);
  s = await state();
  check(s.gitInfo.behind === 0 && !s.gitInfo.fetching, `nothing fetches on its own (${info(s)})`);
  await send({ cmd: 'git', op: 'refresh' });
  s = await waitFor((w) => w.gitInfo.behind === 1 && !w.gitInfo.fetching, 10000);
  check(s.gitInfo.behind === 1 && !s.gitInfo.error, `Refresh fetches: the pushed commit is one to pull (${info(s)})`);
  await send({ cmd: 'screenshot', path: path.join(shots, 'gitpanel-2-to-pull.png') });
  await send({ cmd: 'git', op: 'pull' });
  s = await waitFor((w) => w.gitInfo.done || w.gitInfo.error, 10000);
  check(s.gitInfo.done === `Pulled 1 commit from origin/${branch}.`, `↓ pulls it (${s.gitInfo.done ?? s.gitInfo.error})`);
  s = await waitFor((w) => w.gitInfo.behind === 0);
  check(fs.readFileSync(path.join(repo, 'README.md'), 'utf8') === '# Repo, from elsewhere\n' && s.gitInfo.behind === 0, 'the file has the pulled change and nothing is left to pull');

  // A commit made here: one to push, and ↑ pushes it.
  git('commit', '-q', '--allow-empty', '-m', 'Made here');
  s = await waitFor((w) => w.gitInfo.ahead === 1, 5000);
  check(s.gitInfo.ahead === 1, `a new commit shows as one to push (${info(s)})`);
  await send({ cmd: 'git', op: 'push' });
  s = await waitFor((w) => w.gitInfo.done?.startsWith('Pushed') || w.gitInfo.error, 10000);
  const pushed = execFileSync('git', ['--git-dir', origin, 'log', '-1', '--format=%s', branch], { encoding: 'utf8' }).trim();
  check(s.gitInfo.done === `Pushed to origin/${branch}.` && pushed === 'Made here', `↑ pushes it (${s.gitInfo.done ?? s.gitInfo.error}; origin has "${pushed}")`);

  // Switching branches fetches the new branch's remote: a commit pushed to it from elsewhere is one to pull.
  gitIn(other, 'switch', '-q', 'second');
  gitIn(other, 'commit', '-q', '--allow-empty', '-m', 'On second');
  gitIn(other, 'push', '-q');
  await send({ cmd: 'branch', op: 'open', value: true });
  await waitFor((w) => w.branch.branches.includes('second'));
  await send({ cmd: 'branch', op: 'switch', value: 'second' });
  s = await waitFor((w) => w.gitInfo.upstream === 'origin/second' && w.gitInfo.behind === 1, 10000);
  check(s.gitInfo.upstream === 'origin/second' && s.gitInfo.behind === 1, `switching to another branch fetches: its new commit is one to pull (${info(s)})`);
  // Back, from a terminal this time: the panel sees the switch and fetches as well.
  gitIn(other, 'switch', '-q', branch);
  gitIn(other, 'pull', '-q');
  gitIn(other, 'commit', '-q', '--allow-empty', '-m', 'Another from elsewhere');
  gitIn(other, 'push', '-q');
  git('switch', '-q', branch);
  s = await waitFor((w) => w.gitInfo.upstream === `origin/${branch}` && w.gitInfo.behind === 1, 10000);
  check(s.gitInfo.upstream === `origin/${branch}` && s.gitInfo.behind === 1, `a switch made in a terminal fetches too (${info(s)})`);
  git('pull', '-q', '--no-edit');
  s = await waitFor((w) => w.gitInfo.behind === 0 && !w.gitInfo.fetching);

  // Leaving the branch and coming back to it, as a rebase does, is not a switch: nothing fetches.
  gitIn(other, 'commit', '-q', '--allow-empty', '-m', 'A third from elsewhere');
  gitIn(other, 'push', '-q');
  git('checkout', '-q', '--detach');
  await waitFor((w) => w.gitInfo.upstream === null);
  git('switch', '-q', branch);
  await waitFor((w) => w.gitInfo.upstream === `origin/${branch}`);
  await sleep(1000);
  s = await state();
  check(s.gitInfo.behind === 0 && !s.gitInfo.fetching, `coming back to the same branch, as after a rebase, doesn't fetch (${info(s)})`);
  git('pull', '-q', '--no-edit');
  s = await waitFor((w) => w.gitInfo.behind === 0 && !w.gitInfo.fetching);

  // Reverting a folder: its changes, staged or not, and its new files go; the rest stay.
  write(repo, 'src/a.ts', 'a2\n');
  write(repo, 'src/lib/b.ts', 'b2\n');
  git('add', 'src/lib/b.ts');
  write(repo, 'src/lib/new.ts', 'new\n');
  write(repo, 'README.md', '# Repo, edited\n');
  await send({ cmd: 'git', op: 'tree', value: true });
  s = await waitFor((w) => w.gitRows.length === 6, 5000);
  check(JSON.stringify(s.gitRows) === JSON.stringify(['src/', '  lib/', '    b.ts (staged)', '    new.ts', '  a.ts', 'README.md']), `the changes as a tree (${JSON.stringify(s.gitRows)})`);
  await send({ cmd: 'screenshot', path: path.join(shots, 'gitpanel-3-tree.png') });
  await send({ cmd: 'git', op: 'discard_dir', value: 'src' });
  s = await waitFor((w) => w.gitInfo.done?.startsWith('Reverted') || w.gitInfo.error, 6000);
  check(s.gitInfo.done === 'Reverted 3 files in src/.', `reverting src/ says what it did (${s.gitInfo.done ?? s.gitInfo.error})`);
  s = await waitFor((w) => JSON.stringify(w.gitRows) === '["README.md"]');
  check(JSON.stringify(s.gitRows) === '["README.md"]', `only the change outside the folder is left (${JSON.stringify(s.gitRows)})`);
  check(
    fs.readFileSync(path.join(repo, 'src/a.ts'), 'utf8') === 'a\n' && fs.readFileSync(path.join(repo, 'src/lib/b.ts'), 'utf8') === 'b\n' && !fs.existsSync(path.join(repo, 'src/lib/new.ts')),
    'the folder matches the last commit again, and its new file is gone',
  );

  // A remote that can't be reached: Refresh says why, and the counts stay as they were.
  git('remote', 'set-url', 'origin', path.join(work, 'gone.git'));
  await send({ cmd: 'git', op: 'refresh' });
  s = await waitFor((w) => w.gitInfo.error, 10000);
  check(s.gitInfo.error?.startsWith("Couldn't fetch") && s.gitInfo.behind === 0, `Refresh says why it couldn't fetch (${s.gitInfo.error})`);
  await send({ cmd: 'screenshot', path: path.join(shots, 'gitpanel-4-fetch-failed.png') });
  git('remote', 'set-url', 'origin', origin);
  await send({ cmd: 'git', op: 'refresh' });
  s = await waitFor((w) => !w.gitInfo.error && !w.gitInfo.fetching, 10000);
  check(!s.gitInfo.error && !s.gitInfo.fetching, `a Refresh that works takes the message away (${info(s)})`);

  await send({ cmd: 'quit' });
  close();
} catch (e) {
  console.error(e);
  failures.push(String(e));
} finally {
  child.kill();
  if (!process.env.TERN_KEEP) fs.rmSync(work, { recursive: true, force: true });
}
console.log(failures.length ? `\n${failures.length} check(s) failed` : '\nAll checks passed');
process.exit(failures.length ? 1 : 0);
