// Checks dragging in the project list through the control socket (TERN_TEST=1), with real mouse drags: projects
// dragged up and down the list, sections that hold projects (a project dragged into one, next to one inside it or
// out of it, a whole section dragged), tabs dragged along the tab bar, onto another project or past the end of the
// list. The order and the sections are saved. Then with the projects on top: projects and sections dragged across
// the bar, a section folded away with a click, and a tab dropped on a project there, taking its project's open
// files along. Then projects with no terminal: dragged, dropped in a section and out of it, and given a tab.
// Build first: cargo build --features test-support   Usage: node tests/drag.mjs [binary]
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
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-drag-'));
const ud = path.join(work, 'ud');
const dir = (name) => path.join(work, name);
for (const d of ['api', 'web', 'blog', 'notes', 'ud']) fs.mkdirSync(dir(d));
const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.5 };
const terms = [
  { id: 'a1', cwd: dir('api'), title: 'server', group: 'g1' },
  { id: 'a2', cwd: dir('api'), title: 'tests', group: 'g1' },
  { id: 'w1', cwd: dir('web'), group: 'g2' },
  { id: 'b1', cwd: dir('blog'), group: 'g3' },
  { id: 'n1', cwd: dir('notes'), group: 'g4' },
];
const groups = [
  { id: 'g1', name: 'api', color: 'blue' },
  { id: 'g2', name: 'web', color: 'green' },
  { id: 'g3', name: 'blog', color: 'violet' },
  { id: 'g4', name: 'notes', color: 'orange' },
];
const stateFile = path.join(ud, 'state.json');
fs.writeFileSync(stateFile, JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'drag', folder: dir('api'), terminals: terms, groups, activeTerminalId: 'a1', openFiles: [], layout }] }));
fs.writeFileSync(path.join(ud, 'settings.json'), JSON.stringify({ terminalList: { showFolder: false, showBranch: false, showProgram: false } }));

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
  // A pointer move draws the window first, so the rows' places are those on screen now.
  const drawn = async () => {
    await send({ cmd: 'mouse', kind: 'move', x: 600, y: 400 });
    return state();
  };
  const shot = async (name) => {
    await sleep(300);
    await send({ cmd: 'screenshot', path: path.join(shots, name) });
  };
  const key = (k, mods) => send({ cmd: 'key', key: k, mods });
  // The list on the left as text: sections as "[name: project project]", projects by name.
  const list = (s) => {
    const out = [];
    for (const p of s.projects) {
      const last = out[out.length - 1];
      if (p.section && last?.section === p.section) last.names.push(p.name);
      else out.push({ section: p.section, names: [p.name] });
    }
    return out.map((b) => (b.section ? `[${b.section}: ${b.names.join(' ')}]` : b.names[0])).join(' ');
  };
  const rect = (s, kind, name, rows = s.rail) => rows.find((r) => r.kind === kind && r.name === name);
  // Drag one row (or tab) to just before, just after or onto another, or past the end of the list.
  const drag = async (from, to, where, opts = {}) => {
    const across = opts.across ?? false;
    const at = (r, f) => (across ? { x: r.x + r.w * f, y: r.y + r.h / 2 } : { x: r.x + 40, y: r.y + r.h * f });
    const a = at(from, 0.5);
    const past = across ? { x: to.x + to.w + 30, y: to.y + to.h / 2 } : { x: to.x + 40, y: to.y + to.h + 30 };
    const b = where === 'end' ? past : at(to, { before: 0.2, after: 0.8, into: 0.5 }[where]);
    return send({ cmd: 'mouse', kind: 'drag', x: a.x, y: a.y, to_x: b.x, to_y: b.y, hold: opts.hold });
  };
  const order = (s) => s.terminals.map((t) => t.id).join(' ');

  let s = await drawn();
  check(list(s) === 'api web blog notes', `the projects as saved (${list(s)})`);
  check(s.rail.length === 4 && s.rail.every((r) => r.kind === 'project' && r.h > 0), `the list's rows are drawn (${JSON.stringify(s.rail.map((r) => r.name))})`);

  // Projects dragged up and down the list; their terminals move with them.
  await drag(rect(s, 'project', 'notes'), rect(s, 'project', 'api'), 'before', { hold: true });
  await shot('drag-1-project.png');
  const mid = await state();
  check(list(mid) === 'api web blog notes', 'nothing moves until the project is let go');
  await send({ cmd: 'mouse', kind: 'release', x: mid.rail[0].x + 40, y: mid.rail[0].y + mid.rail[0].h * 0.2 });
  s = await drawn();
  check(list(s) === 'notes api web blog', `a project dropped above another goes before it (${list(s)})`);
  check(order(s) === 'n1 a1 a2 w1 b1', `and its terminals with it (${order(s)})`);
  await drag(rect(s, 'project', 'api'), rect(s, 'project', 'blog'), 'after');
  s = await drawn();
  check(list(s) === 'notes web blog api', `a project dropped below another goes after it (${list(s)})`);
  check(s.terminals.find((t) => t.active)?.id === 'a1', 'the terminal shown stays shown');

  // A section, named as it is made.
  await send({ cmd: 'project', op: 'new_section', index: 1 });
  s = await state();
  for (let i = 0; i < 5 && s.renaming !== 'section'; i++) {
    await sleep(150);
    s = await state();
  }
  check(s.renaming === 'section', 'a new section is named as it is made');
  await key('enter');
  s = await drawn();
  check(list(s) === 'notes [New section: web] blog api', `"New section…" files the project under it (${list(s)})`);

  // Dropped on a section's header, a project goes in at its end; dropped next to a project in a section, it
  // goes in there; dropped next to a project in no section, it leaves its section.
  await drag(rect(s, 'project', 'blog'), rect(s, 'section', 'New section'), 'into', { hold: true });
  await shot('drag-2-into-section.png');
  s = await state();
  await send({ cmd: 'mouse', kind: 'release', x: rect(s, 'section', 'New section').x + 40, y: rect(s, 'section', 'New section').y + 13 });
  s = await drawn();
  check(list(s) === 'notes [New section: web blog] api', `a project dropped on a section goes into it (${list(s)})`);
  await drag(rect(s, 'project', 'api'), rect(s, 'project', 'web'), 'before');
  s = await drawn();
  check(list(s) === 'notes [New section: api web blog]', `a project dropped next to one in a section joins it there (${list(s)})`);
  await drag(rect(s, 'project', 'blog'), rect(s, 'project', 'notes'), 'after');
  s = await drawn();
  check(list(s) === 'notes blog [New section: api web]', `dropped next to a project in no section, it leaves the section (${list(s)})`);

  // A whole section dragged, with its projects.
  await drag(rect(s, 'section', 'New section'), rect(s, 'project', 'notes'), 'before');
  s = await drawn();
  check(list(s) === '[New section: api web] notes blog', `a section moves with its projects (${list(s)})`);
  check(order(s) === 'a1 a2 w1 n1 b1', `and their terminals (${order(s)})`);
  await shot('drag-3-section-moved.png');

  // A click on the header hides the section's projects; the one holding the active terminal still shows it.
  const header = rect(s, 'section', 'New section');
  await send({ cmd: 'mouse', x: header.x + 60, y: header.y + header.h / 2 });
  s = await drawn();
  check(s.sections[0]?.collapsed && s.rail.map((r) => r.name).join() === 'New section,notes,blog', `a click hides the section's projects (${s.rail.map((r) => r.name)})`);
  await shot('drag-4-section-hidden.png');
  await send({ cmd: 'project', op: 'toggle_section', section: 0 });

  // Tabs dragged along the tab bar.
  s = await drawn();
  check(JSON.stringify(s.tabBar) === '["server","tests"]', `the project's tabs (${JSON.stringify(s.tabBar)})`);
  await drag(rect(s, 'term', 'tests', s.tabRects), rect(s, 'term', 'server', s.tabRects), 'before', { across: true, hold: true });
  await shot('drag-5-tab.png');
  s = await state();
  const server = rect(s, 'term', 'server', s.tabRects);
  await send({ cmd: 'mouse', kind: 'release', x: server.x + server.w * 0.2, y: server.y + server.h / 2 });
  s = await drawn();
  check(JSON.stringify(s.tabBar) === '["tests","server"]', `a tab dropped before another goes before it (${JSON.stringify(s.tabBar)})`);

  // A tab dropped on another project moves the terminal there.
  await drag(rect(s, 'term', 'tests', s.tabRects), rect(s, 'project', 'notes'), 'into');
  s = await drawn();
  check(s.terminals.find((t) => t.id === 'a2')?.group === 'g4' && list(s) === '[New section: api web] notes blog', `a tab dropped on a project joins it (${s.terminals.find((t) => t.id === 'a2')?.group})`);
  check(s.projects.find((p) => p.name === 'notes')?.count === 2 && JSON.stringify(s.tabBar) === '["server"]', `the counts and tabs follow (${JSON.stringify(s.tabBar)})`);
  // Past the end of the list, the only tab of a project takes its project out of its section, to the end.
  await drag(rect(s, 'term', 'server', s.tabRects), s.rail[s.rail.length - 1], 'end');
  s = await drawn();
  check(list(s) === '[New section: web] notes blog api', `a tab dropped past the end of the list ends up last (${list(s)})`);

  // Saved: the order, the sections and which project each is in.
  await sleep(1200);
  const saved = JSON.parse(fs.readFileSync(stateFile, 'utf8')).workspaces[0];
  check(saved.sections?.length === 1 && saved.sections[0].name === 'New section', `sections are saved (${JSON.stringify(saved.sections)})`);
  check(saved.groups.find((g) => g.id === 'g2')?.section === saved.sections?.[0]?.id && !saved.groups.find((g) => g.id === 'g1')?.section, 'with the projects filed under them');
  check(saved.terminals.map((t) => t.id).join(' ') === 'w1 n1 a2 b1 a1', `and the order (${saved.terminals.map((t) => t.id).join(' ')})`);

  // Removing a section keeps its projects where they are.
  await send({ cmd: 'project', op: 'remove_section', section: 0 });
  s = await drawn();
  check(list(s) === 'web notes blog api' && s.sections.length === 0, `removing a section keeps its projects (${list(s)})`);

  // The projects on top: the same list in a row across the window, above the tabs.
  await send({ cmd: 'settings', op: 'projects', value: 'top' });
  s = await drawn();
  const row = (s) => s.rail.every((r, i) => Math.abs(r.y - s.rail[0].y) < 1 && (i === 0 || r.x > s.rail[i - 1].x));
  check(s.projectsOnTop && list(s) === 'web notes blog api' && row(s) && s.rail[0].y < s.tabRects[0]?.y,
    `on top, the projects are a row above the tabs (${s.rail.map((r) => `${r.name}@${Math.round(r.x)},${Math.round(r.y)}`).join(' ')})`);
  // Dragged across: before and after another.
  await drag(rect(s, 'project', 'api'), rect(s, 'project', 'web'), 'before', { across: true, hold: true });
  await shot('drag-6-top-project.png');
  s = await state();
  const web = rect(s, 'project', 'web');
  await send({ cmd: 'mouse', kind: 'release', x: web.x + web.w * 0.2, y: web.y + web.h / 2 });
  s = await drawn();
  check(list(s) === 'api web notes blog', `on top, a project dropped before another goes before it (${list(s)})`);
  await drag(rect(s, 'project', 'api'), rect(s, 'project', 'notes'), 'after', { across: true });
  s = await drawn();
  check(list(s) === 'web notes api blog', `and one dropped after another goes after it (${list(s)})`);
  // A section on top: its name comes before its projects; a project dropped on it goes in, a click folds them away.
  await send({ cmd: 'project', op: 'new_section', index: 1 });
  for (let i = 0; i < 5 && (await state()).renaming !== 'section'; i++) await sleep(150);
  await key('enter');
  s = await drawn();
  check(list(s) === 'web [New section: notes] api blog' && s.rail.map((r) => r.kind).join(' ') === 'project section project project project',
    `on top, a section comes before its projects (${s.rail.map((r) => `${r.kind}:${r.name}`).join(' ')})`);
  await drag(rect(s, 'project', 'blog'), rect(s, 'section', 'New section'), 'into', { across: true });
  s = await drawn();
  check(list(s) === 'web [New section: notes blog] api', `on top, a project dropped on a section goes into it (${list(s)})`);
  await drag(rect(s, 'section', 'New section'), rect(s, 'project', 'web'), 'before', { across: true });
  s = await drawn();
  check(list(s) === '[New section: notes blog] web api', `on top, a section moves with its projects (${list(s)})`);
  const chip = rect(s, 'section', 'New section');
  await send({ cmd: 'mouse', x: chip.x + chip.w / 2, y: chip.y + chip.h / 2 });
  s = await drawn();
  check(s.sections[0]?.collapsed && s.rail.map((r) => r.name).join() === 'New section,web,api', `on top, a click on a section hides its projects (${s.rail.map((r) => r.name)})`);
  await shot('drag-7-top-section.png');
  await send({ cmd: 'project', op: 'toggle_section', section: 0 });

  // A tab dropped on a project on top moves the terminal there; a project left empty is gone, and its open files go
  // where its terminal went.
  fs.writeFileSync(path.join(dir('web'), 'index.html'), '<p>web</p>\n');
  s = await state();
  await send({ cmd: 'project', op: 'select', index: s.projects.findIndex((p) => p.name === 'web') });
  await send({ cmd: 'open', path: path.join(dir('web'), 'index.html') });
  for (let i = 0; i < 40 && !(await state()).tabs.includes('index.html'); i++) await sleep(100);
  s = await drawn();
  check(JSON.stringify(s.tabs) === '["index.html"]' && JSON.stringify(s.tabBar) === '["web"]', `web has a file open (${JSON.stringify(s.tabs)} ${JSON.stringify(s.tabBar)})`);
  await drag(rect(s, 'term', 'web', s.tabRects), rect(s, 'project', 'blog'), 'into', { across: true });
  s = await drawn();
  check(s.terminals.find((t) => t.id === 'w1')?.group === 'g3', `on top, a tab dropped on a project joins it (${s.terminals.find((t) => t.id === 'w1')?.group})`);
  check(!s.groups.some((g) => g.id === 'g2') && !s.projects.some((p) => p.name === 'web'), 'the project it left, now empty, is gone');
  check(s.tabs.includes('index.html'), `and its open files go with it (${JSON.stringify(s.tabs)})`);
  await shot('drag-8-top-tab.png');

  // A project whose terminals were closed drags like the others, next to one with terminals or past the end.
  const counts = (s) => s.projects.map((p) => `${p.name}:${p.count}`).join(' ');
  await send({ cmd: 'settings', op: 'projects', value: 'left' });
  await send({ cmd: 'project', op: 'remove_section', section: 0 });
  await send({ cmd: 'project', op: 'close_terminals', index: 1 });
  await send({ cmd: 'prompt', answer: 'Close' });
  s = await drawn();
  check(counts(s) === 'notes:2 blog:0 api:1', `a project whose terminals were closed keeps its place (${counts(s)})`);
  await drag(rect(s, 'project', 'blog'), rect(s, 'project', 'notes'), 'before');
  s = await drawn();
  check(counts(s) === 'blog:0 notes:2 api:1', `an empty project is dragged before another (${counts(s)})`);
  await drag(rect(s, 'project', 'blog'), rect(s, 'project', 'notes'), 'after');
  s = await drawn();
  check(counts(s) === 'notes:2 blog:0 api:1', `and after it (${counts(s)})`);
  await drag(rect(s, 'project', 'notes'), rect(s, 'project', 'blog'), 'after');
  s = await drawn();
  check(counts(s) === 'blog:0 notes:2 api:1', `a project is dragged after an empty one (${counts(s)})`);
  await drag(rect(s, 'project', 'blog'), s.rail[s.rail.length - 1], 'end');
  s = await drawn();
  check(counts(s) === 'notes:2 api:1 blog:0', `an empty project dropped past the end is last (${counts(s)})`);
  await drag(rect(s, 'project', 'notes'), s.rail[s.rail.length - 1], 'end');
  s = await drawn();
  check(counts(s) === 'api:1 blog:0 notes:2', `and one dropped there after it is after it (${counts(s)})`);

  // A tab dropped on an empty project is its first terminal, and the project stays where it is.
  await send({ cmd: 'project', op: 'select', index: 2 });
  s = await drawn();
  await drag(s.tabRects[1], rect(s, 'project', 'blog'), 'into');
  s = await drawn();
  check(counts(s) === 'api:1 blog:1 notes:1', `a tab dropped on an empty project joins it (${counts(s)})`);

  // Into a section by its header, with the section as it moves, and out of it by its menu.
  await send({ cmd: 'project', op: 'close_terminals', index: 1 });
  await send({ cmd: 'prompt', answer: 'Close' });
  await send({ cmd: 'project', op: 'new_section', index: 0 });
  for (let i = 0; i < 5 && (await state()).renaming !== 'section'; i++) await sleep(150);
  await key('enter');
  s = await drawn();
  check(list(s) === '[New section: api] blog notes', `a section above an empty project (${list(s)})`);
  await drag(rect(s, 'project', 'blog'), rect(s, 'section', 'New section'), 'into');
  s = await drawn();
  check(list(s) === '[New section: api blog] notes', `an empty project dropped on a section goes into it (${list(s)})`);
  await drag(rect(s, 'section', 'New section'), rect(s, 'project', 'notes'), 'after');
  s = await drawn();
  check(list(s) === 'notes [New section: api blog]', `and moves with it (${list(s)})`);
  await send({ cmd: 'project', op: 'to_section', index: 1, value: null });
  s = await drawn();
  check(list(s) === 'notes [New section: blog] api', `taken out of a section, a project goes after it (${list(s)})`);
  await drag(rect(s, 'section', 'New section'), rect(s, 'project', 'notes'), 'before');
  s = await drawn();
  check(list(s) === '[New section: blog] notes api', `a section with only an empty project moves too (${list(s)})`);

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
