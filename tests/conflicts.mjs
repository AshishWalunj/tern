// Checks git conflicts through the control socket (TERN_TEST=1): a merge that stops says so over the changes and
// marks its files; a click shows a file's conflicts, both sides labelled, without changing or staging it; choices are
// saved a few at a time and the file is staged only when asked; a file one side deleted and a binary one say what
// they are instead of showing a blank diff; nothing is committed or staged in bulk over a conflict; the merge is
// finished from the panel. Then a rebase (its sides the other way round) and a cherry-pick, both given up; a pull
// that stops on a conflict, resolved, finished and pushed; a push the remote rejects, which says to pull; and a
// remote that can't be reached, which is called neither.
// Build first: cargo build --features test-support   Usage: node tests/conflicts.mjs [binary]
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
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-conflicts-'));
const repo = path.join(work, 'repo');
const other = path.join(work, 'other');
const origin = path.join(work, 'origin.git');
const ud = path.join(work, 'ud');
for (const d of [ud, repo]) fs.mkdirSync(d);

const env = { ...process.env, GIT_AUTHOR_NAME: 'Ada', GIT_AUTHOR_EMAIL: 'ada@example.com', GIT_COMMITTER_NAME: 'Ada', GIT_COMMITTER_EMAIL: 'ada@example.com', GIT_EDITOR: 'true' };
const gitIn = (dir, ...args) => execFileSync('git', ['-C', dir, ...args], { encoding: 'utf8', env, stdio: ['ignore', 'pipe', 'pipe'] });
const git = (...args) => gitIn(repo, ...args);
// A merge, rebase or cherry-pick that stops on a conflict ends with an error: that is what these start.
const stops = (...args) => {
  try {
    git(...args);
    return false;
  } catch {
    return true;
  }
};
const write = (dir, f, text) => {
  fs.mkdirSync(path.dirname(path.join(dir, f)), { recursive: true });
  fs.writeFileSync(path.join(dir, f), text);
};
const read = (f) => fs.readFileSync(path.join(repo, f), 'utf8');
const unmerged = () => git('diff', '--name-only', '--diff-filter=U').split('\n').filter(Boolean).sort();

const lines = (two, nine) => `one\n${two}\nthree\nfour\nfive\nsix\nseven\neight\n${nine}\nten\n`;
git('init', '-q', '-b', 'main');
git('config', 'pull.rebase', 'false');
git('config', 'commit.gpgsign', 'false');
write(repo, 'src/app.txt', lines('two', 'nine'));
write(repo, 'src/gone-here.txt', 'kept\n');
write(repo, 'src/gone-there.txt', 'kept\n');
write(repo, 'logo.bin', Buffer.from([0, 1, 2, 3]));
write(repo, 'README.md', '# Repo\n');
git('add', '.');
git('commit', '-q', '-m', 'First');
execFileSync('git', ['clone', '-q', '--bare', repo, origin]);
git('remote', 'add', 'origin', origin);
git('fetch', '-q', 'origin');
git('branch', '-q', '-u', 'origin/main');
execFileSync('git', ['clone', '-q', origin, other]);

// Two branches that disagree: two places in one file, a file each side deleted, and a binary file.
git('switch', '-q', '-c', 'feature');
write(repo, 'src/app.txt', lines('two THEIRS', 'nine THEIRS'));
write(repo, 'src/gone-here.txt', 'changed there\n');
git('rm', '-q', 'src/gone-there.txt');
write(repo, 'logo.bin', Buffer.from([0, 9, 9, 9]));
git('commit', '-q', '-am', 'Their change');
git('switch', '-q', 'main');
write(repo, 'src/app.txt', lines('two OURS', 'nine OURS'));
git('rm', '-q', 'src/gone-here.txt');
write(repo, 'src/gone-there.txt', 'changed here\n');
write(repo, 'logo.bin', Buffer.from([0, 7, 7, 7]));
git('commit', '-q', '-am', 'Our change');

const layout = { panel: 'git', panelWidth: 320, railWidth: 200, editorFraction: 0.6 };
fs.writeFileSync(path.join(ud, 'state.json'), JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'conflicts', folder: repo, terminals: [{ id: 't1', cwd: repo }], activeTerminalId: 't1', openFiles: [], layout }] }));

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
  const waitFor = async (pred, ms = 8000) => {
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
  const shot = async (name) => {
    await sleep(350);
    await send({ cmd: 'screenshot', path: path.join(shots, name) });
  };

  let s = await waitFor((w) => w.gitInfo?.upstream === 'origin/main');
  check(s.gitInfo.stopped === null && s.gitInfo.conflicts === 0, `nothing is under way to begin with (${info(s)})`);

  // ---------- a merge that stops ----------
  check(stops('merge', 'feature'), 'git merge stops on the conflicts');
  const before = read('src/app.txt');
  s = await waitFor((w) => w.gitInfo.conflicts === 4);
  check(s.gitInfo.stopped === 'Merging feature into main' && s.gitInfo.conflicts === 4, `the panel says a merge is under way, with 4 files in conflict (${info(s)})`);
  check(s.gitInfo.goOn === null, 'it can\'t be finished while conflicts are left');
  check(JSON.stringify(s.gitRows) === JSON.stringify(['logo.bin', 'src/app.txt', 'src/gone-here.txt', 'src/gone-there.txt']), `each one is listed (${JSON.stringify(s.gitRows)})`);
  await shot('conflicts-1-merge-stopped.png');

  // The first one in the list: a binary file has no lines to show.
  await send({ cmd: 'git', op: 'view_conflicts' });
  s = await waitFor((w) => w.conflict?.state === 'notText');
  check(s.tabs.includes('conflict:logo.bin') && s.conflict.state === 'notText', `View conflicts opens the first one (${JSON.stringify(s.tabs)}, ${s.conflict?.state})`);
  check(JSON.stringify(s.conflict.choices) === JSON.stringify(['Use current file', 'Use incoming file']), `a binary file offers one side or the other (${JSON.stringify(s.conflict.choices)})`);
  check(s.conflict.detail.includes('Current change is main') && s.conflict.detail.includes('Incoming change is feature'), `and says which side is which (${s.conflict.detail})`);
  await shot('conflicts-2-binary.png');

  // A text file: both places, each with both versions labelled.
  await send({ cmd: 'git_open', path: 'src/app.txt' });
  s = await waitFor((w) => w.conflict?.state === 'marked');
  check(s.tabs.includes('conflict:app.txt') && s.conflict.conflicts?.length === 2, `a click on a conflicted file shows its ${s.conflict?.conflicts?.length} conflicts (${JSON.stringify(s.tabs)})`);
  check(s.conflict.conflicts.every((c) => c.current === 'HEAD' && c.incoming === 'feature'), `each with both versions labelled (${JSON.stringify(s.conflict.conflicts)})`);
  check(JSON.stringify(s.conflict.conflicts.map((c) => c.lines)) === JSON.stringify([[2, 7], [13, 18]]), `at their lines in the file (${JSON.stringify(s.conflict.conflicts.map((c) => c.lines))})`);
  check(s.conflict.headline === 'Merging feature into main' && s.conflict.explain === 'Current change is main, where you are. Incoming change is feature, being merged in.', `and a line on which side is which (${s.conflict.explain})`);
  check(read('src/app.txt') === before && unmerged().length === 4, 'looking changes nothing: the file is as it was and still unmerged');
  check(!s.activeDirty, 'and nothing waits to be saved');
  await shot('conflicts-3-two-regions.png');

  // One choice, saved: that conflict is settled in the file and the other keeps its markers.
  await send({ cmd: 'conflict', op: 'choose', index: 0, value: 'current' });
  s = await waitFor((w) => w.conflict?.chosen === 1);
  check(s.conflict.chosen === 1 && s.conflict.conflicts[0].kept === 'current' && s.activeDirty, `a choice is kept in the tab until it is saved (${JSON.stringify(s.conflict.conflicts)})`);
  check(read('src/app.txt') === before, 'the file is not written yet');
  await shot('conflicts-4-one-chosen.png');
  await send({ cmd: 'conflict', op: 'choose', index: 0, value: null });
  s = await waitFor((w) => w.conflict?.chosen === 0);
  check(s.conflict.chosen === 0 && !s.activeDirty, 'a choice can be undone');
  await send({ cmd: 'conflict', op: 'choose', index: 0, value: 'current' });
  await send({ cmd: 'conflict', op: 'save' });
  s = await waitFor((w) => w.conflict?.conflicts?.length === 1);
  const half = read('src/app.txt');
  check(half.startsWith('one\ntwo OURS\nthree\n') && half.includes('<<<<<<< HEAD\nnine OURS\n=======\nnine THEIRS\n>>>>>>> feature\n'), `Save writes the choice and leaves the other conflict marked (${JSON.stringify(half)})`);
  check(s.conflict.conflicts.length === 1 && s.conflict.chosen === 0 && !s.activeDirty, `the tab shows the one that is left (${JSON.stringify(s.conflict.conflicts)})`);
  check(unmerged().includes('src/app.txt'), 'saving does not stage the file');

  // Staging everything, or committing, leaves the conflicts alone.
  write(repo, 'README.md', '# Repo, edited\n');
  s = await waitFor((w) => w.gitRows.includes('README.md'));
  await send({ cmd: 'git', op: 'stage_all' });
  s = await waitFor((w) => w.gitRows.includes('README.md (staged)'));
  check(s.gitRows.includes('README.md (staged)') && unmerged().length === 4, `Stage all stages the rest and leaves the conflicts (${JSON.stringify(s.gitRows)})`);
  await send({ cmd: 'git', op: 'message', value: 'Too early' });
  await send({ cmd: 'git', op: 'commit_changes' });
  s = await waitFor((w) => w.gitInfo.error);
  check(s.gitInfo.why === 'conflicts' && s.gitInfo.error === "Can't commit yet: 4 files have conflicts left. Resolve them first.", `Commit waits for the conflicts (${s.gitInfo.error})`);
  check(git('log', '--format=%s', '-1').trim() === 'Our change' && unmerged().length === 4, 'nothing was committed, and nothing staged to get there');

  // The rest of the file: the incoming side, both lines of it.
  await send({ cmd: 'conflict', op: 'choose', index: 0, value: 'both' });
  await send({ cmd: 'conflict', op: 'save' });
  s = await waitFor((w) => w.conflict?.state === 'unmarked');
  check(read('src/app.txt') === lines('two OURS', 'nine OURS\nnine THEIRS'), `keeping both writes the current lines, then the incoming ones (${JSON.stringify(read('src/app.txt'))})`);
  check(s.conflict.state === 'unmarked' && s.conflict.choices[0] === 'Mark as resolved', `with no markers left, the tab offers to mark it as resolved (${JSON.stringify(s.conflict.choices)})`);
  check(unmerged().includes('src/app.txt'), 'which is still not done for you');
  await shot('conflicts-5-no-markers-left.png');
  await send({ cmd: 'conflict', op: 'keep' });
  s = await waitFor((w) => w.conflict?.state === 'resolved' && w.gitInfo.conflicts === 3);
  check(s.conflict.state === 'resolved' && !unmerged().includes('src/app.txt'), `Mark as resolved stages it (${s.conflict.state})`);
  check(s.gitInfo.conflicts === 3 && s.gitRows.includes('src/app.txt (staged)'), `and the list follows (${JSON.stringify(s.gitRows)})`);

  // A file one side deleted: no blank diff, but what happened and the two ways out.
  await send({ cmd: 'git_open', path: 'src/gone-there.txt' });
  s = await waitFor((w) => w.conflict?.state === 'oneSided' && w.conflict.title?.startsWith('Changed'));
  check(s.conflict.title === 'Changed in main, deleted in feature.', `a file the other side deleted says so (${s.conflict?.title})`);
  check(JSON.stringify(s.conflict.choices) === JSON.stringify(['Keep file', 'Delete file']), `and offers to keep or delete it (${JSON.stringify(s.conflict.choices)})`);
  await shot('conflicts-6-deleted-by-them.png');
  await send({ cmd: 'conflict', op: 'keep' });
  s = await waitFor((w) => w.conflict?.state === 'resolved' && w.gitInfo.conflicts === 2);
  check(read('src/gone-there.txt') === 'changed here\n' && !unmerged().includes('src/gone-there.txt'), 'kept, it stays as it was changed here');
  await send({ cmd: 'git_open', path: 'src/gone-here.txt' });
  s = await waitFor((w) => w.conflict?.title?.startsWith('Deleted'));
  check(s.conflict.title === 'Deleted in main, changed in feature.', `the other way round is told apart (${s.conflict?.title})`);
  await send({ cmd: 'conflict', op: 'delete' });
  s = await waitFor((w) => w.gitInfo.conflicts === 1);
  check(!fs.existsSync(path.join(repo, 'src/gone-here.txt')) && !unmerged().includes('src/gone-here.txt'), 'deleted, it is gone and resolved');

  // The binary file: one side, whole.
  await send({ cmd: 'git_open', path: 'logo.bin' });
  s = await waitFor((w) => w.conflict?.state === 'notText');
  await send({ cmd: 'conflict', op: 'incoming' });
  s = await waitFor((w) => w.gitInfo.conflicts === 0);
  check(fs.readFileSync(path.join(repo, 'logo.bin')).equals(Buffer.from([0, 9, 9, 9])), 'Use incoming file takes the other branch\'s whole file');
  check(s.gitInfo.conflicts === 0 && s.gitInfo.stopped === 'Merging feature into main' && s.gitInfo.goOn === 'Finish merge', `with nothing left to resolve, the merge can be finished (${info(s)})`);
  await shot('conflicts-7-ready-to-finish.png');
  await send({ cmd: 'git', op: 'go_on' });
  s = await waitFor((w) => w.gitInfo.done || w.gitInfo.error);
  check(s.gitInfo.done === 'The merge is finished.', `Finish merge commits it (${s.gitInfo.done ?? s.gitInfo.error})`);
  s = await waitFor((w) => w.gitInfo.stopped === null && w.gitRows.length === 0);
  check(s.gitInfo.stopped === null && s.gitRows.length === 0 && git('log', '--format=%s', '-1').trim() === "Merge branch 'feature'", `and the panel is back to normal (${info(s)})`);

  // A file that only changed still shows its changes, staged and not.
  write(repo, 'README.md', '# Repo, edited again\n');
  s = await waitFor((w) => w.gitRows.includes('README.md'));
  await send({ cmd: 'git_open', path: 'README.md' });
  s = await waitFor((w) => w.activePatch?.includes('+# Repo, edited again'));
  check(s.tabs.includes('diff:README.md') && s.activePatch?.includes('+# Repo, edited again'), 'a file that only changed opens its diff, as before');
  await send({ cmd: 'git', op: 'stage', value: 'README.md' });
  await waitFor((w) => w.gitRows.includes('README.md (staged)'));
  await send({ cmd: 'git_open', path: 'README.md', staged: true });
  s = await waitFor((w) => w.activePatch?.includes('+# Repo, edited again'));
  check(s.activePatch?.includes('+# Repo, edited again'), 'and its staged changes');
  git('reset', '-q', '--hard');

  // ---------- a rebase: the sides are the other way round ----------
  // From before the merge, a branch that changes a line the merge changed too.
  git('switch', '-q', '-c', 'topic', 'HEAD~1');
  write(repo, 'src/app.txt', lines('two OURS', 'nine TOPIC'));
  git('commit', '-q', '-am', 'Topic change');
  check(stops('rebase', 'main'), 'git rebase stops on a conflict');
  s = await waitFor((w) => w.gitInfo.stopped?.startsWith('Rebasing'));
  check(s.gitInfo.stopped === 'Rebasing topic onto main (commit 1 of 1)' && s.gitInfo.conflicts === 1, `the panel says what is being replayed onto what (${info(s)})`);
  check(s.branch.label === 'Rebasing topic', `the branch button names the branch, not a detached commit (${s.branch.label})`);
  await send({ cmd: 'git', op: 'view_conflicts' });
  s = await waitFor((w) => w.conflict?.state === 'marked' && w.conflict.headline?.startsWith('Rebasing'));
  check(
    s.conflict.explain?.startsWith('Current change is main with your commits replayed so far. Incoming change is your own commit') && s.conflict.explain.includes('“Topic change”'),
    `in a rebase, current is the branch replayed onto and incoming is your own commit (${s.conflict?.explain})`,
  );
  check(s.conflict.conflicts[0].current === 'HEAD' && s.conflict.conflicts[0].incoming.includes('Topic change'), `as the markers have it (${JSON.stringify(s.conflict.conflicts)})`);
  check(read('src/app.txt').includes('<<<<<<< HEAD\nnine OURS\nnine THEIRS\n=======\nnine TOPIC\n>>>>>>>'), 'main\'s lines come first in the file, as the current side');
  await shot('conflicts-8-rebase.png');
  await send({ cmd: 'git', op: 'abort' });
  s = await waitFor((w) => w.gitInfo.done || w.gitInfo.error);
  check(s.gitInfo.done === 'The rebase was aborted. Your branch is as it was before.', `Abort rebase gives it up (${s.gitInfo.done ?? s.gitInfo.error})`);
  s = await waitFor((w) => w.gitInfo.stopped === null && w.branch.label === 'topic');
  check(s.gitInfo.stopped === null && s.branch.label === 'topic' && read('src/app.txt') === lines('two OURS', 'nine TOPIC'), 'and the branch is as it was');
  s = await waitFor((w) => w.conflict?.state === 'resolved');
  check(s.conflict?.state === 'resolved', `its open conflict follows (${s.conflict?.state})`);

  // ---------- a cherry-pick ----------
  git('switch', '-q', 'main');
  check(stops('cherry-pick', 'topic'), 'git cherry-pick stops on a conflict');
  s = await waitFor((w) => w.gitInfo.stopped?.startsWith('Cherry-picking'));
  check(/^Cherry-picking [0-9a-f]{7} onto main$/.test(s.gitInfo.stopped) && s.gitInfo.conflicts === 1, `a cherry-pick that stops is named too (${info(s)})`);
  await send({ cmd: 'git', op: 'abort' });
  s = await waitFor((w) => w.gitInfo.stopped === null && w.gitInfo.done);
  check(s.gitInfo.stopped === null, 'and can be given up');
  s = await waitFor((w) => w.conflict?.state === 'resolved');
  check(s.conflict?.state === 'resolved', `the conflict tab left open from the rebase follows this one too (${s.conflict?.state}, ${s.conflict?.headline})`);

  // ---------- a push the remote rejects, and the pull that conflicts ----------
  write(other, 'README.md', '# Repo, from elsewhere\n');
  gitIn(other, 'commit', '-q', '-am', 'From elsewhere');
  gitIn(other, 'push', '-q');
  write(repo, 'README.md', '# Repo, from here\n');
  git('commit', '-q', '-am', 'From here');
  await waitFor((w) => w.gitInfo.ahead >= 1);
  await send({ cmd: 'git', op: 'push' });
  s = await waitFor((w) => w.gitInfo.error || w.gitInfo.done, 15000);
  check(s.gitInfo.why === 'remoteAhead', `a push the remote rejects is told apart from a conflict (${s.gitInfo.why})`);
  check(s.gitInfo.error === "Push rejected: origin/main has commits you don't have yet. Pull them in, then push again.", `and says what to do (${s.gitInfo.error})`);
  check(s.gitInfo.output?.includes('[rejected]') && !s.gitInfo.outputShown, 'git\'s own words are kept, folded away');
  check(git('log', '--format=%s', '-1').trim() === 'From here' && s.gitInfo.stopped === null, 'nothing was forced, and no merge was started');
  await send({ cmd: 'git', op: 'output' });
  s = await waitFor((w) => w.gitInfo.outputShown);
  await shot('conflicts-9-push-rejected.png');

  await send({ cmd: 'git', op: 'pull' });
  s = await waitFor((w) => w.gitInfo.error || w.gitInfo.done, 15000);
  check(s.gitInfo.why === 'conflicts' && s.gitInfo.error === 'The pull from origin/main stopped: 1 file has conflicts. Resolve them, then finish the merge.', `the pull stops on the conflict and says so (${s.gitInfo.error})`);
  check(s.gitInfo.output?.includes('CONFLICT (content)'), 'with git\'s output to unfold');
  s = await waitFor((w) => w.gitInfo.conflicts === 1 && w.gitInfo.stopped);
  check(s.gitInfo.stopped === 'Merging origin/main into main', `the merge it started is under way (${info(s)})`);
  await shot('conflicts-10-pull-stopped.png');
  await send({ cmd: 'git', op: 'push' });
  s = await waitFor((w) => w.gitInfo.error?.startsWith("Can't push"), 15000);
  check(s.gitInfo.why === 'conflicts' && s.gitInfo.error === "Can't push yet: 1 file has conflicts left from the merge. Resolve them first.", `pushing now says the merge comes first, not to pull again (${s.gitInfo.error})`);
  await send({ cmd: 'git', op: 'view_conflicts' });
  s = await waitFor((w) => w.conflict?.state === 'marked' && w.tabs.includes('conflict:README.md'));
  check(s.conflict.explain === 'Current change is main, where you are. Incoming change is origin/main, being merged in.', `the pulled side is named after the remote branch (${s.conflict?.explain})`);
  await send({ cmd: 'conflict', op: 'choose', index: 0, value: 'incoming' });
  await send({ cmd: 'conflict', op: 'save' });
  await waitFor((w) => w.conflict?.state === 'unmarked');
  await send({ cmd: 'conflict', op: 'keep' });
  s = await waitFor((w) => w.gitInfo.conflicts === 0 && w.gitInfo.goOn);
  check(read('README.md') === '# Repo, from elsewhere\n' && s.gitInfo.goOn === 'Finish merge', `resolved in Tern, the pull's merge can be finished (${info(s)})`);
  await send({ cmd: 'git', op: 'go_on' });
  s = await waitFor((w) => w.gitInfo.done || w.gitInfo.error);
  check(s.gitInfo.done === 'The merge is finished.', `Finish merge (${s.gitInfo.done ?? s.gitInfo.error})`);
  await waitFor((w) => w.gitInfo.stopped === null && w.gitInfo.ahead >= 1);
  await send({ cmd: 'git', op: 'push' });
  s = await waitFor((w) => w.gitInfo.done?.startsWith('Pushed') || w.gitInfo.error, 15000);
  check(s.gitInfo.done === 'Pushed to origin/main.', `and the push goes through (${s.gitInfo.done ?? s.gitInfo.error})`);

  // ---------- a failure that is neither ----------
  git('remote', 'set-url', 'origin', path.join(work, 'gone.git'));
  write(repo, 'README.md', '# Repo, once more\n');
  git('commit', '-q', '-am', 'Once more');
  await waitFor((w) => w.gitInfo.ahead >= 1);
  await send({ cmd: 'git', op: 'push' });
  s = await waitFor((w) => w.gitInfo.error, 15000);
  check(s.gitInfo.why === 'other' && s.gitInfo.error.includes('gone.git'), `a remote that isn't there is called neither a conflict nor a rejection (${s.gitInfo.why}: ${s.gitInfo.error})`);
  check(s.gitInfo.stopped === null && s.gitInfo.conflicts === 0, 'and the repository is left alone');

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
