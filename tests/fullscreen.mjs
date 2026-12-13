// Checks the title bar in full screen, through the control socket (TERN_TEST=1) with real clicks: in a window the
// title bar keeps room on its left for the close, minimize and zoom buttons, and the sidebar button sits after it;
// in full screen macOS hides those buttons, so the sidebar button moves to the left edge, over the project list;
// back in a window it moves back.
// Build first: cargo build --features test-support   Usage: node tests/fullscreen.mjs [binary]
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
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-fullscreen-'));
const ud = path.join(work, 'ud');
const zdot = path.join(work, 'zdot');
for (const d of [ud, zdot, path.join(work, 'notes')]) fs.mkdirSync(d, { recursive: true });
const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.5 };
const terms = [{ id: 't1', cwd: path.join(work, 'notes') }];
fs.writeFileSync(path.join(ud, 'state.json'), JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'fullscreen', folder: work, terminals: terms, activeTerminalId: 't1', openFiles: [], layout }] }));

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

// The sidebar button's centre: the title bar's left padding, then 4 before the 26-wide button, half-way down the
// 40-high bar. In a window the padding is gpui-component's room for the window's buttons (80); in full screen, 9.
const WINDOWED = { x: 80 + 4 + 13, y: 20 };
const FULL = { x: 9 + 4 + 13, y: 20 };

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
  const shot = (name) => send({ cmd: 'screenshot', path: path.join(shots, name) });
  const click = (p) => send({ cmd: 'mouse', kind: 'click', x: p.x, y: p.y });
  const fullScreen = () => send({ cmd: 'action', name: 'toggle_full_screen' });
  // A click at `p` that toggles the list on the left: true when the sidebar button is there.
  const buttonAt = async (p) => {
    const before = (await state()).railCollapsed;
    await click(p);
    const s = await waitFor((s) => s.railCollapsed !== before, 1500);
    if (s.railCollapsed !== before) {
      await click(p);
      await waitFor((s) => s.railCollapsed === before, 1500);
      return true;
    }
    return false;
  };

  let s = await waitFor((s) => s.terminals.length === 1 && s.rail.length > 0);
  await shot('fullscreen-1-window.png');
  check(!s.fullScreen && !s.projectsOnTop, 'the window opens in a window, with the projects on the left');
  check(await buttonAt(WINDOWED), `in a window the sidebar button is at x=${WINDOWED.x}, after the room for the window's buttons`);
  check(!(await buttonAt(FULL)), `in a window nothing is at x=${FULL.x}, where the window's buttons are`);

  await fullScreen();
  s = await waitFor((s) => s.fullScreen, 8000);
  check(s.fullScreen, 'the window goes full screen');
  // macOS animates into its own space; the title bar is drawn for full screen once the window has its new size.
  await sleep(1500);
  await shot('fullscreen-2-full.png');
  check(await buttonAt(FULL), `in full screen the sidebar button is at x=${FULL.x}, at the left edge`);

  await fullScreen();
  s = await waitFor((s) => !s.fullScreen, 8000);
  check(!s.fullScreen, 'the window leaves full screen');
  await sleep(1500);
  await shot('fullscreen-3-window-again.png');
  check(await buttonAt(WINDOWED), `back in a window the sidebar button is at x=${WINDOWED.x} again`);
  check(!(await buttonAt(FULL)), `back in a window nothing is at x=${FULL.x}`);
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
