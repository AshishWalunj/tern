// Checks the editor's file tabs through the control socket (TERN_TEST=1), with real drags and clicks: a tab dragged
// onto the terminal types its file's path, and each item of a tab's right-click menu works on the tab that was
// clicked, not the active one, also when tabs open or close while the menu is open. When two projects with different
// unsaved edits to one file are joined, each of its two tabs is closed and saved as itself. Your clipboard's text is
// put back afterwards. The shell is zsh without your own config (ZDOTDIR is a throwaway folder).
// Build first: cargo build --features test-support   Usage: node tests/filetabs.mjs [binary]
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const bin = process.argv[2] ?? path.join(root, 'target/debug/tern');
const shots = process.env.TERN_SHOTS ?? os.tmpdir();
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-filetabs-'));
const proj = path.join(work, 'proj');
const ud = path.join(work, 'ud');
const zdot = path.join(work, 'zdot');
for (const d of [path.join(proj, 'src'), path.join(proj, 'web'), ud, zdot]) fs.mkdirSync(d, { recursive: true });
const at = (f) => path.join(proj, f);
const write = (f, text) => fs.writeFileSync(at(f), text);
write('src/app.ts', 'app\n');
write('my notes (1).md', 'notes\n');
for (const n of ['one', 'two', 'six']) write(`${n}.txt`, `${n}\n`);
write('gone.ts', 'gone\n');
write('web/page.ts', 'page\n');
fs.writeFileSync(path.join(work, 'outside.txt'), 'outside\n');
const git = (...args) => execFileSync('git', ['-C', proj, '-c', 'user.name=Ada', '-c', 'user.email=ada@example.com', ...args]);
git('init', '-q', '-b', 'main');
fs.appendFileSync(at('.git/info/exclude'), 'web/\n');
git('add', '.');
git('commit', '-q', '-m', 'First commit');
const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.5 };
// A second project, a repository in a folder of the first, both in one section: with workspaces on they share an editor.
execFileSync('git', ['-C', at('web'), 'init', '-q', '-b', 'main']);
const terminals = [{ id: 't1', cwd: proj, group: 'g1' }, { id: 't2', cwd: at('web'), project: at('web'), group: 'g2' }];
const groups = [{ id: 'g1', name: 'proj', section: 's1' }, { id: 'g2', name: 'web', section: 's1' }];
const sections = [{ id: 's1', name: 'shop' }];
fs.writeFileSync(path.join(ud, 'state.json'), JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'filetabs', folder: proj, terminals, groups, sections, activeTerminalId: 't1', openFiles: [], layout }] }));
fs.writeFileSync(path.join(ud, 'settings.json'), JSON.stringify({ terminalList: { workspaces: false } }));

// Window coordinates (logical pixels) of the default 1400×880 window with this layout and no side panel.
const TABS = { x: 812, y: 58 };
const TERM = { x: 500, y: 400 };
// Where each menu item is below the click, with and without the items that need a path.
const ITEM = { finder: 14, files: 36, copy: 65, copyRelative: 88, close: 117, onlyClose: 14 };

const failures = [];
const check = (ok, what) => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`);
  if (!ok) failures.push(what);
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const savedClipboard = execFileSync('pbpaste', { encoding: 'utf8' });
const copyText = (text) => execFileSync('pbcopy', { input: text });
const pasted = () => execFileSync('pbpaste', { encoding: 'utf8' });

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

const child = spawn(bin, [], { env: { ...process.env, TERN_USER_DATA: ud, TERN_TEST: '1', ZDOTDIR: zdot, SHELL: '/bin/zsh' }, stdio: 'ignore' });
try {
  const { send, close } = await connect();
  const full = () => send({ cmd: 'state' });
  const state = async () => (await full()).workspaces[0];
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
  const shot = async (name) => {
    await sleep(300);
    await send({ cmd: 'screenshot', path: path.join(shots, name) });
  };
  const open = async (file) => {
    await send({ cmd: 'open', path: file });
    await waitFor((w) => w.tabs.includes(path.basename(file)));
  };
  const closeAll = async () => {
    for (let s = await state(); s.tabs.length; ) {
      const n = s.tabs.length;
      await menu(s.tabs, 0, 'close');
      s = await waitFor((w) => w.tabs.length < n);
      if (s.tabs.length === n) throw new Error(`Close tab did not close ${s.tabs[0]}`);
    }
  };
  // The middle of tab `i`: its name and what follows it (a diff's "changes", the folder of two files with one name) in
  // the tab bar's 12.5 px text.
  const tabX = (tabs, i) => {
    const twice = (t) => tabs.filter((other) => other === t).length > 1;
    const width = (t) => 47 + 6 * t.replace('diff:', '').length + (t.startsWith('diff:') ? 54 : twice(t) ? 24 : 0);
    return TABS.x + tabs.slice(0, i).reduce((x, t) => x + width(t), 0) + width(tabs[i]) / 2;
  };
  // Pointer input draws the window first. The second one draws the open menu, which a window behind others may not have
  // done by itself yet: until then focus is not in the editor, and close_tab would close the terminal.
  const rightClick = async (tabs, i) => {
    await send({ cmd: 'mouse', x: tabX(tabs, i), y: TABS.y, button: 'right' });
    await send({ cmd: 'mouse', kind: 'move', x: tabX(tabs, i), y: TABS.y });
  };
  const pick = async (tabs, i, item) => {
    await send({ cmd: 'mouse', x: tabX(tabs, i) + 37, y: TABS.y + ITEM[item] });
    await sleep(100);
  };
  const menu = async (tabs, i, item) => {
    await rightClick(tabs, i);
    await pick(tabs, i, item);
  };
  const dragToTerminal = (tabs, i) => send({ cmd: 'mouse', kind: 'drag', x: tabX(tabs, i), y: TABS.y, to_x: TERM.x, to_y: TERM.y });
  const typed = (s) => s.terminals[0].screen.replace(/\n/g, '');
  const clearLine = async () => {
    await send({ cmd: 'type', text: '\u0015' });
    await waitFor((w) => !typed(w).includes(proj));
  };

  await waitFor((w) => w.terminals[0].screen.trim().length > 0);
  await open(at('src/app.ts'));
  await open(at('my notes (1).md'));
  let s = await state();
  check(s.tabs.join() === 'app.ts,my notes (1).md' && s.activeText === 'notes\n', `two files are open, the second active (${s.tabs})`);

  // Dragging a tab onto the terminal types its path, escaped for the shell, as a file from the Files panel is.
  await send({ cmd: 'mouse', kind: 'drag', x: tabX(s.tabs, 1), y: TABS.y, to_x: TERM.x, to_y: TERM.y, hold: true });
  await shot('filetabs-1-drag.png');
  await send({ cmd: 'mouse', kind: 'release', x: TERM.x, y: TERM.y });
  const escaped = `${proj}/my\\ notes\\ \\(1\\).md`;
  s = await waitFor((w) => typed(w).includes(escaped));
  check(typed(s).includes(escaped), `dragging a tab onto the terminal types its escaped path (${typed(s)})`);
  await clearLine();
  await dragToTerminal(s.tabs, 0);
  s = await waitFor((w) => typed(w).includes(at('src/app.ts')));
  check(typed(s).includes(at('src/app.ts')) && s.activeText === 'notes\n' && s.tabs.length === 2, `so does one that isn't active, which stays so (${typed(s)})`);
  await clearLine();

  // The menu works on the tab right-clicked, and leaves the active one as it is.
  await rightClick(s.tabs, 0);
  await shot('filetabs-2-menu.png');
  s = await state();
  check(s.activeText === 'notes\n', 'a right-click on another tab leaves the active one active');
  copyText('');
  await pick(s.tabs, 0, 'copy');
  check(pasted() === at('src/app.ts'), `Copy path copies that tab's full path (${pasted()})`);
  await menu(s.tabs, 0, 'copyRelative');
  check(pasted() === 'src/app.ts', `Copy relative path copies its path in the project (${pasted()})`);
  s = await state();
  check(s.activeText === 'notes\n' && s.panel === null, 'the active tab is still the same one');

  await menu(s.tabs, 0, 'files');
  s = await waitFor((w) => w.files.includes('  app.ts'));
  check(
    s.panel === 'files' && s.selected === at('src/app.ts') && s.files.includes('  app.ts') && s.activeText === 'notes\n',
    `Show in Files opens the panel with the file selected, its folder unfolded (${s.panel}, ${s.selected}, ${s.files})`,
  );
  await shot('filetabs-3-in-files.png');
  await send({ cmd: 'action', name: 'toggle_files' });
  s = await waitFor((w) => w.panel === null);

  await menu(s.tabs, 0, 'close');
  s = await waitFor((w) => w.tabs.length === 1);
  check(s.tabs.join() === 'my notes (1).md' && s.activeText === 'notes\n', `Close tab closes that tab, not the active one (${s.tabs})`);

  // A file outside the project has no path in it, and no row in the file browser: those two are off.
  await open(path.join(work, 'outside.txt'));
  s = await state();
  copyText('unchanged');
  await rightClick(s.tabs, 1);
  await shot('filetabs-4-outside.png');
  await pick(s.tabs, 1, 'copyRelative');
  await send({ cmd: 'key', key: 'escape' });
  await menu(s.tabs, 1, 'files');
  await send({ cmd: 'key', key: 'escape' });
  s = await state();
  check(pasted() === 'unchanged' && s.panel === null, `a file outside the project has no relative path to copy and isn't shown in Files (${pasted()}, ${s.panel})`);
  await menu(s.tabs, 1, 'copy');
  check(pasted() === path.join(work, 'outside.txt'), `its full path can still be copied (${pasted()})`);
  await closeAll();

  // Tabs close while the menu is open: the three tabs are as wide as each other, so the menu stays up over the one
  // that takes the place of the tab it was opened on. Its items still mean that tab, and nothing once it is closed.
  for (const n of ['one', 'two', 'six']) await open(at(`${n}.txt`));
  s = await state();
  const three = s.tabs;
  await send({ cmd: 'mouse', x: tabX(three, 0), y: TABS.y });
  await waitFor((w) => w.activeText === 'one\n');
  await rightClick(three, 1);
  await send({ cmd: 'action', name: 'close_tab' });
  s = await waitFor((w) => w.tabs.length === 2);
  check(s.tabs.join() === 'two.txt,six.txt', `the first tab closed while the second's menu was open (${s.tabs})`);
  await pick(three, 1, 'copy');
  check(pasted() === at('two.txt'), `the menu still copies the path of the tab it was opened on (${pasted()})`);
  await closeAll();
  for (const n of ['one', 'two', 'six']) await open(at(`${n}.txt`));
  await send({ cmd: 'mouse', x: tabX(three, 1), y: TABS.y });
  await waitFor((w) => w.activeText === 'two\n');
  await rightClick(three, 1);
  await send({ cmd: 'action', name: 'close_tab' });
  await waitFor((w) => w.tabs.length === 2);
  await pick(three, 1, 'close');
  s = await state();
  check(s.tabs.join() === 'one.txt,six.txt', `Close tab does nothing once its tab is closed (${s.tabs})`);
  await closeAll();

  // Close tab on a file with unsaved changes asks first, also with a diff of the same file open before it.
  write('src/app.ts', 'app, changed\n');
  s = await waitFor((w) => w.gitCount === 1);
  await send({ cmd: 'git_open', path: 'src/app.ts' });
  await open(at('src/app.ts'));
  await send({ cmd: 'editor_set', text: 'edited\n' });
  await open(at('one.txt'));
  s = await state();
  check(s.tabs.join() === 'diff:app.ts,app.ts,one.txt', `a diff, its file and another are open (${s.tabs})`);
  await menu(s.tabs, 1, 'close');
  let all = await full();
  check(all.prompt?.message === 'Save changes to app.ts?', `closing an edited file asks first (${JSON.stringify(all.prompt)})`);
  await send({ cmd: 'prompt', answer: 'Cancel' });
  await sleep(200);
  s = await state();
  check(s.tabs.length === 3 && s.activeText === 'one\n', `Cancel keeps it open (${s.tabs})`);
  await menu(s.tabs, 1, 'close');
  await send({ cmd: 'prompt', answer: "Don't save" });
  s = await waitFor((w) => w.tabs.length === 2);
  check(s.tabs.join() === 'diff:app.ts,one.txt' && fs.readFileSync(at('src/app.ts'), 'utf8') === 'app, changed\n', `Don't save closes it, not its diff, and leaves the file as it was (${s.tabs})`);
  await send({ cmd: 'mouse', x: tabX(s.tabs, 0), y: TABS.y });
  await waitFor((w) => w.activePatch);
  await open(at('src/app.ts'));
  await send({ cmd: 'editor_set', text: 'edited\n' });
  s = await state();
  await menu(s.tabs, 1, 'close');
  await send({ cmd: 'prompt', answer: 'Save' });
  s = await waitFor((w) => w.tabs.length === 2);
  check(s.tabs.join() === 'diff:app.ts,one.txt' && fs.readFileSync(at('src/app.ts'), 'utf8') === 'edited\n', `Save writes it, then closes it (${s.tabs})`);

  // So does Replace, when another program changed the file meanwhile: it writes the file, not nothing.
  await send({ cmd: 'mouse', x: tabX(s.tabs, 0), y: TABS.y });
  await waitFor((w) => w.activePatch);
  await open(at('src/app.ts'));
  await send({ cmd: 'editor_set', text: 'mine\n' });
  write('src/app.ts', 'theirs\n');
  await send({ cmd: 'action', name: 'save' });
  all = await full();
  check(all.prompt?.message === 'app.ts changed on disk.', `saving over another program's change asks first (${JSON.stringify(all.prompt)})`);
  await send({ cmd: 'prompt', answer: 'Replace' });
  s = await waitFor((w) => !w.activeDirty, 2000);
  check(s.tabs.join() === 'diff:app.ts,app.ts,one.txt' && !s.activeDirty && fs.readFileSync(at('src/app.ts'), 'utf8') === 'mine\n', `Replace writes the edited text, with the file's diff open before it (${JSON.stringify(fs.readFileSync(at('src/app.ts'), 'utf8'))})`);

  // A diff's tab stands for its file.
  await dragToTerminal(s.tabs, 0);
  s = await waitFor((w) => typed(w).includes(at('src/app.ts')));
  check(typed(s).includes(at('src/app.ts')), `a diff's tab can be dragged onto the terminal too (${typed(s)})`);
  await clearLine();
  await menu(s.tabs, 0, 'copyRelative');
  check(pasted() === 'src/app.ts', `and has the same menu (${pasted()})`);
  await closeAll();

  // With no file to point to (an untitled file, or the diff of a deleted one) a tab isn't dragged, and its menu
  // only closes it.
  await send({ cmd: 'action', name: 'new_text_file' });
  fs.rmSync(at('gone.ts'));
  await waitFor((w) => w.gitCount === 2);
  await send({ cmd: 'git_open', path: 'gone.ts' });
  s = await waitFor((w) => w.tabs.length === 2);
  check(s.tabs.join() === 'Untitled-1,diff:gone.ts', `an untitled file and a deleted file's diff are open (${s.tabs})`);
  await dragToTerminal(s.tabs, 0);
  await dragToTerminal(s.tabs, 1);
  await sleep(300);
  s = await state();
  check(!/Untitled|gone/.test(typed(s)), `dragging them types nothing (${typed(s)})`);
  await rightClick(s.tabs, 0);
  await shot('filetabs-5-untitled.png');
  await pick(s.tabs, 0, 'onlyClose');
  s = await waitFor((w) => w.tabs.length === 1);
  check(s.tabs.join() === 'diff:gone.ts', `the untitled file's menu has only Close tab (${s.tabs})`);
  await menu(s.tabs, 0, 'onlyClose');
  s = await waitFor((w) => w.tabs.length === 0);
  check(s.tabs.length === 0, `and so does the deleted file's diff (${s.tabs})`);

  // In a workspace a path is relative to the project the file is in, also one inside another's folder.
  await send({ cmd: 'settings', op: 'workspaces', value: 'on' });
  await waitFor((w) => w.workspace === 'shop');
  await open(at('src/app.ts'));
  await open(at('web/page.ts'));
  s = await state();
  await menu(s.tabs, 0, 'copyRelative');
  const outer = pasted();
  await menu(s.tabs, 1, 'copyRelative');
  check(outer === 'src/app.ts' && pasted() === 'page.ts', `in a workspace, Copy relative path starts at the file's own project (${outer}, ${pasted()})`);
  await menu(s.tabs, 1, 'files');
  s = await waitFor((w) => w.panel === 'files' && w.files.includes('[web]') && w.selected === at('web/page.ts'));
  check(s.panel === 'files' && s.selected === at('web/page.ts') && s.files.at(-1) === '  page.ts', `and Show in Files selects it there (${s.selected}, ${s.files})`);
  await shot('filetabs-6-workspace.png');
  await send({ cmd: 'action', name: 'toggle_files' });
  await waitFor((w) => w.panel === null);
  await closeAll();

  // Two projects with different unsaved edits to one file are joined: it has two tabs, and each is closed and saved as
  // itself, though they have one path.
  await send({ cmd: 'settings', op: 'workspaces', value: 'off' });
  await waitFor((w) => w.workspace === null);
  const select = async (index) => {
    await send({ cmd: 'project', op: 'select', index });
    await waitFor((w) => w.projects[index]?.active);
  };
  const edit = async (text) => {
    await send({ cmd: 'open', path: at('src/app.ts') });
    await waitFor((w) => w.tabs.includes('app.ts') && w.activeText !== null);
    await send({ cmd: 'editor_set', text });
  };
  // The move draws the window, so that the keyboard is in the editor and close_tab doesn't close the terminal.
  const click = async (i, text) => {
    const x = tabX(['app.ts', 'app.ts'], i);
    await send({ cmd: 'mouse', x, y: TABS.y });
    await send({ cmd: 'mouse', kind: 'move', x, y: TABS.y });
    return waitFor((w) => w.activeText === text, 2000);
  };
  const onDisk = () => fs.readFileSync(at('src/app.ts'), 'utf8');
  // The second terminal's project gets an edit of its own, then that terminal moves into the first's project.
  const join = async () => {
    await send({ cmd: 'tab', op: 'move', index: 1, value: null });
    await waitFor((w) => w.projects.length === 2);
    await select(1);
    await edit('second\n');
    await select(0);
    await edit('first\n');
    await send({ cmd: 'tab', op: 'move', index: 1, value: 'g1' });
    return waitFor((w) => w.projects.length === 1 && w.tabs.length === 2);
  };
  write('src/app.ts', 'saved\n');
  s = await join();
  check(s.tabs.join() === 'app.ts,app.ts' && s.activeText === 'first\n' && s.activeDirty, `a file edited in two projects has two tabs once they are joined (${s.tabs}, ${JSON.stringify(s.activeText)})`);
  await shot('filetabs-7-two-tabs.png');
  s = await click(1, 'second\n');
  check(s.activeText === 'second\n', `the second has the other project's edits (${JSON.stringify(s.activeText)})`);
  await send({ cmd: 'action', name: 'close_tab' });
  await send({ cmd: 'prompt', answer: "Don't save" });
  s = await waitFor((w) => w.tabs.length === 1);
  check(s.tabs.length === 1 && s.activeText === 'first\n' && s.activeDirty && onDisk() === 'saved\n', `Don't save on the second closes it and keeps the first's edits (${s.tabs}, ${JSON.stringify(s.activeText)})`);

  s = await join();
  await menu(s.tabs, 1, 'close');
  await send({ cmd: 'prompt', answer: "Don't save" });
  s = await waitFor((w) => w.tabs.length === 1);
  check(s.tabs.length === 1 && s.activeText === 'first\n' && s.activeDirty, `so does Close tab in the second's menu (${s.tabs}, ${JSON.stringify(s.activeText)})`);

  await join();
  await click(1, 'second\n');
  write('src/app.ts', 'theirs\n');
  await send({ cmd: 'action', name: 'save' });
  all = await full();
  check(all.prompt?.message === 'app.ts changed on disk.', `saving the second over another program's change asks first (${JSON.stringify(all.prompt)})`);
  await send({ cmd: 'prompt', answer: 'Replace' });
  s = await waitFor((w) => !w.activeDirty, 2000);
  check(onDisk() === 'second\n' && s.activeText === 'second\n' && !s.activeDirty, `Replace writes the second's text (${JSON.stringify(onDisk())})`);

  await send({ cmd: 'editor_set', text: 'second, again\n' });
  s = await click(0, 'first\n');
  check(s.activeText === 'first\n' && s.activeDirty, `the first's edits are still there, unsaved (${JSON.stringify(s.activeText)})`);
  await menu(s.tabs, 1, 'close');
  await send({ cmd: 'prompt', answer: 'Save' });
  s = await waitFor((w) => w.tabs.length === 1);
  check(s.tabs.length === 1 && onDisk() === 'second, again\n' && s.activeText === 'first\n' && s.activeDirty, `Save writes the second's text and closes it, not the first (${JSON.stringify(onDisk())}, ${JSON.stringify(s.activeText)})`);

  await send({ cmd: 'quit' });
  close();
} catch (e) {
  console.error(e);
  failures.push(String(e));
} finally {
  child.kill();
  copyText(savedClipboard);
  if (!process.env.TERN_KEEP) fs.rmSync(work, { recursive: true, force: true });
}
console.log(failures.length ? `\n${failures.length} check(s) failed` : '\nAll checks passed');
process.exit(failures.length ? 1 : 0);
