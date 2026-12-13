// Checks settings.json through the control socket (TERN_TEST=1): tinted terminals, what the project
// list shows and where it goes, the light theme, the file being re-read when it changes, and the
// Settings page that shows in place of the terminals.
// Build first: cargo build --features test-support   Usage: node tests/settings.mjs [binary]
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
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-settings-'));
const app = path.join(work, 'demo-app');
const blog = path.join(work, 'blog');
const ud = path.join(work, 'ud');
for (const d of [path.join(app, 'src'), blog, ud]) fs.mkdirSync(d, { recursive: true });
for (const repo of [app, blog]) {
  fs.writeFileSync(path.join(repo, 'README.md'), '# demo\n\nSome text.\n');
  execFileSync('git', ['-C', repo, 'init', '-q', '-b', 'main']);
}
fs.writeFileSync(path.join(app, 'src', 'main.rs'), 'fn main() {\n    // hello\n    println!("hi {}", 1 + 2);\n}\n');
const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.5 };
const terms = [
  { id: 'a1', cwd: app, title: 'server' },
  { id: 'a2', cwd: path.join(app, 'src') },
  { id: 'b1', cwd: blog },
  { id: 'h1', cwd: work },
];
fs.writeFileSync(path.join(ud, 'state.json'), JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'settings', folder: app, terminals: terms, activeTerminalId: 'a1', openFiles: [], layout }] }));
const settingsFile = path.join(ud, 'settings.json');
fs.writeFileSync(settingsFile, JSON.stringify({ terminalList: { showFolder: false }, myNote: 'kept' }));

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
async function waitFor(send, pred, ms = 8000) {
  const t0 = Date.now();
  let s;
  while (Date.now() - t0 < ms) {
    s = await send({ cmd: 'state' });
    if (pred(s)) return s;
    await sleep(120);
  }
  return s;
}
async function shot(send, name) {
  await sleep(400);
  const r = await send({ cmd: 'screenshot', path: path.join(shots, name) });
  if (r.error) console.log(`  (screenshot failed: ${r.error})`);
}
const readFile = () => JSON.parse(fs.readFileSync(settingsFile, 'utf8'));

let child = launch();
try {
  const { send, close } = await connect();
  let s = await waitFor(send, (st) => st.workspaces[0]?.terminals.filter((t) => t.branch === 'main').length === 3);
  check(s.settings.file.terminalList.showFolder === false && s.settings.file.terminalList.showBranch === true, 'settings.json is read at start; unset keys keep defaults');
  check(s.settings.dark && s.settings.background === '#171b24', `dark theme by default (${s.settings.background})`);

  for (const [index, value] of [[0, 'blue'], [1, 'violet'], [2, 'orange']]) await send({ cmd: 'tab', op: 'color', index, value });
  await shot(send, 'settings-1-tinted-no-folder.png');

  let r = await send({ cmd: 'settings', op: 'detail', value: 'folder' });
  check(r.file.terminalList.showFolder === true, 'the folder line can be turned back on');
  const written = readFile();
  check(['theme', 'fontFamily', 'fontSize', 'terminalList', 'colors'].every((k) => k in written), `changing a setting writes every option to the file (${Object.keys(written)})`);
  check(written.myNote === 'kept', 'keys Tern does not know are kept when it writes the file');
  await shot(send, 'settings-2-tinted-full.png');

  await send({ cmd: 'settings', op: 'detail', value: 'folder' });
  await send({ cmd: 'settings', op: 'detail', value: 'branch' });
  r = await send({ cmd: 'settings', op: 'detail', value: 'program' });
  const l = r.file.terminalList;
  check(!l.showFolder && !l.showBranch && !l.showProgram, 'the list can show names only');
  await shot(send, 'settings-3-names-only.png');
  // The settings button at the bottom of the terminal list opens the Settings page; Esc leaves it.
  await send({ cmd: 'mouse', x: 199, y: 857 });
  s = await waitFor(send, (st) => st.workspaces[0].settingsPage === 'appearance', 3000);
  check(s.workspaces[0].settingsPage === 'appearance', `the settings button opens the Settings page (${s.workspaces[0].settingsPage})`);
  await shot(send, 'settings-3b-page.png');
  await send({ cmd: 'key', key: 'escape' });
  s = await waitFor(send, (st) => st.workspaces[0].settingsPage === null, 3000);
  check(s.workspaces[0].settingsPage === null, 'Esc goes back to the terminals');

  await send({ cmd: 'settings', op: 'detail', value: 'folder' });
  await send({ cmd: 'settings', op: 'detail', value: 'branch' });
  await send({ cmd: 'settings', op: 'detail', value: 'program' });
  r = await send({ cmd: 'settings', op: 'theme', value: 'light' });
  check(!r.dark && r.background === '#fbfbfc' && readFile().theme === 'light', `the light theme applies and is saved (${r.background})`);
  await send({ cmd: 'open', path: path.join(app, 'src', 'main.rs') });
  await send({ cmd: 'action', name: 'toggle_files' });
  await send({ cmd: 'type', text: 'ls\r' });
  await shot(send, 'settings-4-light.png');

  // A hand edit (here, as another program would) is picked up without restarting.
  fs.writeFileSync(settingsFile, JSON.stringify({ theme: 'dark', colors: { dark: { accent: '#ff5fa2' } } }, null, 2));
  s = await waitFor(send, (st) => st.settings.dark && st.settings.accent === '#ff5fa2', 5000);
  check(s.settings.dark && s.settings.accent === '#ff5fa2', `an edited settings.json is applied within seconds (${s.settings.accent})`);
  await shot(send, 'settings-5-accent-override.png');

  // ⌘, (Settings… in the menu) opens the page; its sections are listed on the left.
  await send({ cmd: 'settings', op: 'open' });
  s = await waitFor(send, (st) => st.workspaces[0].settingsPage === 'appearance', 3000);
  check(s.workspaces[0].settingsPage === 'appearance', `Settings… shows the Settings page (${s.workspaces[0].settingsPage})`);
  await shot(send, 'settings-6-page-appearance.png');
  await send({ cmd: 'settings_page', op: 'section', value: 'projects' });
  s = await waitFor(send, (st) => st.workspaces[0].settingsPage === 'projects', 2000);
  check(s.workspaces[0].settingsPage === 'projects', 'a section in the list on the left shows its settings');
  const branchBefore = s.settings.file.terminalList.showBranch;
  await send({ cmd: 'settings_page', op: 'toggle', value: 'branch' });
  check(readFile().terminalList.showBranch === !branchBefore, 'a switch on the page writes settings.json at once');
  await send({ cmd: 'settings_page', op: 'toggle', value: 'branch' });
  await shot(send, 'settings-7-page-projects.png');
  await send({ cmd: 'settings_page', op: 'projects', value: 'top' });
  s = await send({ cmd: 'state' });
  check(readFile().terminalList.projects === 'top' && s.workspaces[0].projectsOnTop, 'Show projects: On top is saved and applies at once');
  await shot(send, 'settings-7b-page-projects-top.png');
  await send({ cmd: 'settings_page', op: 'projects', value: 'left' });
  s = await send({ cmd: 'state' });
  check(readFile().terminalList.projects === 'left' && !s.workspaces[0].projectsOnTop, 'and On the left puts them back');
  await send({ cmd: 'settings_page', op: 'section', value: 'terminal' });
  await send({ cmd: 'settings_page', op: 'font_size', value: 15 });
  s = await send({ cmd: 'state' });
  check(readFile().fontSize === 15 && s.settings.fontSize === 15, `the text size is saved and applies at once (${readFile().fontSize}, ${s.settings.fontSize})`);
  await shot(send, 'settings-8-page-terminal.png');
  await send({ cmd: 'settings_page', op: 'font_size', value: 13 });
  // "Open in editor" leaves the page and shows the file.
  await send({ cmd: 'settings_page', op: 'section', value: 'file' });
  await shot(send, 'settings-9-page-file.png');
  await send({ cmd: 'settings_page', op: 'open_file' });
  s = await waitFor(send, (st) => st.workspaces[0].tabs.includes('settings.json') && st.workspaces[0].settingsPage === null, 3000);
  check(s.workspaces[0].tabs.includes('settings.json') && s.workspaces[0].settingsPage === null, `Open in editor shows settings.json in the editor (${s.workspaces[0].tabs})`);

  // A broken file leaves the settings in use alone.
  fs.writeFileSync(settingsFile, '{ "theme": "light", ');
  await sleep(2600);
  s = await send({ cmd: 'state' });
  check(s.settings.dark && s.settings.accent === '#ff5fa2', 'a file with a syntax error is not applied; the previous settings stay');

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
