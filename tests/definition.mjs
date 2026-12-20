// Checks Go to definition through the control socket (TERN_TEST=1), with a real pointer and real keys: ⌘ over a name
// asks where it leads (and pressing ⌘ with the pointer at rest does too); ⌘-click on a call, on the name in an import
// list and on an import path opens the file at the declaration, in the tab the file already has; a function of the same
// file is jumped to without a second tab; a plain click and ⌘ on a blank only move the caret; a name with no declaration
// and a path with no file say so and leave the caret where it was; F12 and the palette's Go to definition do the same
// from the caret, and F12 stays the terminal's while the keyboard is there; a name declared in another file that
// nothing imports is found by a click (not by the pointer alone), with a note when there are several; unsaved text is
// what is read; a mouse button someone gave another command goes first. In TypeScript, as issue #89 has it, and Rust.
// Build first: cargo build --features test-support   Usage: node tests/definition.mjs [binary]
// Screenshots go to $TERN_SHOTS (default /tmp).
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const bin = process.argv[2] ?? path.join(root, 'target/debug/tern');
const shots = process.env.TERN_SHOTS ?? os.tmpdir();
fs.mkdirSync(shots, { recursive: true });
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-definition-'));
const proj = path.join(work, 'proj');
const ud = path.join(work, 'ud');
const zdot = path.join(work, 'zdot');
const files = {
  // The example of issue #89, and what else a file can point at.
  'src/app.ts': `import { formatDate } from './utils/format'
import { gone } from 'no-such-package'
const label = formatDate(date)

function local() {
  return label
}
local()
elsewhere()
twice()
`,
  'src/utils/format.ts': `const pad = (n: number) => String(n).padStart(2, '0')

export function formatDate(date: Date) {
  return pad(date.getDate())
}
`,
  'src/other/far.ts': 'export function elsewhere() {}\nexport function twice() {}\n',
  'src/twice.ts': 'export function twice() {}\n',
  'Cargo.toml': '[package]\nname = "demo"\nedition = "2021"\n',
  'src/main.rs': 'mod git;\n\nfn main() {\n    git::status();\n}\n',
  'src/git.rs': '// Git.\n\npub fn status() {}\n',
  'README.md': '# Demo\n\nformatDate is in src/utils/format.ts.\n',
};
for (const [name, text] of Object.entries(files)) {
  fs.mkdirSync(path.dirname(path.join(proj, name)), { recursive: true });
  fs.writeFileSync(path.join(proj, name), text);
}
for (const d of [ud, zdot]) fs.mkdirSync(d, { recursive: true });
const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.6 };
fs.writeFileSync(path.join(ud, 'state.json'), JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'definition', folder: proj, terminals: [{ id: 't1', cwd: proj }], activeTerminalId: 't1', openFiles: [], layout }] }));
const settingsFile = path.join(ud, 'settings.json');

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

const child = spawn(bin, [], { env: { ...process.env, TERN_USER_DATA: ud, TERN_TEST: '1', SHELL: '/bin/zsh', ZDOTDIR: zdot }, stdio: 'ignore' });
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
  const key = (k, mods) => send({ cmd: 'key', key: k, mods });
  const shot = (name) => send({ cmd: 'screenshot', path: path.join(shots, name) });
  const open = async (name) => {
    await send({ cmd: 'open', path: path.join(proj, name) });
    return waitFor((s) => s.activeText === files[name]);
  };
  // The middle of the `nth` `needle` of the file on screen, in the window.
  const spot = async (name, needle, nth = 0) => {
    let at = -1;
    for (let i = 0; i <= nth; i++) at = files[name].indexOf(needle, at + 1);
    const before = files[name].slice(0, at).split('\n');
    const b = await send({ cmd: 'editor_bounds', line: before.length, column: before.at(-1).length + 1, len: needle.length });
    if (b.error) throw new Error(`${needle} in ${name}: ${b.error}`);
    return { x: b.x + b.w / 2, y: b.y + b.h / 2 };
  };
  const hover = async (name, needle, nth) => send({ cmd: 'mouse', kind: 'move', mods: 'cmd', ...(await spot(name, needle, nth)) });
  const click = async (name, needle, nth, mods = 'cmd') => send({ cmd: 'mouse', mods, ...(await spot(name, needle, nth)) });
  const shown = (s) => `${JSON.stringify(s.tabs)} at ${JSON.stringify(s.activeCursor)}`;
  const on = (s, name, line, column) => s.activeText === files[name] && s.activeCursor?.[0] === line && s.activeCursor?.[1] === column;

  await waitFor((s) => s.terminals.length === 1 && s.terminals[0].screen.trim().length > 0, 8000);
  let s = await open('src/app.ts');
  check(s.tabs.length === 1 && s.definition === null, `a source file opens with nothing looked up (${JSON.stringify(s.definition)})`);

  // ⌘ over a call: the name is looked up, underlined and given a hand pointer.
  await hover('src/app.ts', 'formatDate', 1);
  s = await waitFor((s) => s.definition?.name === 'formatDate');
  check(s.definition?.path === path.join(proj, 'src/utils/format.ts') && s.definition.line === 3 && s.definition.column === 17, `⌘ over a call finds where it is declared (${JSON.stringify(s.definition)})`);
  check(s.tabs.length === 1 && on(s, 'src/app.ts', 1, 1), 'and goes nowhere yet');
  await shot('definition-1-underline.png');

  // ⌘-click on the call, on the name in the import list, and on the import path.
  await click('src/app.ts', 'formatDate', 1);
  s = await waitFor((s) => on(s, 'src/utils/format.ts', 3, 17));
  check(on(s, 'src/utils/format.ts', 3, 17) && s.tabs.length === 2, `⌘-click on the call opens the file at the function (${shown(s)})`);
  await shot('definition-2-arrived.png');
  await open('src/app.ts');
  await click('src/app.ts', 'formatDate', 0);
  s = await waitFor((s) => on(s, 'src/utils/format.ts', 3, 17));
  check(on(s, 'src/utils/format.ts', 3, 17) && s.tabs.length === 2, `on the name in the import list too, in the tab the file has (${shown(s)})`);
  await open('src/app.ts');
  await click('src/app.ts', './utils/format');
  s = await waitFor((s) => on(s, 'src/utils/format.ts', 1, 1));
  check(on(s, 'src/utils/format.ts', 1, 1) && s.tabs.length === 2, `on the import path, the file (${shown(s)})`);

  // A function of the same file: no second tab.
  await open('src/app.ts');
  await click('src/app.ts', 'local', 1);
  s = await waitFor((s) => on(s, 'src/app.ts', 5, 10));
  check(on(s, 'src/app.ts', 5, 10) && s.tabs.length === 2, `a function of the same file is jumped to in its tab (${shown(s)})`);

  // What is not asked for stays as it was: a plain click, and ⌘ where there is no name.
  await click('src/app.ts', 'formatDate', 1, '');
  s = await waitFor((s) => s.activeCursor?.[0] === 3);
  check(s.activeText === files['src/app.ts'] && s.activeCursor[0] === 3 && s.activeCursor[1] > 15 && !s.notice, `a plain click only moves the caret (${shown(s)})`);
  await click('src/app.ts', 'return', 0);
  s = await waitFor((s) => s.activeCursor?.[0] === 6);
  check(s.activeText === files['src/app.ts'] && s.activeCursor[0] === 6 && !s.notice, `⌘-click on a keyword is a click (${shown(s)}, ${JSON.stringify(s.notice)})`);

  // Nothing to go to: said in a few words, and the caret stays.
  await click('src/app.ts', 'date)');
  s = await waitFor((s) => s.notice);
  check(s.notice?.text === 'No definition found for date.' && s.notice.error, `a name declared nowhere says so (${JSON.stringify(s.notice)})`);
  check(s.activeText === files['src/app.ts'] && s.activeCursor[0] === 6, `and the caret stays where it was (${shown(s)})`);
  await click('src/app.ts', 'no-such-package');
  s = await waitFor((s) => s.notice?.text?.includes('file'));
  check(s.notice?.text === 'No file found for no-such-package.', `an import path with no file too (${JSON.stringify(s.notice)})`);
  await shot('definition-3-not-found.png');

  // ⌘ pressed with the pointer already at rest over a name.
  await send({ cmd: 'mouse', kind: 'move', ...(await spot('src/app.ts', 'local', 1)) });
  await sleep(200);
  await key('modifiers', 'cmd');
  s = await waitFor((s) => s.definition?.name === 'local');
  check(s.definition?.name === 'local' && s.definition.line === 5, `pressing ⌘ with the pointer at rest looks under it (${JSON.stringify(s.definition)})`);
  await key('modifiers', '');

  // F12 from the caret, with a real key.
  await click('src/app.ts', 'formatDate', 1, '');
  await waitFor((s) => s.activeCursor?.[0] === 3);
  await key('f12');
  s = await waitFor((s) => on(s, 'src/utils/format.ts', 3, 17));
  check(on(s, 'src/utils/format.ts', 3, 17), `F12 goes to the definition of the name at the caret (${shown(s)})`);
  // In a terminal F12 is the program's.
  await open('src/app.ts');
  await send({ cmd: 'action', name: 'focus_terminal' });
  await sleep(200);
  await key('f12');
  await sleep(500);
  s = await state();
  check(s.activeText === files['src/app.ts'], `with the keyboard in a terminal, F12 is not Tern's (${shown(s)})`);

  // The palette lists it, with its key.
  await click('src/app.ts', 'local', 1, '');
  await waitFor((s) => s.activeCursor?.[0] === 8);
  await key('p', 'cmd-shift');
  await waitFor((s) => s.palette);
  await send({ cmd: 'palette', op: 'query', value: 'definition' });
  s = await waitFor((s) => s.palette?.query === 'definition' && s.palette.selected === 0);
  check(JSON.stringify(s.palette?.items) === '["Go to definition"]', `the palette lists Go to definition (${JSON.stringify(s.palette?.items)})`);
  await shot('definition-4-palette.png');
  await key('enter');
  s = await waitFor((s) => !s.palette && on(s, 'src/app.ts', 5, 10));
  check(on(s, 'src/app.ts', 5, 10), `picked there, it goes from the caret (${shown(s)})`);

  // Declared in a file nothing imports: the pointer alone doesn't look through the project, a click does.
  await hover('src/app.ts', 'elsewhere');
  s = await waitFor((s) => s.definition?.name === 'elsewhere');
  check(s.definition?.missing === true, `⌘ over a name nothing imports finds nothing nearby (${JSON.stringify(s.definition)})`);
  await click('src/app.ts', 'elsewhere');
  s = await waitFor((s) => on(s, 'src/other/far.ts', 1, 17));
  check(on(s, 'src/other/far.ts', 1, 17), `a click looks through the project (${shown(s)})`);
  await open('src/app.ts');
  await click('src/app.ts', 'twice');
  s = await waitFor((s) => on(s, 'src/twice.ts', 1, 17) && s.notice && !s.notice.error);
  check(on(s, 'src/twice.ts', 1, 17), `of two declarations, the nearer file's is shown (${shown(s)})`);
  check(s.notice?.text === 'twice is declared in 1 more place. This is the nearest.' && !s.notice.error, `with a note that there is another (${JSON.stringify(s.notice)})`);

  // The text on screen is what is read, saved or not.
  await open('src/app.ts');
  const edited = `function fresh() {}\n${files['src/app.ts']}fresh()\n`;
  await send({ cmd: 'editor_set', text: edited });
  files['src/app.ts'] = edited;
  await waitFor((s) => s.activeText === edited);
  await click('src/app.ts', 'fresh', 1);
  s = await waitFor((s) => s.activeCursor?.[0] === 1 && s.activeCursor?.[1] === 10);
  check(s.activeText === edited && s.activeCursor[0] === 1 && s.activeCursor[1] === 10 && s.activeDirty, `unsaved text is read as it is (${shown(s)})`);

  // Rust: `mod git;` leads to its file, a path to the function in it.
  await open('src/main.rs');
  await click('src/main.rs', 'git;');
  s = await waitFor((s) => on(s, 'src/git.rs', 1, 1));
  check(on(s, 'src/git.rs', 1, 1), `in Rust, mod git; opens the module's file (${shown(s)})`);
  await open('src/main.rs');
  await click('src/main.rs', 'status');
  s = await waitFor((s) => on(s, 'src/git.rs', 3, 8));
  check(on(s, 'src/git.rs', 3, 8), `and git::status its function (${shown(s)})`);

  // A file that is not source says what the command is for.
  await open('README.md');
  await send({ cmd: 'action', name: 'go_to_definition' });
  s = await waitFor((s) => s.notice?.text?.startsWith('Go to definition works'));
  check(s.notice?.text === 'Go to definition works in JavaScript, TypeScript, Rust, Python and Go files.', `in another kind of file, the command says where it works (${JSON.stringify(s.notice)})`);
  await click('README.md', 'formatDate');
  await sleep(400);
  s = await state();
  check(s.activeText === files['README.md'] && s.activeCursor[0] === 3, `and ⌘-click there is a click (${shown(s)})`);

  // A mouse button given to another command in the editor goes first.
  fs.writeFileSync(settingsFile, JSON.stringify({ bindings: { toggleFiles: ['cmd-click in editor'] } }));
  await send({ cmd: 'settings', op: 'check' });
  await open('src/main.rs');
  await click('src/main.rs', 'status');
  s = await waitFor((s) => s.panel === 'files');
  check(s.panel === 'files' && s.activeText === files['src/main.rs'], `⌘-click given to another command runs that instead (${s.panel}, ${shown(s)})`);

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
