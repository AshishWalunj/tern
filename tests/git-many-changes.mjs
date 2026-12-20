// Checks the Git panel with 3,000 changed files through the control socket (TERN_TEST=1), for issue #88: Changes
// builds only the rows on screen, as a list and as a tree, so drawing the window takes as long as with no changes
// (it took 25 ms per 2,000 files, for every line a terminal printed); and the rows still scroll, open their file,
// fold, stage and revert a folder. Then the same in a workspace, where each repository is a block of one list.
// Build first: cargo build --features test-support   Usage: node tests/git-many-changes.mjs [binary]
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
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-git-many-'));
const repo = path.join(work, 'big');
const small = path.join(work, 'small');
const ud = path.join(work, 'ud');
for (const d of [ud, repo, small]) fs.mkdirSync(d);

const FOLDERS = 30;
const PER_FOLDER = 100;
const FILES = FOLDERS * PER_FOLDER;
const two = (n) => String(n).padStart(2, '0');
const name = (i) => `src/mod${two(Math.floor(i / PER_FOLDER))}/file${two(i % PER_FOLDER)}.ts`;
const gitIn = (dir, ...args) => execFileSync('git', ['-C', dir, '-c', 'user.email=t@t', '-c', 'user.name=T', ...args], { encoding: 'utf8', maxBuffer: 1 << 26 });
gitIn(repo, 'init', '-q', '-b', 'main');
for (let f = 0; f < FOLDERS; f++) fs.mkdirSync(path.join(repo, 'src', `mod${two(f)}`), { recursive: true });
for (let i = 0; i < FILES; i++) fs.writeFileSync(path.join(repo, name(i)), `export const v${i} = ${i};\n`);
gitIn(repo, 'add', '.');
gitIn(repo, 'commit', '-q', '-m', 'First');
for (let i = 0; i < FILES; i++) fs.appendFileSync(path.join(repo, name(i)), `// changed ${i}\n`);
gitIn(small, 'init', '-q', '-b', 'main');
fs.writeFileSync(path.join(small, 'README.md'), '# Small\n');
gitIn(small, 'add', '.');
gitIn(small, 'commit', '-q', '-m', 'First');
fs.appendFileSync(path.join(small, 'README.md'), 'changed\n');

// The Git panel is 320 wide, right of the 220-wide project list and its 5-wide divider; the window is 1400 by 880.
const layout = { panel: 'git', panelWidth: 320, railWidth: 220, editorFraction: 0.5 };
const PANEL = { left: 225, right: 545, bottom: 880 };
const ROW_H = 26;
const terms = [{ id: 't1', cwd: repo, group: 'ga' }, { id: 't2', cwd: small, group: 'gb' }];
const groups = [{ id: 'ga', name: 'big', section: 'sx' }, { id: 'gb', name: 'small', section: 'sx' }];
const sections = [{ id: 'sx', name: 'Both' }];
fs.writeFileSync(path.join(ud, 'state.json'), JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'many', folder: repo, terminals: terms, groups, sections, activeTerminalId: 't1', openFiles: [], layout }] }));
fs.writeFileSync(path.join(ud, 'settings.json'), JSON.stringify({ terminalList: { workspaces: false } }));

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
  const waitFor = async (pred, ms = 10000) => {
    const t0 = Date.now();
    let s;
    while (Date.now() - t0 < ms) {
      s = await state();
      if (pred(s)) return s;
      await sleep(100);
    }
    return s;
  };
  // Draws the window as it is now (a key event with no key does, before it is sent), whether or not other
  // windows cover it, and says which rows of Changes that built.
  const draw = () => send({ cmd: 'key', key: 'modifiers' });
  const drawn = async () => {
    await draw();
    return (await state()).gitInfo.drawn ?? [];
  };
  // How long drawing the window takes: the middle of 40 draws, in milliseconds.
  const frame = async () => {
    const times = [];
    for (let i = 0; i < 40; i++) {
      const t0 = performance.now();
      await draw();
      times.push(performance.now() - t0);
    }
    return times.sort((a, b) => a - b)[20];
  };
  // How much longer drawing the window takes with the Git panel than without it. With a row built for each
  // file it was 12 ms per 1,000 files; a few rows on screen cost well under 1 ms.
  const MOST = 6;
  const panelCost = async () => {
    const open = await frame();
    await send({ cmd: 'action', name: 'toggle_git' });
    const closed = await frame();
    await send({ cmd: 'action', name: 'toggle_git' });
    await draw();
    return { ms: open - closed, text: `${open.toFixed(2)} ms, ${closed.toFixed(2)} ms with the panel closed` };
  };
  const shot = async (file) => send({ cmd: 'screenshot', path: path.join(shots, file) });
  const inPanel = { x: (PANEL.left + PANEL.right) / 2, y: 600 };
  const scroll = async (lines) => {
    await send({ cmd: 'mouse', kind: 'scroll', ...inPanel, lines });
    await draw();
  };

  // ---------- a project's panel: one list ----------
  let s = await waitFor((w) => w.gitCount === FILES);
  check(s.gitCount === FILES && s.gitRows.length === FILES, `the panel counts and lists every changed file (${s.gitCount}, ${s.gitRows.length} rows)`);
  check(s.gitRows[0] === name(0) && s.gitRows[FILES - 1] === name(FILES - 1), `in path order (${s.gitRows[0]} … ${s.gitRows[FILES - 1]})`);
  let rows = await drawn();
  check(rows[0] === 0 && rows[1] > 10 && rows[1] < 60, `of ${FILES} rows, only the ones on screen are built (${rows})`);
  await shot('git-many-1-list.png');

  let cost = await panelCost();
  check(cost.ms < MOST, `drawing the window with ${FILES} changed files listed takes ${cost.text}`);

  // Scrolled: other rows are built, and the last one ends where the list does.
  await scroll(-40);
  rows = await drawn();
  check(rows[0] > 10 && rows[1] - rows[0] < 60, `scrolled down, the rows on screen now are built (${rows})`);
  await scroll(-100000);
  rows = await drawn();
  check(rows[1] === FILES && rows[1] - rows[0] < 60, `at the end, the last rows are built (${rows})`);
  await shot('git-many-2-list-end.png');
  // The list ends 16 above the panel's foot: a click in the third row from the end opens that file.
  const third = FILES - 3;
  await send({ cmd: 'mouse', x: inPanel.x, y: PANEL.bottom - 16 - 2.5 * ROW_H });
  s = await waitFor((w) => w.tabs.length > 0);
  const expected = `diff:${path.basename(name(third))}`;
  check(s.tabs.join() === expected && s.activePatch?.includes(`// changed ${third}`), `a click on a row far down opens that file's changes (${s.tabs}, expected ${expected})`);
  await scroll(100000);
  rows = await drawn();
  check(rows[0] === 0, `and back at the top (${rows})`);

  // ---------- as a tree ----------
  await send({ cmd: 'git', op: 'tree', value: true });
  s = await state();
  check(s.gitRows.length === 1 + FOLDERS + FILES && s.gitRows[0] === 'src/' && s.gitRows[1] === '  mod00/' && s.gitRows[2] === '    file00.ts', `the tree has a row for each folder and file (${s.gitRows.length}: ${s.gitRows.slice(0, 3).join(' | ')})`);
  rows = await drawn();
  check(rows[0] === 0 && rows[1] < 60, `of which only the ones on screen are built (${rows})`);
  cost = await panelCost();
  check(cost.ms < MOST, `drawing the window with the tree takes ${cost.text}`);
  await send({ cmd: 'git', op: 'dir', value: 'src/mod00' });
  s = await state();
  check(s.gitRows.length === 1 + FOLDERS + FILES - PER_FOLDER && s.gitRows[2] === '  mod01/', `a folded folder's files leave the tree (${s.gitRows.length} rows, then ${s.gitRows[2]})`);
  await shot('git-many-3-tree.png');

  // A folder's buttons act on its files, found when they are clicked. The tree's rows start 236 down, under the
  // title bar, the panel's header, its tabs, the commit box and "Changes"; mod00 is the second row, and its stage
  // button is at its right end.
  const firstRow = 236;
  const rowY = (n) => firstRow + n * ROW_H + ROW_H / 2;
  const stageX = PANEL.right - 6 - 11;
  await send({ cmd: 'mouse', kind: 'move', x: stageX, y: rowY(1) });
  await shot('git-many-4-folder-hover.png');
  await send({ cmd: 'mouse', x: stageX, y: rowY(1) });
  const stagedIn = (w) => w.gitRows.filter((r) => r.endsWith('(staged)')).length;
  await send({ cmd: 'git', op: 'dir', value: 'src/mod00' });
  s = await waitFor((w) => stagedIn(w) === PER_FOLDER);
  check(stagedIn(s) === PER_FOLDER && s.gitRows[2] === '    file00.ts (staged)' && s.gitRows[2 + PER_FOLDER + 1] === '    file00.ts', `a folder's + stages its ${PER_FOLDER} files and no others (${stagedIn(s)} staged)`);
  await send({ cmd: 'git', op: 'discard_dir', value: 'src/mod01' });
  s = await waitFor((w) => w.gitCount === FILES - PER_FOLDER);
  check(s.gitCount === FILES - PER_FOLDER && !s.gitRows.includes('  mod01/') && gitIn(repo, 'status', '--porcelain', 'src/mod01').trim() === '', `reverting a folder reverts its ${PER_FOLDER} files (${s.gitCount} left)`);

  // A file that changes while the list is long is still picked up.
  fs.writeFileSync(path.join(repo, 'src/mod01/file00.ts'), 'export const again = 1;\n');
  s = await waitFor((w) => w.gitCount === FILES - PER_FOLDER + 1);
  check(s.gitCount === FILES - PER_FOLDER + 1 && s.gitRows[2 + PER_FOLDER] === '  mod01/' && s.gitRows[3 + PER_FOLDER] === '    file00.ts', `a change made meanwhile joins the list (${s.gitCount}: ${s.gitRows.slice(2 + PER_FOLDER, 4 + PER_FOLDER).join(' | ')})`);

  // ---------- a workspace: each repository is a block, and the panel scrolls them all ----------
  await send({ cmd: 'settings', op: 'workspaces', value: 'on' });
  await send({ cmd: 'project', op: 'select_section', section: 0 });
  s = await waitFor((w) => w.repos.workspace === 'Both' && w.repos.repos.every((r) => r.count !== null));
  const [big, other] = s.repos.repos;
  check(s.repos.repos.length === 2 && big.name === 'big' && big.count === FILES - PER_FOLDER + 1 && other.count === 1, `the workspace lists both repositories (${s.repos.repos.map((r) => `${r.name}: ${r.count}`).join(', ')})`);
  await draw();
  s = await state();
  const bigDrawn = s.repos.repos[0].info.drawn ?? [];
  check(bigDrawn[0] === 0 && bigDrawn[1] > 10 && bigDrawn[1] < 60, `the large repository's block builds only its rows on screen (${bigDrawn})`);
  cost = await panelCost();
  check(cost.ms < MOST, `drawing the window with the workspace's blocks takes ${cost.text}`);
  await shot('git-many-5-workspace.png');
  // Scrolled past the large block, the small repository under it is reached and none of the large one's rows are built.
  await scroll(-100000);
  s = await state();
  const [bigEnd, smallEnd] = s.repos.repos.map((r) => r.info.drawn ?? []);
  check(bigEnd[1] - bigEnd[0] < 60 && smallEnd.join() === '0,1', `at the end the small repository's row is built, with the large one's last (${bigEnd} and ${smallEnd})`);
  await shot('git-many-6-workspace-end.png');

  await send({ cmd: 'quit' });
  close();
} catch (e) {
  console.error(e);
  failures.push(String(e));
} finally {
  child.kill();
  // A git status of 3,000 files may still be writing as Tern goes.
  if (!process.env.TERN_KEEP) fs.rmSync(work, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
}
console.log(failures.length ? `\n${failures.length} check(s) failed` : '\nAll checks passed');
process.exit(failures.length ? 1 : 0);
