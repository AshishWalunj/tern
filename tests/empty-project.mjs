// Checks a project with no terminal through the control socket (TERN_TEST=1): closing a project's last terminal
// (or its shell exiting) keeps the project in the list, on screen, with its open files and its panel, while a project
// emptied by moving its terminals away goes as before. It is selected, gets terminals and keeps its place like any
// other, leaves only with Close project (an unsaved file moves on), and comes back after a restart.
// Build first: cargo build --features test-support   Usage: node tests/empty-project.mjs [binary]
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
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-empty-'));
const failures = [];
const check = (ok, what) => { console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`); if (!ok) failures.push(what); };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const repo = (name, files) => {
  const dir = path.join(work, name);
  fs.mkdirSync(dir, { recursive: true });
  for (const f of files) fs.writeFileSync(path.join(dir, f), `# ${f}\n`);
  execFileSync('git', ['-C', dir, 'init', '-q', '-b', 'main']);
  return dir;
};
const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.5 };

async function launch(ud) {
  const child = spawn(bin, [], { env: { ...process.env, TERN_USER_DATA: ud, TERN_TEST: '1' }, stdio: 'ignore' });
  let send;
  for (let i = 0; i < 100 && !send; i++) {
    await sleep(100);
    try {
      const c = await new Promise((res, rej) => { const s = net.connect(path.join(ud, 'tern.sock'), () => res(s)); s.once('error', rej); });
      let buf = ''; const w = [];
      c.on('data', (d) => { buf += d; let i; while ((i = buf.indexOf('\n')) >= 0) { const l = buf.slice(0, i); buf = buf.slice(i + 1); w.shift()(JSON.parse(l)); } });
      send = (o) => new Promise((r) => { w.push(r); c.write(JSON.stringify(o) + '\n'); });
    } catch {}
  }
  if (!send) throw new Error('no control socket');
  const state = async () => (await send({ cmd: 'state' })).workspaces[0];
  const waitFor = async (pred, ms = 6000) => { const t0 = Date.now(); let s; while (Date.now() - t0 < ms) { s = await state(); if (s && pred(s)) return s; await sleep(100); } return s; };
  const quit = async () => { await sleep(700); await send({ cmd: 'quit' }); await sleep(600); child.kill(); try { fs.rmSync(path.join(ud, 'tern.sock')); } catch {} };
  return { send, state, waitFor, quit };
}
const setup = (name, ws, settings = {}) => {
  const ud = path.join(work, name);
  fs.mkdirSync(ud, { recursive: true });
  fs.writeFileSync(path.join(ud, 'state.json'), JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name, layout, openFiles: [], ...ws }] }));
  fs.writeFileSync(path.join(ud, 'settings.json'), JSON.stringify({ ...settings, checkForUpdates: false }));
  return ud;
};
const proj = (s) => s.projects.map((p) => `${p.name}:${p.count}${p.active ? '*' : ''}`).join(' ');

try {
  const A = repo('A', ['a.md']);
  const B = repo('B', ['b.md']);
  const C = repo('C', ['c.md']);

  // Closing a project's last terminal keeps the project, its file and its panel.
  {
    const ud = setup('keeps', { folder: A, activeTerminalId: 'a',
      terminals: [{ id: 'a', cwd: A, group: 'gA' }, { id: 'b', cwd: B, group: 'gB' }, { id: 'b2', cwd: B, group: 'gB' }],
      groups: [{ id: 'gA', name: 'A', color: 'blue' }, { id: 'gB', name: 'B' }] });
    const t = await launch(ud);
    await t.waitFor((s) => s.terminals.length === 3);
    await t.send({ cmd: 'open', path: path.join(A, 'a.md') });
    await t.send({ cmd: 'action', name: 'toggle_files' });
    await t.waitFor((s) => s.tabs.includes('a.md') && s.panel === 'files');
    await t.send({ cmd: 'action', name: 'close_terminal' });
    let s = await t.waitFor((s) => s.terminals.length === 2);
    await sleep(300);
    s = await t.state();
    check(proj(s) === 'A:0* B:2', `the project stays in the list and on screen (${proj(s)})`);
    check(!s.terminals.some((x) => x.active), 'no other project\'s terminal takes the screen');
    check(s.emptyScreen === 'No terminal open in A.', `the screen says which project has no terminal (${s.emptyScreen})`);
    await t.send({ cmd: 'mouse', kind: 'move', x: 600, y: 400 });
    await t.send({ cmd: 'screenshot', path: path.join(shots, 'empty-project-1.png') });
    // ⌘W has nothing of this project left to close, and other projects still run: the window stays.
    await t.send({ cmd: 'action', name: 'close_tab' });
    await t.waitFor((s) => s.tabs.length === 0);
    await t.send({ cmd: 'action', name: 'close_tab' });
    await sleep(400);
    check((await t.send({ cmd: 'windows' })).open === 1 && (await t.state())?.terminals.length === 2, '⌘W on an empty project leaves the window and the other terminals alone');
    await t.send({ cmd: 'open', path: path.join(A, 'a.md') });
    s = await t.waitFor((s) => s.tabs.includes('a.md'));
    check(JSON.stringify(s.tabs) === '["a.md"]' && s.panel === 'files', `its file and panel stay (${JSON.stringify(s.tabs)} ${s.panel})`);
    check(s.groups.find((g) => g.id === 'gA')?.folder === A, 'it keeps its folder');
    // Another project and back: the empty one is a row like any other.
    await t.send({ cmd: 'project', op: 'select', index: 1 });
    s = await t.waitFor((s) => s.projects[1].active);
    check(proj(s) === 'A:0 B:2*' && s.terminals.some((x) => x.active) && s.tabs.length === 0, `B shows its own tabs and files (${proj(s)})`);
    await t.send({ cmd: 'project', op: 'select', index: 0 });
    s = await t.waitFor((s) => s.projects[0].active);
    check(proj(s) === 'A:0* B:2' && s.tabBar.length === 0 && JSON.stringify(s.tabs) === '["a.md"]', `A comes back empty, with its file (${proj(s)} ${JSON.stringify(s.tabs)})`);
    check(s.files.includes('a.md'), `its file browser shows its folder (${JSON.stringify(s.files)})`);
    // ⌘T by a real key: the screen with no terminal still hears the keyboard.
    await t.send({ cmd: 'key', key: 't', mods: 'cmd' });
    s = await t.waitFor((s) => s.terminals.length === 3);
    const fresh = s.terminals.find((x) => x.active);
    check(fresh?.group === 'gA' && fresh?.cwd === A, `⌘T opens a terminal in the empty project's folder (${fresh?.group} ${fresh?.cwd})`);
    check(proj(s) === 'A:1* B:2', `and the project stays first in the list (${proj(s)})`);
    check(s.emptyScreen === null, 'with a terminal open the screen is the terminal');
    await t.send({ cmd: 'action', name: 'close_terminal' });
    await t.waitFor((s) => s.terminals.length === 2);
    // And after ⌘W has closed the file the keyboard was in.
    await t.send({ cmd: 'mouse', kind: 'move', x: 1300, y: 300 });
    await t.send({ cmd: 'mouse', x: 1300, y: 300 });
    await t.send({ cmd: 'mouse', kind: 'move', x: 1300, y: 310 });
    await t.send({ cmd: 'key', key: 'w', mods: 'cmd' });
    s = await t.waitFor((s) => s.tabs.length === 0);
    check(s.tabs.length === 0, `⌘W closes the file (${JSON.stringify(s.tabs)})`);
    await t.send({ cmd: 'key', key: 't', mods: 'cmd' });
    s = await t.waitFor((s) => s.terminals.length === 3);
    check(proj(s) === 'A:1* B:2', `and ⌘T still opens a terminal (${proj(s)})`);
    await t.send({ cmd: 'action', name: 'close_terminal' });
    await t.waitFor((s) => s.terminals.length === 2);
    // New terminal in its own menu, while another project is on screen: it opens in the empty project's folder.
    await t.send({ cmd: 'project', op: 'select', index: 1 });
    await t.waitFor((s) => s.projects[1].active);
    await t.send({ cmd: 'project', op: 'new_terminal', index: 0 });
    s = await t.waitFor((s) => s.terminals.length === 3 && s.terminals.some((x) => x.active && x.group === 'gA'));
    const menu = s.terminals.find((x) => x.active);
    check(menu?.cwd === A && proj(s) === 'A:1* B:2', `New terminal on an empty project opens in its folder, and it stays first (${menu?.cwd}, ${proj(s)})`);
    await t.send({ cmd: 'action', name: 'close_terminal' });
    await t.waitFor((s) => s.terminals.length === 2);
    // "Open a terminal here" in its file browser: the terminal is the project's.
    await t.send({ cmd: 'explorer', op: 'terminal', dir: A });
    s = await t.waitFor((s) => s.terminals.length === 3 && s.terminals.some((x) => x.active));
    check(proj(s) === 'A:1* B:2', `a terminal opened from its files joins it (${proj(s)})`);
    await t.send({ cmd: 'action', name: 'close_terminal' });
    await t.waitFor((s) => s.terminals.length === 2);
    // The keyboard comes back to the window when the Settings page closes over an empty project.
    await t.send({ cmd: 'settings_page', op: 'open' });
    await t.send({ cmd: 'settings_page', op: 'close' });
    await t.send({ cmd: 'key', key: 't', mods: 'cmd' });
    s = await t.waitFor((s) => s.terminals.length === 3);
    check(proj(s) === 'A:1* B:2', `⌘T still works after Settings was open (${proj(s)})`);
    await t.send({ cmd: 'action', name: 'close_terminal' });
    await t.waitFor((s) => s.terminals.length === 2);
    // Its folder opened from outside shows it rather than adding it again.
    await t.send({ cmd: 'project', op: 'select', index: 1 });
    await t.waitFor((s) => s.projects[1].active);
    await t.send({ cmd: 'open_urls', urls: [`file://${A}/`] });
    s = await t.waitFor((s) => s.projects[0].active);
    await sleep(300);
    s = await t.state();
    check(proj(s) === 'A:0* B:2', `its folder dropped on the Dock icon shows it (${proj(s)})`);
    // The collapsed list keeps a square for it, and ⌘1 shows it.
    await t.send({ cmd: 'action', name: 'toggle_sidebar' });
    await t.send({ cmd: 'project', op: 'select', index: 1 });
    await t.send({ cmd: 'mouse', kind: 'move', x: 600, y: 400 });
    s = await t.waitFor((s) => s.railCollapsed && s.rail.length === 2);
    check(s.rail.length === 2, `the collapsed list has a square for each project (${s.rail.length})`);
    await t.send({ cmd: 'key', key: '1', mods: 'cmd' });
    s = await t.waitFor((s) => s.projects[0].active);
    check(proj(s) === 'A:0* B:2', `⌘1 shows the empty project (${proj(s)})`);
    await t.send({ cmd: 'action', name: 'toggle_sidebar' });
    // Moving a project's only terminal away still takes the project with it: only closing keeps it.
    await t.send({ cmd: 'tab', index: 1, op: 'new_group' });
    s = await t.waitFor((s) => s.projects.length === 3);
    const lone = s.terminals[1].group;
    await t.send({ cmd: 'tab', index: 1, op: 'move', value: 'gB' });
    s = await t.waitFor((s) => !s.groups.some((g) => g.id === lone));
    check(proj(s).startsWith('A:0') && s.projects.length === 2, `a project emptied by moving its terminal goes (${proj(s)})`);
    // Taken out of its project, a terminal stays next to it rather than going to the end of the list.
    await t.send({ cmd: 'project', op: 'new', path: C });
    await t.waitFor((s) => s.terminals.length === 3);
    await t.send({ cmd: 'tab', index: 1, op: 'move' });
    s = await t.waitFor((s) => s.terminals[1].group === null);
    check(proj(s) === 'A:0 B:1 B:1 C:1*', `Remove from project leaves a terminal beside it (${proj(s)})`);
    await t.send({ cmd: 'tab', index: 1, op: 'move', value: 'gB' });
    await t.send({ cmd: 'project', op: 'close', index: 2 });
    await t.send({ cmd: 'prompt', answer: 'Close' });
    await t.waitFor((s) => s.projects.length === 2);
    await t.send({ cmd: 'project', op: 'select', index: 0 });
    await t.waitFor((s) => s.projects[0].active);
    // A terminal moved into the empty project on screen is shown there.
    await t.send({ cmd: 'tab', index: 1, op: 'move', value: 'gA' });
    s = await t.waitFor((s) => s.terminals.some((x) => x.active));
    check(proj(s) === 'A:1* B:1' && s.emptyScreen === null && s.terminals.find((x) => x.active)?.group === 'gA', `a terminal moved into it is shown (${proj(s)}, ${s.emptyScreen})`);
    await t.quit();
  }

  // The terminals in no group are a project too, and so is one whose shell exits.
  {
    const ud = setup('loose', { folder: C, activeTerminalId: 'x', terminals: [{ id: 'x', cwd: C }], groups: [] });
    const t = await launch(ud);
    await t.waitFor((s) => s.terminals.length === 1 && s.terminals[0].screen.trim().length > 0);
    await t.send({ cmd: 'type', text: 'exit\n' });
    const s = await t.waitFor((s) => s.terminals.length === 0);
    check(proj(s) === 'C:0*', `the project stays when its shell exits (${proj(s)})`);
    check(s.groups.length === 1 && s.groups[0].color === null && s.groups[0].folder === C, `as a project of its own, with no colour (${JSON.stringify(s.groups)})`);
    await t.quit();
  }

  // A folder opened with ⌘O has its terminals in no group: an emptied project above it stays above it, also after a
  // restart and when that folder's project is closed and opened again.
  {
    const ud = setup('order', { folder: A, activeTerminalId: 'a',
      terminals: [{ id: 'a', cwd: A, group: 'gA' }, { id: 'x', cwd: C }, { id: 'b', cwd: B, group: 'gB' }],
      groups: [{ id: 'gA', name: 'A' }, { id: 'gB', name: 'B' }] });
    let t = await launch(ud);
    await t.waitFor((s) => s.terminals.length === 3);
    await t.send({ cmd: 'action', name: 'close_terminal' });
    let s = await t.waitFor((s) => s.terminals.length === 2);
    check(proj(s) === 'A:0* C:1 B:1', `an emptied project stays above the terminals in no group (${proj(s)})`);
    await t.quit();
    t = await launch(ud);
    s = await t.waitFor((s) => s.projects.length === 3);
    check(proj(s) === 'A:0* C:1 B:1', `and after a restart (${proj(s)})`);
    await t.send({ cmd: 'project', op: 'close', index: 0 });
    s = await t.waitFor((s) => s.projects.length === 2);
    check(proj(s) === 'C:1* B:1', `closing it shows the next project (${proj(s)})`);
    await t.send({ cmd: 'action', name: 'close_terminal' });
    s = await t.waitFor((s) => s.terminals.length === 1);
    check(proj(s) === 'C:0* B:1', `the terminals in no group leave their project where it was (${proj(s)})`);
    await t.quit();
  }

  // An empty project at the end of the list stays there when the project above it is closed too, or made a group by a
  // colour or from its tabs.
  {
    const groups = [{ id: 'gA', name: 'A' }, { id: 'gB', name: 'B' }];
    const open = async (name, terminals, close) => {
      const t = await launch(setup(name, { folder: C, activeTerminalId: close, terminals, groups: groups.filter((g) => terminals.some((x) => x.group === g.id)) }));
      await t.waitFor((s) => s.terminals.length === terminals.length);
      await t.send({ cmd: 'action', name: 'close_terminal' });
      await t.waitFor((s) => s.terminals.length === terminals.length - 1);
      return t;
    };
    let t = await open('last', [{ id: 'x', cwd: C }, { id: 'b', cwd: B, group: 'gB' }], 'b');
    let s = await t.state();
    check(proj(s) === 'C:1 B:0*', `the second project is emptied first (${proj(s)})`);
    await t.send({ cmd: 'project', op: 'color', index: 0, value: 'red' });
    s = await t.waitFor((s) => s.groups.length === 2);
    check(proj(s) === 'C:1 B:0*', `a colour for the folder's project leaves it above (${proj(s)})`);
    await t.quit();
    t = await open('last2', [{ id: 'x', cwd: C }, { id: 'b', cwd: B, group: 'gB' }], 'b');
    await t.send({ cmd: 'project', op: 'select', index: 0 });
    await t.waitFor((s) => s.projects[0].active);
    await t.send({ cmd: 'action', name: 'close_terminal' });
    s = await t.waitFor((s) => s.terminals.length === 0);
    check(proj(s) === 'C:0* B:0', `and so does closing its last terminal (${proj(s)})`);
    await t.quit();
    const four = [{ id: 'a', cwd: A, group: 'gA' }, { id: 'a2', cwd: A, group: 'gA' }, { id: 'x', cwd: C }, { id: 'b', cwd: B, group: 'gB' }];
    t = await open('last3', four, 'b');
    await t.send({ cmd: 'tab', index: 2, op: 'group_project' });
    s = await t.waitFor((s) => s.groups.length === 3);
    check(proj(s) === 'A:2 C:1 B:0*', `so does making a folder's terminals a project (${proj(s)})`);
    await t.send({ cmd: 'tab', index: 1, op: 'new_group' });
    s = await t.waitFor((s) => s.groups.length === 4);
    check(proj(s) === 'A:1 A:1 C:1 B:0*', `a tab's New project goes beside the one it left (${proj(s)})`);
    await t.send({ cmd: 'key', key: 'enter' });
    await t.send({ cmd: 'tab', index: 1, op: 'move' });
    s = await t.waitFor((s) => s.terminals[1].group === null);
    await sleep(300);
    s = await t.state();
    check(proj(s) === 'A:1 A:1 C:1 B:0*', `and one taken out of its project takes its place (${proj(s)})`);
    await t.quit();
  }

  // A project added on a folder inside a repository keeps both: the repository in its panels, the folder for its
  // terminals. Adding that folder again opens a terminal in it, and opening it from outside shows it.
  {
    const web = path.join(A, 'packages', 'web');
    fs.mkdirSync(web, { recursive: true });
    const ud = setup('inside', { folder: B, activeTerminalId: 'b', terminals: [{ id: 'b', cwd: B, group: 'gB' }], groups: [{ id: 'gB', name: 'B' }] });
    let t = await launch(ud);
    await t.waitFor((s) => s.terminals.length === 1);
    await t.send({ cmd: 'project', op: 'new', path: web });
    await t.waitFor((s) => s.terminals.length === 2 && s.projects[1]?.active && s.terminals[1].branch);
    await t.send({ cmd: 'action', name: 'toggle_files' });
    await t.send({ cmd: 'action', name: 'new_terminal' });
    await t.waitFor((s) => s.terminals.length === 3);
    for (const n of [2, 1]) {
      await t.send({ cmd: 'action', name: 'close_terminal' });
      await t.waitFor((s) => s.terminals.length === n);
    }
    await t.quit();
    t = await launch(ud);
    let s = await t.waitFor((s) => s.projects[1]?.active && s.files.includes('a.md'));
    check(proj(s) === 'B:1 web:0*' && s.files.includes('a.md') && s.files.includes('packages'), `its files are the repository's (${proj(s)} ${JSON.stringify(s.files)})`);
    await t.send({ cmd: 'key', key: 't', mods: 'cmd' });
    s = await t.waitFor((s) => s.terminals.length === 2);
    check(s.terminals.find((x) => x.active)?.cwd === web, `⌘T opens in the folder it was added on (${s.terminals.find((x) => x.active)?.cwd})`);
    await t.send({ cmd: 'action', name: 'close_terminal' });
    await t.waitFor((s) => s.terminals.length === 1);
    await t.send({ cmd: 'project', op: 'select', index: 0 });
    await t.waitFor((s) => s.projects[0].active);
    await t.send({ cmd: 'open_urls', urls: [`file://${web}/`] });
    s = await t.waitFor((s) => s.projects[1]?.active);
    await sleep(300);
    s = await t.state();
    check(proj(s) === 'B:1 web:0*', `opening that folder from outside shows it (${proj(s)})`);
    check(s.files.includes('packages'), `still with the repository's files, though its terminal closed at once (${JSON.stringify(s.files)})`);
    await t.send({ cmd: 'project', op: 'new', path: A });
    s = await t.waitFor((s) => s.terminals.length === 2);
    check(proj(s) === 'B:1 web:0 A:1*', `adding the repository itself is another project (${proj(s)})`);
    await t.send({ cmd: 'project', op: 'close', index: 2 });
    await t.send({ cmd: 'prompt', answer: 'Close' });
    await t.waitFor((s) => s.projects.length === 2);
    await t.send({ cmd: 'project', op: 'new', path: web });
    s = await t.waitFor((s) => s.terminals.length === 2);
    check(proj(s) === 'B:1 web:1*', `adding it again opens a terminal in it, not a second project (${proj(s)})`);
    await t.quit();
  }

  // A section open as a workspace whose projects are all empty: removing the section leaves the first of them shown.
  {
    const ud = setup('section', { folder: C, shown: 'section:sx', terminals: [{ id: 'c', cwd: C, group: 'gC' }],
      groups: [{ id: 'gA', name: 'A', folder: A, section: 'sx' }, { id: 'gB', name: 'B', folder: B, section: 'sx' }, { id: 'gC', name: 'C' }],
      sections: [{ id: 'sx', name: 'S' }] }, { terminalList: { workspaces: true } });
    const t = await launch(ud);
    await t.waitFor((s) => s.workspace === 'S');
    await t.send({ cmd: 'action', name: 'toggle_files' });
    let s = await t.waitFor((s) => s.files.length > 0);
    check(s.emptyScreen === 'No terminal open in S.' && s.files.includes('[A]') && s.files.includes('[B]'), `a workspace with no terminal shows its folders (${s.emptyScreen} ${JSON.stringify(s.files)})`);
    await t.send({ cmd: 'project', op: 'remove_section', section: 0 });
    s = await t.waitFor((s) => s.sections.length === 0 && s.projects[0].active);
    check(proj(s) === 'A:0* B:0 C:1' && s.emptyScreen === 'No terminal open in A.', `without its section, its first project is on screen (${proj(s)}, ${s.emptyScreen})`);
    await t.quit();
  }

  // Close project takes it out of the list; an unsaved file moves to the project shown next.
  {
    const ud = setup('close', { folder: A, activeTerminalId: 'a',
      terminals: [{ id: 'a', cwd: A, group: 'gA' }, { id: 'b', cwd: B, group: 'gB' }],
      groups: [{ id: 'gA', name: 'A' }, { id: 'gB', name: 'B' }] });
    const t = await launch(ud);
    await t.waitFor((s) => s.terminals.length === 2);
    await t.send({ cmd: 'open', path: path.join(A, 'a.md') });
    await t.waitFor((s) => s.tabs.includes('a.md'));
    await t.send({ cmd: 'editor_set', text: '# a.md\nnot saved\n' });
    await t.send({ cmd: 'project', op: 'close', index: 0 });
    const asked = (await t.send({ cmd: 'state' })).prompt;
    check(asked?.message === 'Close A and its terminal?', `it asks first when a terminal is open (${JSON.stringify(asked)})`);
    await t.send({ cmd: 'prompt', answer: 'Close' });
    let s = await t.waitFor((s) => s.projects.length === 1 && s.tabs.includes('a.md'));
    check(proj(s) === 'B:1*' && s.terminals.length === 1, `the project and its terminal are gone (${proj(s)})`);
    check(JSON.stringify(s.tabs) === '["a.md"]' && s.activeDirty, `its unsaved file moved to the project shown (${JSON.stringify(s.tabs)})`);
    await t.send({ cmd: 'action', name: 'close_terminal' });
    await t.waitFor((s) => s.terminals.length === 0);
    await t.send({ cmd: 'project', op: 'close', index: 0 });
    s = await t.waitFor((s) => s.projects.length === 0 && s.tabs.includes('a.md'));
    check(s.projects.length === 0 && (await t.send({ cmd: 'state' })).prompt == null, 'an empty project closes without a question');
    check(s.emptyScreen === 'No terminals open.', `with no project left the screen says so (${s.emptyScreen})`);
    check(JSON.stringify(s.tabs) === '["a.md"]' && s.activeDirty && !s.branch.label, `and the unsaved file is still there, with no branch in the title bar (${JSON.stringify(s.tabs)} ${JSON.stringify(s.branch.label)})`);
    await t.send({ cmd: 'project', op: 'new', path: C });
    s = await t.waitFor((s) => s.terminals.length === 1 && s.terminals[0].active);
    check(proj(s) === 'C:1*' && JSON.stringify(s.tabs) === '["a.md"]', `and it goes along to the next project opened (${proj(s)} ${JSON.stringify(s.tabs)})`);
    await t.quit();
  }

  // Closing one that is not on screen changes nothing on screen.
  {
    const ud = setup('away', { folder: A, activeTerminalId: 'a',
      terminals: [{ id: 'a', cwd: A, group: 'gA' }, { id: 'b', cwd: B, group: 'gB' }, { id: 'c', cwd: C, group: 'gC' }, { id: 'c2', cwd: C, group: 'gC' }],
      groups: [{ id: 'gA', name: 'A' }, { id: 'gB', name: 'B' }, { id: 'gC', name: 'C' }] });
    const t = await launch(ud);
    await t.waitFor((s) => s.terminals.length === 4);
    await t.send({ cmd: 'project', op: 'close', index: 2 });
    const asked = (await t.send({ cmd: 'state' })).prompt;
    check(asked?.message === 'Close C and its 2 terminals?', `it says how many terminals close (${JSON.stringify(asked?.message)})`);
    await t.send({ cmd: 'prompt', answer: 'Close' });
    let s = await t.waitFor((s) => s.projects.length === 2);
    check(proj(s) === 'A:1* B:1' && s.terminals.find((x) => x.active)?.id === 'a', `another project closes out of sight (${proj(s)})`);
    // The menu's Close terminal keeps the project.
    await t.send({ cmd: 'project', op: 'close_terminals', index: 1 });
    await t.send({ cmd: 'prompt', answer: 'Close' });
    s = await t.waitFor((s) => s.terminals.length === 1);
    check(proj(s) === 'A:1* B:0', `Close terminal in its menu keeps the project (${proj(s)})`);
    await t.quit();
  }

  // Over a restart: the empty project is still there and on screen, and no terminal starts by itself.
  {
    const ud = setup('restart', { folder: A, activeTerminalId: 'a',
      terminals: [{ id: 'a', cwd: A, group: 'gA' }, { id: 'b', cwd: B, group: 'gB' }],
      groups: [{ id: 'gA', name: 'A' }, { id: 'gB', name: 'B' }] });
    let t = await launch(ud);
    await t.waitFor((s) => s.terminals.length === 2);
    await t.send({ cmd: 'open', path: path.join(A, 'a.md') });
    await t.send({ cmd: 'action', name: 'close_terminal' });
    await t.waitFor((s) => s.terminals.length === 1);
    await t.quit();
    t = await launch(ud);
    let s = await t.waitFor((s) => s.projects.length === 2 && s.tabs.includes('a.md'));
    check(proj(s) === 'A:0* B:1' && JSON.stringify(s.tabs) === '["a.md"]', `the empty project comes back on screen with its file (${proj(s)})`);
    await t.send({ cmd: 'key', key: 't', mods: 'cmd' });
    s = await t.waitFor((s) => s.terminals.length === 2);
    check(proj(s) === 'A:1* B:1', `and ⌘T opens its terminal straight away (${proj(s)})`);
    await t.send({ cmd: 'action', name: 'close_terminal' });
    await t.waitFor((s) => s.terminals.length === 1);
    await t.send({ cmd: 'project', op: 'select', index: 1 });
    await t.waitFor((s) => s.projects[1].active);
    await t.send({ cmd: 'action', name: 'close_terminal' });
    await t.waitFor((s) => s.terminals.length === 0);
    await t.quit();
    t = await launch(ud);
    await t.waitFor((s) => s.projects.length === 2);
    await sleep(600);
    s = await t.state();
    check(s.terminals.length === 0 && proj(s) === 'A:0 B:0*', `a window with only empty projects starts no terminal (${proj(s)}, ${s.terminals.length} terminals)`);
    await t.quit();
  }
} catch (e) {
  console.error(e);
  failures.push(String(e));
} finally {
  // zsh may still be writing its history: without retries the run can end in ENOTEMPTY after every check passed.
  if (!process.env.TERN_KEEP) fs.rmSync(work, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
console.log(failures.length ? `\n${failures.length} check(s) failed` : '\nAll checks passed');
process.exit(failures.length ? 1 : 0);
