// Checks collapsing the project list on the left to a strip of squares, through the control socket (TERN_TEST=1)
// with real clicks: ⌃⌘S collapses it, each project gets a square, a click on a square shows that project, ⌘1…⌘9
// follow the same order, the terminal takes the room the list left, the same keys expand it again, and a collapsed
// list stays collapsed after a restart. Also the projects on top: a row under the title bar that a click switches,
// the terminal taking the whole width, and nothing for ⌃⌘S to collapse.
// Build first: cargo build --features test-support   Usage: node tests/sidebar.mjs [binary]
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
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-sidebar-'));
const ud = path.join(work, 'ud');
const zdot = path.join(work, 'zdot');
for (const d of [ud, zdot, path.join(work, 'notes'), path.join(work, 'blog'), path.join(work, 'demo-api')]) fs.mkdirSync(d, { recursive: true });
const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.5 };
// A terminal in no group, a project of one, then a coloured project of two.
const terms = [
  { id: 't1', cwd: path.join(work, 'notes') },
  { id: 't2', cwd: path.join(work, 'blog'), group: 'g2' },
  { id: 'g1a', cwd: path.join(work, 'demo-api'), group: 'g1' },
  { id: 'g1b', cwd: path.join(work, 'demo-api'), group: 'g1' },
];
const groups = [{ id: 'g2', name: 'blog' }, { id: 'g1', name: 'demo-api', color: 'green' }];
fs.writeFileSync(path.join(ud, 'state.json'), JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'sidebar', folder: work, terminals: terms, groups, activeTerminalId: 't1', openFiles: [], layout }] }));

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
const launch = () => spawn(bin, [], { env: { ...process.env, TERN_USER_DATA: ud, TERN_TEST: '1', SHELL: '/bin/zsh', ZDOTDIR: zdot }, stdio: 'ignore' });

let child = launch();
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
  const key = (k, mods) => send({ cmd: 'key', key: k, mods });
  const shot = (name) => send({ cmd: 'screenshot', path: path.join(shots, name) });
  const active = (s) => s.terminals.find((t) => t.active)?.id;
  // Where the active terminal's text starts, from the left of the window.
  const left = (s) => s.terminals.find((t) => t.active)?.grid?.[0];
  const squares = (s) => s.rail.map((r) => `${r.kind}:${r.name}`).join(' ');
  const click = (r) => send({ cmd: 'mouse', kind: 'click', x: r.x + r.w / 2, y: r.y + r.h / 2 });

  let s = await waitFor((s) => s.terminals.length === 4 && s.rail.length > 0);
  const fullLeft = left(s);
  check(!s.railCollapsed && fullLeft > 200, `the full list is shown (text starts at x=${Math.round(fullLeft)})`);

  // Collapsed: a square per project, in the list's order.
  await key('s', 'ctrl-cmd');
  s = await waitFor((s) => s.railCollapsed && s.rail.length === 3);
  await shot('sidebar-1-collapsed.png');
  s = await state();
  check(squares(s) === 'project:notes project:blog project:demo-api', `⌃⌘S collapses it to a square per project (${squares(s)})`);
  check(s.rail.every((r) => r.w < 60), `the squares are in a narrow strip (${s.rail.map((r) => Math.round(r.w))})`);
  s = await waitFor((s) => left(s) < 100, 4000);
  check(left(s) < 100, `the terminal takes the room the list left (text starts at x=${Math.round(left(s))}, was ${Math.round(fullLeft)})`);

  // A click on a square shows that project, at the tab it showed last.
  await click(s.rail[1]);
  s = await waitFor((s) => active(s) === 't2');
  check(active(s) === 't2', `a click on a square shows it (${active(s)})`);
  await click(s.rail[2]);
  s = await waitFor((s) => s.terminals.find((t) => t.active)?.group === 'g1');
  check(s.terminals.find((t) => t.active)?.group === 'g1', `a click on a project of two shows one of its terminals (${active(s)})`);
  await shot('sidebar-2-group-shown.png');
  await key('1', 'cmd');
  s = await waitFor((s) => active(s) === 't1');
  check(active(s) === 't1', `⌘1 picks the first square (${active(s)})`);

  // The projects on top: a row under the title bar, no list on the left, so the terminal takes the whole width;
  // a click on a project shows it, and ⌃⌘S has nothing to collapse.
  await send({ cmd: 'settings', op: 'projects', value: 'top' });
  s = await waitFor((s) => s.projectsOnTop && s.rail.length === 3 && s.rail.every((r) => r.w > 60));
  const row = s.rail.every((r, i) => Math.abs(r.y - s.rail[0].y) < 1 && (i === 0 || r.x > s.rail[i - 1].x));
  check(squares(s) === 'project:notes project:blog project:demo-api' && row && s.rail[0].y < 90,
    `on top, the projects are a row under the title bar (${squares(s)} at ${s.rail.map((r) => `${Math.round(r.x)},${Math.round(r.y)}`).join(' ')})`);
  check(s.tabRects.length > 0 && s.tabRects[0].y > s.rail[0].y, 'with the tabs under them');
  s = await waitFor((s) => left(s) < 40, 4000);
  check(left(s) < 40, `the terminal takes the whole width (text starts at x=${Math.round(left(s))})`);
  await shot('sidebar-3-top.png');
  await click(s.rail[1]);
  s = await waitFor((s) => active(s) === 't2');
  check(active(s) === 't2', `a click on a project on top shows it (${active(s)})`);
  await key('2', 'cmd');
  await key('3', 'cmd');
  s = await waitFor((s) => s.terminals.find((t) => t.active)?.group === 'g1');
  check(s.terminals.find((t) => t.active)?.group === 'g1', '⌘1…⌘9 follow the order on top');
  await key('s', 'ctrl-cmd');
  await sleep(300);
  s = await state();
  check(s.railCollapsed && s.projectsOnTop && s.rail.every((r) => r.w > 60), '⌃⌘S changes nothing on top');
  await send({ cmd: 'settings', op: 'projects', value: 'left' });
  s = await waitFor((s) => !s.projectsOnTop && s.rail.length === 3 && s.rail.every((r) => r.w < 60));
  check(!s.projectsOnTop && s.rail.every((r) => r.w < 60), 'back on the left, the list is still collapsed');
  await key('1', 'cmd');
  await waitFor((s) => active(s) === 't1');

  // Expanded again, then collapsed and quit: it opens collapsed.
  await key('s', 'ctrl-cmd');
  s = await waitFor((s) => !s.railCollapsed && left(s) > 200);
  check(!s.railCollapsed && left(s) > 200, 'pressed again, the full list comes back');
  await send({ cmd: 'action', name: 'toggle_sidebar' });
  await waitFor((s) => s.railCollapsed);
  await send({ cmd: 'quit' });
  close();
  await new Promise((r) => child.once('exit', r));
  const saved = JSON.parse(fs.readFileSync(path.join(ud, 'state.json'), 'utf8')).workspaces[0];
  check(saved.layout.railCollapsed === true, 'the collapsed list is saved with the workspace');
  child = launch();
  ({ send, close } = await connect());
  s = await waitFor((s) => s.terminals.length === 4 && s.rail.length === 3);
  check(s.railCollapsed === true && s.rail.length === 3, 'and opens collapsed after a restart');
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
