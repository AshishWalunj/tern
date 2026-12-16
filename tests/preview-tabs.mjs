// Checks the preview tab with real clicks and keys: a click on a file in the Files panel shows it in one tab that the
// next file takes over; a double-click (on the file or its tab), an edit or a save makes it a normal tab. Also what
// opens a normal tab straight away, search results, each project's own preview, a restart and projects joined.
// Build first: cargo build --features test-support   Usage: node tests/preview-tabs.mjs [binary]
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const bin = process.argv[2] ?? path.join(root, 'target/debug/tern');
const shots = process.env.TERN_SHOTS ?? os.tmpdir();
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-preview-'));
const one = path.join(work, 'one');
const two = path.join(work, 'two');
const ud = path.join(work, 'ud');
for (const d of [path.join(one, 'lib'), path.join(one, 'many'), two, ud]) fs.mkdirSync(d, { recursive: true });
for (const f of ['a', 'b', 'c', 'd']) fs.writeFileSync(path.join(one, `${f}.ts`), `export const ${f} = 'text of ${f}';\n`);
fs.writeFileSync(path.join(one, 'lib/inner.ts'), '// inside lib\n');
for (let i = 0; i < 20; i++) fs.writeFileSync(path.join(one, 'many', `m${i}.ts`), `// number ${i}\n`);
for (const f of ['x', 'y']) fs.writeFileSync(path.join(two, `${f}.ts`), `// ${f}\n`);
const git = (...a) => execFileSync('git', ['-C', one, '-c', 'user.email=t@example.com', '-c', 'user.name=t', ...a]);
git('init', '-q', '-b', 'main');
git('add', '.');
git('commit', '-qm', 'start');
fs.appendFileSync(path.join(one, 'd.ts'), '// changed\n');
const layout = { panel: 'files', panelWidth: 280, railWidth: 220, editorFraction: 0.5 };
const stateFile = path.join(ud, 'state.json');
fs.writeFileSync(stateFile, JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{
  id: 'w', name: 'preview', folder: one, terminals: [{ id: 't1', cwd: one, group: 'g1' }, { id: 't2', cwd: two, group: 'g2' }],
  groups: [{ id: 'g1', name: 'one' }, { id: 'g2', name: 'two' }], activeTerminalId: 't1', openFiles: [], layout,
  projects: { g1: { panel: 'files' }, g2: { panel: 'files' } },
}] }));

// Window coordinates (logical pixels) of the default 1400×880 window with this layout.
const LIST_X = 300;
const ROW = (i) => 126 + 25 * i; // centre of row i of the file list
const TAB = (i) => ({ x: 966 + 68 * i, y: 57 }); // the name on editor tab i, when the names are as short as "a.ts"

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

let child, send, close;
const launch = async () => {
  child = spawn(bin, [], { env: { ...process.env, TERN_USER_DATA: ud, TERN_TEST: '1' }, stdio: 'ignore' });
  ({ send, close } = await connect());
};
const quit = async () => {
  const gone = new Promise((r) => child.once('exit', r));
  await send({ cmd: 'quit' });
  close();
  await gone;
};
const state = async () => (await send({ cmd: 'state' })).workspaces[0];
const waitFor = async (pred, ms = 6000) => {
  const t0 = Date.now();
  let s;
  while (Date.now() - t0 < ms) {
    s = await state();
    if (s && pred(s)) return s;
    await sleep(50);
  }
  return s;
};
// The editor's tabs as they look: the preview's name between asterisks.
const tabs = (s) => s.tabs.map((t) => (s.preview && path.basename(s.preview) === t ? `*${t}*` : t)).join(' ');
const expectTabs = async (want, what) => {
  const s = await waitFor((s) => tabs(s) === want, 3000);
  check(tabs(s) === want, `${what} (${tabs(s) || 'none'})`);
  return s;
};
const shot = async (name) => {
  await sleep(300);
  await send({ cmd: 'screenshot', path: path.join(shots, name) });
};
const click = (at) => send({ cmd: 'mouse', ...at });
// The second press of a double-click is a click of its own that says it is the second, as macOS sends it.
const doubleClick = async (at) => {
  await click(at);
  await click({ ...at, count: 2 });
};
const row = async (name) => {
  const i = (await state()).files.findIndex((f) => f.trim() === name);
  if (i < 0) throw new Error(`no ${name} in the file browser`);
  return { x: LIST_X, y: ROW(i) };
};
const open = (f) => send({ cmd: 'open', path: path.join(one, f) });
const saved = () => JSON.parse(fs.readFileSync(stateFile, 'utf8')).workspaces[0].projects ?? {};

try {
  await launch();
  let s = await waitFor((s) => s.files.includes('a.ts') && s.terminals.every((t) => t.screen.trim().length > 0));

  // The workflow of issue #41, in order.
  await click(await row('a.ts'));
  s = await expectTabs('*a.ts*', 'a click on a file opens it in the preview tab');
  check(s.activeText?.includes('text of a'), 'and shows its text');
  await click(await row('b.ts'));
  s = await expectTabs('*b.ts*', 'a click on another file replaces it');
  check(s.activeText?.includes('text of b') && s.selected === path.join(one, 'b.ts'), `with that file's text, and it is the one selected (${s.selected})`);
  await doubleClick(await row('b.ts'));
  await expectTabs('b.ts', 'a double-click on the file makes it a normal tab');
  await click(await row('c.ts'));
  await expectTabs('b.ts *c.ts*', 'the next file gets a preview tab beside it');
  await shot('preview-1-italic-and-upright.png');
  await click(await row('a.ts'));
  await expectTabs('b.ts *a.ts*', 'which the one after that replaces');

  // A file that has a tab is shown there, with no second tab, and the tab stays what it was.
  await click(await row('b.ts'));
  s = await waitFor((s) => s.activeText?.includes('text of b'));
  check(tabs(s) === 'b.ts *a.ts*' && s.activeText.includes('text of b'), `a click on a file with a normal tab shows that tab (${tabs(s)})`);
  await click(await row('a.ts'));
  s = await waitFor((s) => s.activeText?.includes('text of a'));
  check(tabs(s) === 'b.ts *a.ts*' && s.activeText.includes('text of a'), `and a click on the previewed file leaves it the preview (${tabs(s)})`);

  // The preview is replaced where it is, whichever tab is in front.
  await open('d.ts');
  await expectTabs('b.ts *a.ts* d.ts', 'a file from the tern command opens in a normal tab');
  await click(await row('c.ts'));
  await expectTabs('b.ts *c.ts* d.ts', 'a new preview takes the old one\'s place, not the place beside the tab in front');

  // A double-click on the tab; one click on it changes nothing.
  await click(TAB(1));
  await sleep(200);
  await expectTabs('b.ts *c.ts* d.ts', 'a click on the preview\'s tab leaves it a preview');
  await doubleClick(TAB(1));
  s = await expectTabs('b.ts c.ts d.ts', 'a double-click on it makes it a normal tab, in its place');
  check(s.activeText?.includes('text of c'), 'and it is the one shown');

  // Typing: an edited file is never replaced.
  await click(await row('a.ts'));
  await expectTabs('b.ts c.ts *a.ts* d.ts', 'a click previews again, beside the tab in front');
  await send({ cmd: 'key', key: 'enter' });
  s = await expectTabs('b.ts c.ts a.ts d.ts', 'typing in the preview makes it a normal tab');
  check(s.activeDirty && s.activeText === "\nexport const a = 'text of a';\n", `with the edit in it, unsaved (${JSON.stringify(s.activeText)})`);
  await click(await row('lib'));
  await waitFor((s) => s.files.includes('  inner.ts'));
  await click(await row('inner.ts'));
  await expectTabs('b.ts c.ts a.ts *inner.ts* d.ts', 'the next click leaves the edited file open');
  await click(await row('a.ts'));
  s = await waitFor((s) => s.activeText?.includes('text of a'));
  check(s.activeDirty && s.activeText === "\nexport const a = 'text of a';\n" && tabs(s) === 'b.ts c.ts a.ts *inner.ts* d.ts', `and its text is still there (${JSON.stringify(s.activeText)})`);
  await send({ cmd: 'action', name: 'save' });
  await waitFor((s) => !s.activeDirty);
  await click(await row('inner.ts'));

  // Typed and taken back at once, it is a normal tab all the same.
  await send({ cmd: 'key', key: 'enter' });
  await send({ cmd: 'key', key: 'backspace' });
  s = await expectTabs('b.ts c.ts a.ts inner.ts d.ts', 'an edit taken back leaves a normal tab');
  check(!s.activeDirty, 'with nothing to save');

  // Text put in by Format document goes in the same way as the tests' editor_set.
  const closeTabs = async () => {
    for (let n = (await state()).tabs.length; n > 0; n--) {
      await click(TAB(0)); // ⌘W closes a tab only while the editor has the keyboard
      await send({ cmd: 'key', key: 'w', mods: 'cmd' });
    }
    await waitFor((s) => s.tabs.length === 0);
  };
  await closeTabs();
  await click(await row('b.ts'));
  await expectTabs('*b.ts*', 'with every tab closed, a click previews');
  await send({ cmd: 'editor_set', text: 'formatted\n' });
  await expectTabs('b.ts', 'a formatted file is a normal tab');
  await click(await row('c.ts'));
  await expectTabs('b.ts *c.ts*', 'and the next click leaves it');
  await click(await row('b.ts'));
  s = await waitFor((s) => s.activeText === 'formatted\n');
  check(s.activeText === 'formatted\n' && s.activeDirty, `with its text (${JSON.stringify(s.activeText)})`);
  await send({ cmd: 'action', name: 'save' });
  await waitFor((s) => !s.activeDirty);

  // Saving, the tern command and quick open on the file in the preview.
  await click(await row('c.ts'));
  await waitFor((s) => s.activeText?.includes('text of c'));
  await send({ cmd: 'action', name: 'save' });
  await expectTabs('b.ts c.ts', 'saving the preview makes it a normal tab');
  await click(await row('a.ts'));
  await expectTabs('b.ts c.ts *a.ts*', 'a click previews');
  await open('a.ts');
  await expectTabs('b.ts c.ts a.ts', 'the tern command on the previewed file makes it a normal tab');
  await click(await row('inner.ts'));
  await expectTabs('b.ts c.ts a.ts *inner.ts*', 'a click previews');
  await send({ cmd: 'key', key: 'p', mods: 'cmd' });
  await waitFor((s) => s.palette?.files > 0);
  await send({ cmd: 'palette', op: 'query', value: 'inner' });
  await waitFor((s) => s.palette?.query === 'inner');
  await send({ cmd: 'key', key: 'enter' });
  await expectTabs('b.ts c.ts a.ts inner.ts', 'so does picking it in quick open');

  // A change on disk is picked up in the preview, which stays one.
  await closeTabs();
  await click(await row('c.ts'));
  await expectTabs('*c.ts*', 'a click previews');
  fs.writeFileSync(path.join(one, 'c.ts'), 'written by an agent\n');
  s = await waitFor((s) => s.activeText === 'written by an agent\n', 8000);
  check(s.activeText === 'written by an agent\n' && tabs(s) === '*c.ts*', `a preview follows its file on disk and stays a preview (${tabs(s)})`);
  // ⌘W closes it, and the next click opens another.
  await send({ cmd: 'key', key: 'w', mods: 'cmd' });
  await expectTabs('', '⌘W closes the preview');

  // Search results: a file's name or a line of it previews, at that line; a double-click keeps it.
  await send({ cmd: 'explorer', op: 'search', text: 'text of' });
  s = await waitFor((s) => s.files[0]?.startsWith('# '));
  await click(await row("1: export const d = 'text of d';"));
  await expectTabs('*d.ts*', 'a click on a line found previews its file');
  await click(await row('/a.ts'));
  await expectTabs('*a.ts*', 'and a click on a file found takes its place');
  await doubleClick(await row('/a.ts'));
  await expectTabs('a.ts', 'a double-click on a file found makes it a normal tab');
  await doubleClick(await row("1: export const d = 'text of d';"));
  await expectTabs('a.ts d.ts', 'and so does one on a line');
  await send({ cmd: 'explorer', op: 'search', text: '' });
  s = await waitFor((s) => s.files.includes('lib'));

  // A double-click on a folder still folds and unfolds it, and a new file opens to stay.
  const before = s.files.join();
  await doubleClick(await row('many'));
  await sleep(300);
  s = await state();
  check(s.files.join() === before && tabs(s) === 'a.ts d.ts', `a double-click on a folder opens and closes it, as before (${tabs(s)})`);
  await send({ cmd: 'explorer', op: 'new_file', dir: one });
  await waitFor((s) => s.files.includes('[new]'));
  await send({ cmd: 'explorer', op: 'name', text: 'new.ts' });
  await send({ cmd: 'key', key: 'enter' });
  await expectTabs('a.ts d.ts new.ts', 'a new file opens in a normal tab');

  // Beside a preview, a diff's name is upright: italic means preview (see the screenshot).
  await closeTabs();
  await click(await row('b.ts'));
  await expectTabs('*b.ts*', 'a click previews');
  await send({ cmd: 'git_open', path: 'd.ts' });
  await expectTabs('*b.ts* diff:d.ts', 'a diff opens beside the preview and leaves it one');
  await shot('preview-2-diff-upright.png');
  await click(await row('a.ts'));
  await expectTabs('*a.ts* diff:d.ts', 'a click replaces the preview, not the diff');

  // Twenty files looked at one after another leave one tab.
  await closeTabs();
  await click(await row('many'));
  await waitFor((s) => s.files.includes('  m19.ts'));
  for (let i = 0; i < 20; i++) await click(await row(`m${i}.ts`));
  s = await expectTabs('*m19.ts*', 'twenty files clicked one after another leave one tab');
  check(s.activeText === '// number 19\n', 'with the last one\'s text');

  // Each project has its own preview.
  await send({ cmd: 'project', op: 'select', index: 1 });
  await waitFor((s) => s.projects[1].active && s.files.includes('x.ts'));
  await expectTabs('', 'the other project has no tabs');
  await click(await row('y.ts'));
  await expectTabs('*y.ts*', 'it gets a preview of its own');
  await send({ cmd: 'project', op: 'select', index: 0 });
  await waitFor((s) => s.projects[0].active);
  await expectTabs('*m19.ts*', 'and the first project still has its own');
  await open('a.ts');
  await expectTabs('*m19.ts* a.ts', 'with a normal tab beside it');

  // Over a restart a preview is still one, and each file is where it was.
  await quit();
  check(saved().g1?.preview === path.join(one, 'many/m19.ts') && saved().g2?.preview === path.join(two, 'y.ts'), `each project's preview is saved (${JSON.stringify(saved())})`);
  await launch();
  await waitFor((s) => s.files.includes('a.ts') && s.tabs.length > 0);
  s = await expectTabs('*m19.ts* a.ts', 'after a restart the preview is still one');
  await click(await row('b.ts'));
  await expectTabs('*b.ts* a.ts', 'and the next file clicked takes its place');
  await doubleClick(await row('b.ts'));
  await expectTabs('b.ts a.ts', 'a double-click keeps it');
  for (let i = 0; i < 30 && saved().g1?.preview; i++) await sleep(100);
  check(!('preview' in saved().g1) && saved().g1.openFiles.length === 2, `and nothing is saved as the preview then (${JSON.stringify(saved().g1)})`);

  // Two projects made one: each brings a preview, and there is never a second one to replace.
  await click(await row('c.ts'));
  await expectTabs('b.ts *c.ts* a.ts', 'the first project has a preview');
  await send({ cmd: 'project', op: 'select', index: 1 });
  await waitFor((s) => s.projects[1].active);
  await expectTabs('*y.ts*', 'and so has the second');
  await send({ cmd: 'tab', op: 'move', index: 1, value: 'g1' });
  await waitFor((s) => s.projects.length === 1);
  await expectTabs('b.ts *c.ts* a.ts y.ts', 'joined, the preview that came along is a normal tab');
  await send({ cmd: 'action', name: 'select_terminal:0' }); // the file browser follows the terminal shown
  await waitFor((s) => s.files.includes('d.ts'));
  await click(await row('d.ts'));
  await expectTabs('b.ts *d.ts* a.ts y.ts', 'and a click replaces the one that was there');

  await quit();
} catch (e) {
  console.error(e);
  failures.push(String(e));
} finally {
  child?.kill();
  if (!process.env.TERN_KEEP) fs.rmSync(work, { recursive: true, force: true });
}
console.log(failures.length ? `\n${failures.length} check(s) failed` : '\nAll checks passed');
process.exit(failures.length ? 1 : 0);
