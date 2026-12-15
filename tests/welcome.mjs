// Checks that the welcome window goes away when it should, through the control socket (TERN_TEST=1), by
// counting the windows GPUI really has open: a recent workspace clicked opens in its place (#27), ⌘W closes it,
// and ⇧⌘W closes a workspace's window. Each is a click or a key handled inside the window it closes.
// Build first: cargo build --features test-support   Usage: node tests/welcome.mjs [binary]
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
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-welcome-'));
const ud = path.join(work, 'ud');
fs.mkdirSync(ud);

// One saved workspace and none open: Tern starts on the welcome window, with it under Recent.
const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.5 };
fs.writeFileSync(path.join(ud, 'state.json'), JSON.stringify({
  version: 1, openWindows: [],
  workspaces: [{ id: 'w', name: 'alpha', folder: work, terminals: [{ id: 't1', cwd: work }], activeTerminalId: 't1', openFiles: [], layout, lastOpenedAt: Date.now() - 60000 }],
}));

// The welcome window's first row under Recent, in logical window pixels.
const RECENT_ROW = { x: 450, y: 390 };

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
  // Tern's own list of windows, and the windows GPUI has open.
  const windows = async () => {
    const s = await send({ cmd: 'state' });
    return { workspaces: s.workspaces.length, welcome: s.welcome, open: (await send({ cmd: 'windows' })).open };
  };
  const waitWindows = async (pred, ms = 5000) => {
    const t0 = Date.now();
    let w;
    while (Date.now() - t0 < ms) {
      w = await windows();
      if (pred(w)) return w;
      await sleep(100);
    }
    return w;
  };

  let w = await waitWindows((w) => w.welcome === 1);
  check(w.welcome === 1 && w.workspaces === 0 && w.open === 1, `Tern starts on the welcome window (${JSON.stringify(w)})`);
  await send({ cmd: 'screenshot', window: 'welcome', path: path.join(shots, 'welcome-1-recent.png') });

  // A recent workspace, clicked: it opens and the welcome window goes.
  await send({ cmd: 'mouse', window: 'welcome', kind: 'click', x: RECENT_ROW.x, y: RECENT_ROW.y });
  w = await waitWindows((w) => w.workspaces === 1 && w.open === 1);
  check(w.workspaces === 1 && w.welcome === 0, `clicking a recent workspace opens it (${JSON.stringify(w)})`);
  check(w.open === 1, `and closes the welcome window (${w.open} windows open)`);

  // ⇧⌘N opens a welcome window beside it; ⌘W in it closes it.
  await send({ cmd: 'new_window' });
  w = await waitWindows((w) => w.welcome === 1 && w.open === 2);
  check(w.welcome === 1 && w.open === 2, `⇧⌘N opens a welcome window (${JSON.stringify(w)})`);
  await send({ cmd: 'key', window: 'welcome', key: 'w', char: 'w', mods: 'cmd' });
  w = await waitWindows((w) => w.open === 1);
  check(w.welcome === 0 && w.open === 1, `⌘W closes the welcome window (${JSON.stringify(w)})`);

  // ⇧⌘W in the workspace's window closes it.
  await send({ cmd: 'key', key: 'w', char: 'w', mods: 'cmd-shift' });
  w = await waitWindows((w) => w.open === 0);
  check(w.workspaces === 0 && w.open === 0, `⇧⌘W closes the workspace's window (${JSON.stringify(w)})`);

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
