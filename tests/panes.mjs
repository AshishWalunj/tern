// Checks each project's own pane (its open files, side panel and Git panel) through the control socket
// (TERN_TEST=1), in the cases that need a restart or a change of groups: every project's files and panel come
// back after a restart; a state.json from before projects kept their own gives them to the project shown; a
// window whose last terminal was closed keeps its project and file, with a terminal opened again and over a restart;
// and a terminal made a project, projects emptied into the terminals in no group, a terminal leaving a project
// that lives on, and a project closed with an unsaved file.
// Build first: cargo build --features test-support   Usage: node tests/panes.mjs [binary]
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const bin = process.argv[2] ?? path.join(root, 'target/debug/tern');
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-panes-'));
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
  const A = repo('A', ['a.md', 'a2.md']);
  const B = repo('B', ['b.md']);
  const C = repo('C', ['c.md']);

  // Each project's files and panel come back after a restart, and the Git panel's tree is one choice for all.
  {
    const ud = setup('s1', { folder: A, activeTerminalId: 'a', terminals: [{ id: 'a', cwd: A, group: 'gA' }, { id: 'b', cwd: B, group: 'gB' }], groups: [{ id: 'gA', name: 'A' }, { id: 'gB', name: 'B' }] });
    let t = await launch(ud);
    await t.waitFor((s) => s.terminals.length === 2);
    await t.send({ cmd: 'open', path: path.join(A, 'a.md') });
    await t.send({ cmd: 'open', path: path.join(A, 'a2.md') });
    await t.send({ cmd: 'action', name: 'toggle_git' });
    await t.send({ cmd: 'git', op: 'tree', value: true });
    await t.send({ cmd: 'project', op: 'select', index: 1 });
    await t.waitFor((s) => s.projects[1].active);
    await t.send({ cmd: 'open', path: path.join(B, 'b.md') });
    await t.send({ cmd: 'action', name: 'toggle_files' });
    let s = await t.waitFor((s) => s.tabs.includes('b.md') && s.panel === 'files');
    await t.send({ cmd: 'action', name: 'toggle_git' });
    s = await t.waitFor((s) => s.panel === 'git' && s.gitRows.length > 0);
    check(JSON.stringify(s.gitRows).includes('b.md'), `B's Git panel lists its change (${JSON.stringify(s.gitRows).slice(0, 80)})`);
    const saved1 = async () => JSON.parse(fs.readFileSync(path.join(ud, 'state.json'), 'utf8')).workspaces[0];
    await sleep(700);
    check((await saved1()).layout.gitTree === true, 'the tree choice is saved for the window');
    await t.send({ cmd: 'action', name: 'toggle_files' });
    await t.quit();
    t = await launch(ud);
    s = await t.waitFor((s) => s.terminals.length === 2 && s.tabs.length > 0);
    check(proj(s) === 'A:1 B:1*' && JSON.stringify(s.tabs) === '["b.md"]' && s.panel === 'files', `after a restart the shown project has its own files and panel (${proj(s)} ${JSON.stringify(s.tabs)} ${s.panel})`);
    await t.send({ cmd: 'project', op: 'select', index: 0 });
    s = await t.waitFor((s) => s.projects[0].active && s.tabs.length === 2);
    check(JSON.stringify(s.tabs) === '["a.md","a2.md"]' && s.panel === 'git', `and the other project its own (${JSON.stringify(s.tabs)} ${s.panel})`);
    await t.quit();
  }

  // A state.json from before projects kept their own files: they go to the project that was shown.
  {
    const ud = setup('s4', { folder: A, activeTerminalId: 'b', openFiles: [path.join(B, 'b.md')], activeFile: path.join(B, 'b.md'), layout: { ...layout, panel: 'git' },
      terminals: [{ id: 'a', cwd: A, group: 'gA' }, { id: 'b', cwd: B, group: 'gB' }], groups: [{ id: 'gA', name: 'A' }, { id: 'gB', name: 'B' }] });
    const t = await launch(ud);
    let s = await t.waitFor((s) => s.terminals.length === 2 && s.tabs.length > 0);
    check(proj(s) === 'A:1 B:1*' && JSON.stringify(s.tabs) === '["b.md"]' && s.panel === 'git', `an older file's open files and panel go to the project shown (${JSON.stringify(s.tabs)} ${s.panel})`);
    await t.send({ cmd: 'project', op: 'select', index: 0 });
    s = await t.waitFor((s) => s.projects[0].active);
    check(s.tabs.length === 0 && s.panel === null, `and the other project starts with none (${JSON.stringify(s.tabs)} ${s.panel})`);
    await t.quit();
  }

  // A window whose last terminal was closed keeps its project and open file: when a terminal is opened in it
  // again, and over a restart, which starts no terminal by itself.
  {
    const ud = setup('bare', { folder: A, activeTerminalId: 'a', terminals: [{ id: 'a', cwd: A, group: 'gA' }], groups: [{ id: 'gA', name: 'A' }] });
    let t = await launch(ud);
    await t.waitFor((s) => s.terminals.length === 1);
    await t.send({ cmd: 'open', path: path.join(A, 'a.md') });
    await t.waitFor((s) => s.tabs.includes('a.md'));
    await t.send({ cmd: 'action', name: 'close_terminal' });
    let s = await t.waitFor((s) => s.terminals.length === 0);
    check(s.terminals.length === 0 && JSON.stringify(s.tabs) === '["a.md"]', `with no terminal left the file stays open (${JSON.stringify(s.tabs)})`);
    await t.send({ cmd: 'action', name: 'new_terminal' });
    s = await t.waitFor((s) => s.terminals.length === 1 && s.terminals[0].active);
    await sleep(300);
    s = await t.state();
    check(s.terminals[0].group === 'gA' && JSON.stringify(s.tabs) === '["a.md"]' && s.panes === 1, `and when a terminal is opened again (${JSON.stringify(s.tabs)} ${s.panes} panes)`);
    await t.send({ cmd: 'action', name: 'close_terminal' });
    await t.waitFor((s) => s.terminals.length === 0);
    await t.quit();
    t = await launch(ud);
    s = await t.waitFor((s) => s.tabs.length > 0, 5000);
    check(JSON.stringify(s?.tabs) === '["a.md"]' && s.terminals.length === 0, `and after a restart (${JSON.stringify(s?.tabs)}, ${s?.terminals.length} terminals)`);
    await t.quit();
  }

  // A terminal made a project, projects emptied, a terminal leaving its project, a project closed.
  {
    const ud = setup('s6', { folder: A, activeTerminalId: 'a', terminals: [{ id: 'a', cwd: A }, { id: 'b', cwd: B, group: 'gB' }, { id: 'c', cwd: C, group: 'gC' }],
      groups: [{ id: 'gB', name: 'B' }, { id: 'gC', name: 'C' }] });
    const t = await launch(ud);
    let s = await t.waitFor((s) => s.terminals.length === 3);
    const ix = (s, id) => s.terminals.findIndex((x) => x.id === id);
    const act = async (id) => { const s = await t.state(); await t.send({ cmd: 'action', name: `select_terminal:${ix(s, id)}` }); return t.waitFor((s) => s.terminals.find((x) => x.id === id)?.active); };
    await t.send({ cmd: 'open', path: path.join(A, 'a.md') });
    await t.send({ cmd: 'action', name: 'toggle_files' });
    s = await t.waitFor((s) => s.tabs.includes('a.md') && s.panel === 'files');
    // The only terminal in no group starts a project: its files and panel go with it.
    await t.send({ cmd: 'tab', op: 'new_group', index: ix(s, 'a') });
    s = await t.waitFor((s) => s.terminals.find((x) => x.id === 'a')?.group && s.renaming === 'group');
    await t.send({ cmd: 'key', key: 'enter' });
    s = await t.waitFor((s) => s.renaming === '');
    check(JSON.stringify(s.tabs) === '["a.md"]' && s.panel === 'files' && s.panes === 1, `a terminal made a project keeps its files and panel (${JSON.stringify(s.tabs)} ${s.panel} ${s.panes} panes)`);
    // B gets a file of its own.
    s = await act('b');
    check(s.tabs.length === 0 && s.panel === null, `B has nothing of A's (${JSON.stringify(s.tabs)} ${s.panel})`);
    await t.send({ cmd: 'open', path: path.join(B, 'b.md') });
    s = await t.waitFor((s) => s.tabs.includes('b.md'));
    // A leaves its project, then B too ("Remove from project"): both are the terminals in no group now, with the
    // files of both.
    s = await act('a');
    await t.send({ cmd: 'tab', op: 'move', index: ix(s, 'a'), value: null });
    s = await t.waitFor((s) => s.terminals.find((x) => x.id === 'a')?.group === null);
    await sleep(300);
    s = await t.state();
    check(JSON.stringify(s.tabs) === '["a.md"]' && s.panel === 'files', `out of its project, a terminal keeps the project's files (${JSON.stringify(s.tabs)} ${s.panel})`);
    await t.send({ cmd: 'tab', op: 'move', index: ix(s, 'b'), value: null });
    s = await t.waitFor((s) => s.terminals.find((x) => x.id === 'b')?.group === null && s.tabs.length === 2);
    check(JSON.stringify(s.tabs) === '["a.md","b.md"]' && s.panes === 1, `a second project emptied joins it, files and all (${JSON.stringify(s.tabs)} ${s.panes} panes)`);
    // "Make this folder's terminals a project" on A takes A out of the terminals in no group, where B stays.
    await t.send({ cmd: 'tab', op: 'group_project', index: ix(s, 'a') });
    s = await t.waitFor((s) => s.terminals.find((x) => x.id === 'a')?.group);
    await sleep(300);
    s = await t.state();
    check(s.terminals.find((x) => x.id === 'b').group === null, 'making A a project leaves B in no group');
    // a is active and now in a new group, alone: the no-group project (b) still exists, so the files stay with it.
    check(s.tabs.length === 0 && s.panes === 2, `a terminal leaving a project that lives on takes none of its files (${JSON.stringify(s.tabs)} ${s.panes} panes)`);
    s = await act('b');
    check(JSON.stringify(s.tabs) === '["a.md","b.md"]' && s.panel === 'files', `the project it left still has them (${JSON.stringify(s.tabs)} ${s.panel})`);
    // A project closes with one file edited and one not: the edited one moves to the project shown next.
    await t.send({ cmd: 'editor_set', text: 'edited, not saved\n' });
    s = await t.state();
    check(s.activeDirty && s.tabs.length === 2, 'an edit in it is unsaved');
    await t.send({ cmd: 'project', op: 'close', index: s.projects.findIndex((p) => p.active) });
    await t.send({ cmd: 'prompt', answer: 'Close' });
    s = await t.waitFor((s) => !s.terminals.some((x) => x.id === 'b') && s.tabs.length > 0);
    check(s.tabs.length === 1 && s.activeDirty && s.activeText === 'edited, not saved\n', `a closed project's unsaved file moves to the one shown, the saved one closes (${JSON.stringify(s.tabs)} dirty ${s.activeDirty})`);
    await t.quit();
  }
} catch (e) {
  console.error(e);
  failures.push(String(e));
} finally {
  if (!process.env.TERN_KEEP) fs.rmSync(work, { recursive: true, force: true });
}
console.log(failures.length ? `\n${failures.length} check(s) failed` : '\nAll checks passed');
process.exit(failures.length ? 1 : 0);
