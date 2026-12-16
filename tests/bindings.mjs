// Checks Settings → Input bindings through the control socket (TERN_TEST=1), with real key presses and mouse buttons:
// every action is listed, also those with nothing assigned; a key, a mouse button and the two together can be chosen,
// and choosing one doesn't run what it does now; taking a key from another action says so; a part of the window goes
// before anywhere; a middle click closes the tab under it; what typing and clicking need is refused; and the choices
// are in settings.json, outlive a restart and can be reset.
// Screenshots go to TERN_SHOTS. Build first: cargo build --features test-support
// Usage: node tests/bindings.mjs [binary]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const bin = process.argv[2] ?? path.join(root, 'target/debug/tern');
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-bindings-'));
const shots = process.env.TERN_SHOTS ?? path.join(work, 'shots');
const ud = path.join(work, 'ud');
const zdot = path.join(work, 'zdot');
for (const d of [ud, zdot, shots]) fs.mkdirSync(d, { recursive: true });
const projects = ['api', 'blog', 'shop'].map((name) => path.join(work, name));
for (const p of projects) fs.mkdirSync(p);
const files = ['one.txt', 'two.txt', 'three.txt'].map((name) => path.join(projects[0], name));
for (const f of files) fs.writeFileSync(f, `${path.basename(f)}\n`);
const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.5 };
const groups = projects.map((p, i) => ({ id: `g${i}`, name: path.basename(p) }));
const terminals = projects.map((cwd, i) => ({ id: `t${i}`, cwd, group: `g${i}` }));
fs.writeFileSync(path.join(ud, 'state.json'), JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'bindings', folder: work, groups, terminals, activeTerminalId: 't0', openFiles: [], layout }] }));
const settingsFile = path.join(ud, 'settings.json');
const saved = () => (fs.existsSync(settingsFile) ? JSON.parse(fs.readFileSync(settingsFile, 'utf8')).bindings : {});

const failures = [];
const check = (ok, what) => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`);
  if (!ok) failures.push(what);
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

const launch = () => spawn(bin, [], { env: { ...process.env, TERN_USER_DATA: ud, TERN_TEST: '1', SHELL: '/bin/zsh', ZDOTDIR: zdot }, stdio: 'ignore' });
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

// Places in the 1400 by 880 window.
const TERM = { x: 500, y: 450 };
const EDITOR = { x: 1100, y: 450 };
const RAIL = { x: 100, y: 600 };
const PAD = { x: 810, y: 310 };

let child = launch();
try {
  let { send, close } = await connect();
  const state = async () => (await send({ cmd: 'state' })).workspaces[0];
  const waitFor = async (pred, ms = 4000) => {
    const t0 = Date.now();
    let s;
    while (Date.now() - t0 < ms) {
      s = await state();
      if (s && pred(s)) return s;
      await sleep(60);
    }
    return s;
  };
  const shown = (s) => s.projects.findIndex((p) => p.active);
  const key = (k, mods = '', char) => send({ cmd: 'key', key: k, mods, char });
  const press = (button, at, mods = '') => send({ cmd: 'mouse', button, ...at, mods });
  const page = (op, value) => send({ cmd: 'settings_page', op, value });
  const card = async () => (await state()).bindings?.card ?? null;
  const row = (s, id) => s.bindings.rows.find((r) => r.id === id)?.bindings;
  const shot = async (name) => { await sleep(300); await send({ cmd: 'screenshot', path: path.join(shots, name) }); };
  // The section is made when it is first drawn, which macOS doesn't do behind a locked screen: "show" makes it at once.
  const open = async () => { await page('open'); await page('section', 'bindings'); await page('bindings_show'); return waitFor((s) => s.bindings); };
  /** The terminal has the keyboard, at its prompt. */
  const toTerminal = async () => { await page('close'); await send({ cmd: 'action', name: 'focus_terminal' }); await sleep(150); };

  let s = await waitFor((w) => w.terminals.length === 3 && w.terminals[0].screen.trim(), 10000);

  // ---------- as Tern comes ----------
  await toTerminal();
  await key('p', 'cmd');
  s = await waitFor((w) => w.palette);
  check(s.palette?.mode === 'open', '⌘P finds files before anything is changed');
  await key('escape');
  await waitFor((w) => !w.palette);
  await key('2', 'cmd');
  s = await waitFor((w) => shown(w) === 1);
  check(shown(s) === 1, `⌘2 shows the second project (${shown(s)})`);
  await key('1', 'cmd');
  await waitFor((w) => shown(w) === 0);

  // ---------- the list ----------
  s = await open();
  check(s.bindings.rows.length > 60 && same(row(s, 'quickOpen'), ['cmd-p']) && same(row(s, 'nextProject'), []), `every action is listed, also with nothing assigned (${s.bindings.rows.length})`);
  await shot('bindings-1-list.png');
  await page('bindings_search', 'next p');
  s = await waitFor((w) => w.bindings.rows.length === 1);
  check(same(s.bindings.rows.map((r) => r.id), ['nextProject']), `typing finds an action by name (${s.bindings.rows.map((r) => r.id)})`);
  await page('bindings_search', '⌘p');
  s = await waitFor((w) => w.bindings.rows.some((r) => r.id === 'quickOpen'));
  check(s.bindings.rows.some((r) => r.id === 'quickOpen') && !s.bindings.rows.some((r) => r.id === 'saveFile'), 'and by its shortcut');
  await page('bindings_search', '');
  await page('bindings_category', 'Git');
  s = await waitFor((w) => w.bindings.rows.length < 10);
  check(same(s.bindings.rows.map((r) => r.id), ['toggleGit']), `a category lists only its own (${s.bindings.rows.map((r) => r.id)})`);
  await page('bindings_category', null);

  // ---------- a key ----------
  await page('bindings_edit', 'nextProject');
  await key('a', '', 'a');
  let c = await card();
  check(c?.refusal?.includes('typing'), `a letter on its own is refused (${c?.refusal})`);
  await key('enter');
  check((await card()) !== null && !saved().nextProject, 'and can\'t be saved');
  await key('p', 'cmd');
  s = await state();
  c = s.bindings.card;
  check(c?.input === '⌘P' && !s.palette, `⌘P is taken as the new key, without opening anything (${c?.input})`);
  check(c?.takenFrom === 'Go to file or terminal…', `and said to be another action's (${c?.takenFrom})`);
  await shot('bindings-2-taken.png');
  await key('escape');
  s = await waitFor((w) => !w.bindings?.card);
  check(s.bindings && s.settingsPage === 'bindings' && same(row(s, 'nextProject'), []) && same(row(s, 'quickOpen'), ['cmd-p']), 'Esc leaves everything as it was, and the page open');
  await page('bindings_edit', 'nextProject');
  await key('p', 'cmd');
  await page('bindings_save');
  s = await state();
  check(same(row(s, 'nextProject'), ['cmd-p']) && same(row(s, 'quickOpen'), []), 'Replace moves the key, in the list at once');
  check(same(saved(), { nextProject: ['cmd-p'], quickOpen: [] }), `and in settings.json, which has only what changed (${JSON.stringify(saved())})`);
  await toTerminal();
  await key('p', 'cmd');
  s = await waitFor((w) => shown(w) === 1);
  check(shown(s) === 1 && !s.palette, `⌘P now shows the next project (${shown(s)})`);
  await open();
  await page('bindings_reset', 'quickOpen');
  s = await state();
  check(same(saved(), {}) && same(row(s, 'quickOpen'), ['cmd-p']), 'resetting an action takes its key back');

  // ---------- a mouse button ----------
  await page('bindings_edit', 'nextProject');
  await page('bindings_kind', 'mouse');
  await press('left', PAD);
  c = await card();
  check(c?.input === 'Click' && c.refusal, `a plain click is refused (${c?.refusal})`);
  await press('mouse5', PAD);
  c = await card();
  check(c?.input === 'Mouse 5' && !c.refusal && !c.takenFrom, `Mouse 5 is taken (${c?.input})`);
  await shot('bindings-3-mouse.png');
  await key('enter');
  await waitFor((w) => !w.bindings?.card);
  // With a key held as well, the card knows which of the two it is.
  await page('bindings_edit', 'previousProject');
  await page('bindings_kind', 'mouse');
  await press('mouse5', PAD, 'cmd');
  c = await card();
  check(c?.input === '⌘ Mouse 5' && c.kind === 'Both', `⌘ with Mouse 5 is taken as both (${c?.kind}, ${c?.input})`);
  await page('bindings_save');
  check(same(saved(), { nextProject: ['mouse5'], previousProject: ['cmd-mouse5'] }), `both are saved (${JSON.stringify(saved())})`);
  await toTerminal();
  await key('1', 'cmd');
  await waitFor((w) => shown(w) === 0);
  await press('mouse5', TERM);
  s = await waitFor((w) => shown(w) === 1);
  check(shown(s) === 1, `Mouse 5 over a terminal shows the next project (${shown(s)})`);
  await press('mouse5', RAIL);
  s = await waitFor((w) => shown(w) === 2);
  check(shown(s) === 2, `and over the project list (${shown(s)})`);
  await press('mouse5', TERM);
  s = await waitFor((w) => shown(w) === 0);
  check(shown(s) === 0, `from the last project, the first (${shown(s)})`);
  await press('mouse5', TERM, 'cmd');
  s = await waitFor((w) => shown(w) === 2);
  check(shown(s) === 2, `⌘ with Mouse 5 the one before (${shown(s)})`);
  await key('1', 'cmd');
  await waitFor((w) => shown(w) === 0);

  // ---------- parts of the window ----------
  for (const f of files) await send({ cmd: 'open', path: f });
  s = await waitFor((w) => w.tabs.length === 3);
  await open();
  await page('bindings_edit', 'closeTab');
  await page('bindings_kind', 'mouse');
  await page('bindings_scope', 'Editor tabs');
  await press('middle', PAD);
  await page('bindings_save');
  await page('bindings_edit', 'newTerminal');
  await page('bindings_kind', 'both');
  await page('bindings_scope', 'Terminal tabs');
  await press('middle', PAD, 'shift');
  await page('bindings_save');
  await page('bindings_edit', 'toggleGit');
  await page('bindings_kind', 'mouse');
  await page('bindings_scope', 'Terminal');
  await press('mouse5', PAD);
  c = await card();
  check(!c?.takenFrom && c?.notes.some((n) => n.includes('Next project')), `a button for one part says what it goes before (${c?.notes})`);
  await page('bindings_save');
  s = await state();
  check(same(row(s, 'closeTab'), ['cmd-w', 'middle-click in editorTabs']), `an action can have a key and a button (${row(s, 'closeTab')})`);
  await page('bindings_search', 'tab');
  await shot('bindings-4-scopes.png');
  await page('bindings_search', '');
  await toTerminal();
  s = await state();
  check(s.tabs.length === 3 && s.activeText === 'three.txt\n', `three files are open, the last in front (${s.tabs})`);
  await press('middle', { x: 840, y: 58 });
  s = await waitFor((w) => w.tabs.length === 2);
  check(same(s.tabs, ['two.txt', 'three.txt']) && s.activeText === 'three.txt\n', `a middle click closes the tab under it, not the one shown (${s.tabs})`);
  await press('middle', TERM);
  await sleep(300);
  s = await state();
  check(s.tabs.length === 2 && s.terminals.length === 3, 'and does nothing elsewhere');
  const tab = s.tabRects[0];
  await press('middle', { x: tab.x + 20, y: tab.y + 10 }, 'shift');
  s = await waitFor((w) => w.terminals.length === 4);
  check(s.terminals.length === 4, `⇧ with a middle click on the terminal tabs opens a terminal (${s.terminals.length})`);
  await press('mouse5', TERM);
  s = await waitFor((w) => w.panel === 'git');
  check(s.panel === 'git' && shown(s) === 0, `over a terminal, its own button goes before the one for anywhere (${s.panel}, ${shown(s)})`);
  await press('mouse5', RAIL);
  s = await waitFor((w) => shown(w) === 1);
  check(shown(s) === 1, `which still works over the rest (${shown(s)})`);
  await key('1', 'cmd');
  await waitFor((w) => shown(w) === 0);

  // The same for a key: one for anywhere, another for the editor.
  await open();
  await page('bindings_edit', 'toggleFiles');
  await key('e', 'cmd');
  await page('bindings_save');
  await page('bindings_edit', 'newTextFile');
  await page('bindings_scope', 'Editor');
  await key('e', 'cmd');
  await page('bindings_save');
  s = await state();
  const menuKeys = (id) => s.bindings.rows.find((r) => r.id === id).menuKeys;
  check(menuKeys('toggleFiles').includes('e') && same(menuKeys('newTextFile'), ['n']), `a key for one part isn't in the menu bar, which would run it in the others (${menuKeys('newTextFile')})`);
  await toTerminal();
  await key('e', 'cmd');
  s = await waitFor((w) => w.panel === 'files');
  check(s.panel === 'files' && s.tabs.length === 2, `a key for anywhere works in a terminal (${s.panel})`);
  await send({ cmd: 'mouse', ...EDITOR });
  await send({ cmd: 'mouse', kind: 'move', ...EDITOR });
  await key('e', 'cmd');
  s = await waitFor((w) => w.tabs.length === 3);
  check(s.tabs.length === 3 && s.panel === 'files', `and in the editor the one for the editor goes first (${s.tabs})`);

  // ---------- terminals keep their own keys ----------
  await toTerminal();
  await send({ cmd: 'type', text: 'sleep 60\r' });
  await waitFor((w) => w.terminals.find((t) => t.active)?.process === 'sleep');
  await key('c', 'ctrl', 'c');
  s = await waitFor((w) => w.terminals.find((t) => t.active)?.process !== 'sleep');
  check(s.terminals.find((t) => t.active)?.process !== 'sleep', '⌃C still stops a program');
  await open();
  await page('bindings_edit', 'zoom');
  await key('c', 'ctrl');
  c = await card();
  check(c?.notes.some((n) => n.includes('Programs in a terminal')), `taking ⌃C from terminals is warned about (${c?.notes})`);
  await key('z', 'cmd');
  c = await card();
  check(c?.notes.some((n) => n.includes('Undo')), `so is taking ⌘Z from text editing (${c?.notes})`);
  await key('escape');

  // ---------- kept, and put back ----------
  const before = saved();
  await send({ cmd: 'quit' });
  close();
  await new Promise((r) => (child.exitCode === null ? child.once('exit', r) : r()));
  child = launch();
  ({ send, close } = await connect());
  await waitFor((w) => w.terminals.length === 4 && w.terminals[0].screen.trim(), 10000);
  check(same(saved(), before), 'a restart leaves settings.json as it was');
  await key('1', 'cmd');
  await waitFor((w) => shown(w) === 0);
  await press('mouse5', RAIL);
  s = await waitFor((w) => shown(w) === 1);
  check(shown(s) === 1, `Mouse 5 still shows the next project after a restart (${shown(s)})`);
  await open();
  await page('bindings_edit', { id: 'nextProject', index: 0 });
  c = await card();
  check(c?.input === 'Mouse 5' && c.kind === 'Mouse', `a binding opens as it is (${c?.kind}, ${c?.input})`);
  await page('bindings_remove');
  s = await state();
  check(same(row(s, 'nextProject'), []) && !('nextProject' in saved()), 'and can be removed');
  await page('bindings_reset_all');
  let prompt = (await send({ cmd: 'state' })).prompt;
  check(prompt?.message?.includes('Reset every') || JSON.stringify(prompt).includes('Reset every'), 'resetting everything asks first');
  await send({ cmd: 'prompt', answer: 'Reset all' });
  await waitFor(() => same(saved(), {}));
  s = await state();
  check(same(saved(), {}) && same(row(s, 'toggleFiles'), ['cmd-b']), `and puts every default back (${JSON.stringify(saved())})`);

  // ---------- the file by hand ----------
  const written = JSON.parse(fs.readFileSync(settingsFile, 'utf8'));
  written.bindings = { nextProject: ['shift-cmd-]'], nextTerminal: [], previousProject: ['f7'] };
  fs.writeFileSync(settingsFile, JSON.stringify(written));
  await send({ cmd: 'settings', op: 'check' });
  await toTerminal();
  await key('1', 'cmd');
  await waitFor((w) => shown(w) === 0);
  await key('}', 'cmd'); // as macOS reports ⇧⌘]
  s = await waitFor((w) => shown(w) === 1);
  check(shown(s) === 1, `a binding written in the file applies (${shown(s)})`);
  await key('f7');
  s = await waitFor((w) => shown(w) === 0);
  check(shown(s) === 0, `a function key needs no other with it (${shown(s)})`);

  await send({ cmd: 'quit' });
  close();
} catch (e) {
  console.error(e);
  failures.push(String(e));
} finally {
  child.kill();
  if (!process.env.TERN_KEEP) fs.rmSync(work, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
}
console.log(failures.length ? `\n${failures.length} check(s) failed` : '\nAll checks passed');
process.exit(failures.length ? 1 : 0);
