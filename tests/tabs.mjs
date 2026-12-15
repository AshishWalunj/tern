// Checks a tab's menu, colours, and making and filling projects through the control socket (TERN_TEST=1).
// Build first: cargo build --features test-support   Usage: node tests/tabs.mjs [binary]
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
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-tabs-'));
const app = path.join(work, 'demo-app');
const blog = path.join(work, 'blog');
const ud = path.join(work, 'ud');
for (const d of [path.join(app, 'tests'), path.join(blog, 'notes'), ud]) fs.mkdirSync(d, { recursive: true });
for (const repo of [app, blog]) {
  fs.writeFileSync(path.join(repo, 'README.md'), '# x\n');
  execFileSync('git', ['-C', repo, 'init', '-q', '-b', 'main']);
}
const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.5 };
const terms = [
  { id: 'a1', cwd: app },
  { id: 'b1', cwd: blog },
  { id: 'a2', cwd: path.join(app, 'tests') },
  { id: 'h1', cwd: work },
  { id: 'b2', cwd: path.join(blog, 'notes') },
];
fs.writeFileSync(path.join(ud, 'state.json'), JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'tabs', folder: app, terminals: terms, activeTerminalId: 'a1', openFiles: [], layout }] }));

const failures = [];
const check = (ok, what) => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`);
  if (!ok) failures.push(what);
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function launch() {
  return spawn(bin, [], { env: { ...process.env, TERN_USER_DATA: ud, TERN_TEST: '1' }, stdio: 'ignore' });
}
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
async function state(send) {
  return (await send({ cmd: 'state' })).workspaces[0];
}
async function waitFor(send, pred, ms = 8000) {
  const t0 = Date.now();
  let s;
  while (Date.now() - t0 < ms) {
    s = await state(send);
    if (pred(s)) return s;
    await sleep(120);
  }
  return s;
}
const ids = (s) => s.terminals.map((t) => t.id).join(',');
async function shot(send, name) {
  await sleep(400);
  const r = await send({ cmd: 'screenshot', path: path.join(shots, name) });
  if (r.error) console.log(`  (screenshot failed: ${r.error})`);
}

let child = launch();
try {
  let { send, close } = await connect();
  let s = await waitFor(send, (w) => w.terminals.filter((t) => t.branch === 'main').length === 4);
  check(s.terminals.length === 5, 'five terminals open');

  await send({ cmd: 'tab', op: 'color', index: 0, value: 'blue' });
  s = await state(send);
  check(s.terminals[0].color === 'blue', 'a terminal can be given a colour');

  await send({ cmd: 'tab', op: 'copy_path', index: 2 });
  const clip = execFileSync('pbpaste', { encoding: 'utf8' });
  check(clip === path.join(app, 'tests'), `Copy path puts the folder on the clipboard (${clip})`);

  await send({ cmd: 'tab', op: 'group_project', index: 0 });
  s = await state(send);
  const g1 = s.groups[0];
  check(s.groups.length === 1 && g1.name === 'demo-app' && g1.color, `grouping a project creates a coloured group named after it (${JSON.stringify(g1)})`);
  check(s.terminals.filter((t) => t.group === g1?.id).map((t) => t.id).sort().join() === 'a1,a2', 'both demo-app terminals are in the group');
  check(ids(s).startsWith('a1,a2'), `a project's terminals sit together (${ids(s)})`);

  await send({ cmd: 'tab', op: 'group_project', index: s.terminals.findIndex((t) => t.id === 'b1') });
  s = await state(send);
  check(s.groups.length === 2 && s.groups[1].name === 'blog' && s.groups[1].color !== g1.color, 'a second project gets its own group with a different colour');
  check(ids(s) === 'a1,a2,b1,b2,h1', `each project's terminals are together (${ids(s)})`);

  // From the project's first tab, not its last: the new one still goes at the end (#31).
  await send({ cmd: 'action', name: 'select_terminal:0' });
  await send({ cmd: 'action', name: 'new_terminal' });
  s = await waitFor(send, (w) => w.terminals.length === 6 && w.terminals[2]?.active);
  const added = s.terminals.find((t) => !terms.some((x) => x.id === t.id));
  check(added?.group === g1.id && s.terminals.findIndex((t) => t.id === added.id) === 2, `⌘T adds a tab at the end of the project (${ids(s)})`);
  check(ids(s).startsWith('a1,a2,') && added?.active, 'the tabs already open keep their order, and the new one is shown');

  // New terminal in folder, from a project's tab: the new terminal is in no group, so it goes after the last
  // terminal in no group, and the projects keep their order. The test gives the folder its picker would return.
  await send({ cmd: 'action', name: 'new_terminal_in_folder', path: blog });
  s = await waitFor(send, (w) => w.terminals.length === 7 && w.terminals[6]?.active);
  const loose = s.terminals.find((t) => !terms.some((x) => x.id === t.id) && t.id !== added.id);
  check(!loose?.group && ids(s) === `a1,a2,${added.id},b1,b2,h1,${loose?.id}`, `New terminal in folder goes after the last terminal in no group (${ids(s)})`);
  await send({ cmd: 'action', name: 'close_terminal' });
  s = await waitFor(send, (w) => w.terminals.length === 6);

  await send({ cmd: 'tab', op: 'move', index: s.terminals.findIndex((t) => t.id === 'h1'), value: s.groups[1].id });
  s = await state(send);
  check(ids(s).endsWith('b1,b2,h1') && s.terminals.at(-1).group === s.groups[1].id, 'Move to project puts the terminal with that project');

  await send({ cmd: 'tab', op: 'group_color', index: 0, value: 'pink' });
  s = await state(send);
  check(s.groups[0].color === 'pink', 'a project can be recoloured');
  await shot(send, 'tabs-1-projects.png');

  // Real pointer events: right-click the first tab, then the first project, then the project's ⋯ button.
  await send({ cmd: 'mouse', kind: 'move', x: 600, y: 400 });
  s = await state(send);
  const tab = s.tabRects[0];
  const project = s.rail[0];
  await send({ cmd: 'mouse', x: tab.x + tab.w / 2, y: tab.y + tab.h / 2, button: 'right' });
  await shot(send, 'tabs-2-context-menu.png');
  await send({ cmd: 'key', key: 'escape' });
  await sleep(200);
  await send({ cmd: 'mouse', x: project.x + 40, y: project.y + project.h / 2, button: 'right' });
  await shot(send, 'tabs-2c-project-menu.png');
  await send({ cmd: 'key', key: 'escape' });
  await sleep(200);
  await send({ cmd: 'mouse', x: project.x + project.w - 20, y: project.y + 14 });
  await shot(send, 'tabs-3-more-menu.png');
  await send({ cmd: 'key', key: 'escape' });
  await sleep(200);

  await send({ cmd: 'tab', op: 'rename', index: 0 });
  s = await waitFor(send, (w) => w.renaming === 'terminal', 2000);
  await sleep(600);
  s = await state(send);
  check(s.renaming === 'terminal', 'Rename from the menu opens an editable name that stays open');
  await shot(send, 'tabs-4-rename.png');
  await send({ cmd: 'key', key: 'enter' });

  // Remove from project, for each of demo-app's three terminals: its project goes, its terminals stay open.
  for (const id of s.terminals.filter((t) => t.group === g1.id).map((t) => t.id)) {
    s = await state(send);
    await send({ cmd: 'tab', op: 'move', index: s.terminals.findIndex((t) => t.id === id), value: null });
  }
  s = await state(send);
  check(s.groups.length === 1 && s.terminals.length === 6 && s.terminals.filter((t) => t.group).length === 3, 'a project whose terminals all leave it is gone; they stay open');

  await send({ cmd: 'quit' });
  close();
  await new Promise((r) => child.once('exit', r));
  const saved = JSON.parse(fs.readFileSync(path.join(ud, 'state.json'), 'utf8')).workspaces[0];
  check(saved.groups.length === 1 && saved.groups[0].name === 'blog' && saved.groups[0].color, 'projects are saved with the workspace');
  check(saved.terminals.find((t) => t.id === 'a1').color === 'blue', 'colours are saved with the workspace');

  child = launch();
  ({ send, close } = await connect());
  s = await waitFor(send, (w) => w.terminals.length === 6);
  check(s.groups.length === 1 && s.terminals.filter((t) => t.group === s.groups[0].id).length === 3, 'relaunch restores projects');
  check(s.terminals.find((t) => t.id === 'a1').color === 'blue', 'relaunch restores colours');
  await shot(send, 'tabs-5-relaunch.png');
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
