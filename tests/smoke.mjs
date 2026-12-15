// End-to-end check of the native app against a throwaway git repo, driven through the control
// socket (TERN_TEST=1). Build first: cargo build --features test-support
// Usage: node tests/smoke.mjs [path-to-binary]   Screenshots go to $TERN_SHOTS (default /tmp).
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
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-native-'));
const repo = path.join(work, 'demo-app');
const other = path.join(work, 'notes');
const userData = path.join(work, 'user-data');
fs.mkdirSync(path.join(repo, 'src'), { recursive: true });
fs.mkdirSync(other, { recursive: true });
fs.mkdirSync(userData, { recursive: true });
fs.writeFileSync(path.join(repo, 'README.md'), '# Demo app\n\nA small project for testing Tern.\n');
fs.writeFileSync(path.join(repo, 'src', 'server.ts'), "export function start(port: number) {\n  console.log('listening', port);\n}\n");
fs.writeFileSync(path.join(repo, 'package.json'), '{\n  "name": "demo-app"\n}\n');
fs.writeFileSync(path.join(other, 'todo.md'), '- buy milk\n');
const git = (...a) => execFileSync('git', ['-C', repo, '-c', 'user.email=t@t', '-c', 'user.name=t', ...a], { stdio: 'pipe' });
git('init', '-q', '-b', 'main');
git('add', '.');
git('commit', '-qm', 'init');
fs.writeFileSync(path.join(repo, 'src', 'server.ts'), "export function start(port = 3000) {\n  console.log('listening on', port);\n}\n");
fs.writeFileSync(path.join(repo, 'src', 'routes.ts'), 'export const routes = [];\n');

const now = Date.now();
const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.5 };
// Written in the Electron version's file and format: the native app must import it.
fs.writeFileSync(
  path.join(userData, 'workspaces.json'),
  JSON.stringify({
    version: 1,
    openWindows: ['ws-demo'],
    workspaces: [
      {
        id: 'ws-demo', name: 'demo-app',
        terminals: [{ id: 't1', cwd: repo }, { id: 't2', cwd: other, title: 'notes' }, { id: 't3', cwd: path.join(work, 'deleted-folder') }],
        activeTerminalId: 't1', openFiles: [], activeFile: null, layout, createdAt: now, lastOpenedAt: now,
      },
      { id: 'ws-old', name: 'blog', terminals: [{ id: 'b1', cwd: other }], activeTerminalId: 'b1', openFiles: [], activeFile: null, layout, createdAt: now - 3e8, lastOpenedAt: now - 3e8 },
    ],
  }),
);

const failures = [];
const check = (ok, what) => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`);
  if (!ok) failures.push(what);
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function launch() {
  const child = spawn(bin, [], { env: { ...process.env, TERN_USER_DATA: userData, TERN_TEST: '1' }, stdio: ['ignore', 'pipe', 'pipe'] });
  child.stderr.on('data', (d) => process.env.TERN_VERBOSE && process.stderr.write(d));
  return child;
}

async function connect() {
  const sock = path.join(userData, 'tern.sock');
  for (let i = 0; i < 100; i++) {
    if (fs.existsSync(sock)) {
      try {
        const c = await new Promise((resolve, reject) => {
          const s = net.connect(sock, () => resolve(s));
          s.once('error', reject);
        });
        let buf = '';
        const waiters = [];
        c.on('data', (d) => {
          buf += d;
          let i;
          while ((i = buf.indexOf('\n')) >= 0) {
            const line = buf.slice(0, i);
            buf = buf.slice(i + 1);
            waiters.shift()?.(JSON.parse(line));
          }
        });
        const send = (obj) => new Promise((r) => { waiters.push(r); c.write(JSON.stringify(obj) + '\n'); });
        return { send, close: () => c.end() };
      } catch {}
    }
    await sleep(100);
  }
  throw new Error('control socket did not appear');
}

async function shot(send, file) {
  const r = await send({ cmd: 'screenshot', path: file });
  if (r.error) console.log(`  (screenshot failed: ${r.error})`);
}

async function waitFor(send, pred, ms = 8000) {
  const t0 = Date.now();
  let s;
  while (Date.now() - t0 < ms) {
    s = (await send({ cmd: 'state' })).workspaces?.[0];
    if (s && pred(s)) return s;
    await sleep(150);
  }
  return s;
}

let child = launch();
try {
  let { send, close } = await connect();
  let s = await waitFor(send, (w) => w.terminals.length === 3 && w.terminals[0].screen.includes('%') || w.terminals[0].screen.includes('$'));
  check(s.terminals.length === 3, 'restores three terminals from the Electron version\'s saved file');
  check(s.terminals.map((t) => t.name).join(',').startsWith('demo-app,notes'), `names terminals by project or given name (${s.terminals.map((t) => t.name)})`);
  s = await waitFor(send, (w) => w.terminals[0].branch === 'main');
  check(s.terminals[0].branch === 'main', 'shows the git branch');
  check(s.terminals[2].cwd === os.homedir(), 'a missing folder falls back to home');
  await shot(send, path.join(shots, 'native-1-workspace.png'));

  await send({ cmd: 'type', text: 'cd src && touch made-by-terminal.ts && echo hello-from-tern\n' });
  s = await waitFor(send, (w) => w.terminals[0].cwd.endsWith('/src'));
  check(s.terminals[0].cwd.endsWith('/src'), `terminal folder follows cd (${s.terminals[0].cwd}, ${s.terminals[0].process})`);
  check(s.terminals[0].screen.includes('hello-from-tern'), 'terminal shows command output');

  // Caps Lock types capitals (#30). macOS reports it as a change of modifiers, and the character a key
  // reports stays lower case, so it is sent here as it comes from GPUI.
  await send({ cmd: 'key', key: 'capslock', on: true });
  for (const c of 'caps') await send({ cmd: 'key', key: c, char: c });
  await send({ cmd: 'key', key: 'capslock', on: false });
  for (const c of 'off') await send({ cmd: 'key', key: c, char: c });
  s = await waitFor(send, (w) => w.terminals[0].screen.includes('CAPSoff'));
  const typed = s.terminals[0].screen.split('\n').filter(Boolean).pop();
  check(s.terminals[0].screen.includes('CAPSoff'), `Caps Lock types capitals, and typing goes back to lower case once it is off (${typed})`);
  await send({ cmd: 'type', text: '\x15' }); // Ctrl+U: clear the line

  await send({ cmd: 'action', name: 'toggle_files' });
  s = await waitFor(send, (w) => w.files.includes('src'));
  check(s.panel === 'files' && s.files.includes('src') && s.files.includes('README.md'), 'Files panel lists the project');

  await send({ cmd: 'open', path: path.join(repo, 'src', 'server.ts') });
  s = await waitFor(send, (w) => w.tabs.includes('server.ts'));
  check(s.activeText?.includes('listening on'), 'opening a file shows its text');
  await shot(send, path.join(shots, 'native-2-files-editor.png'));

  await send({ cmd: 'editor_set', text: s.activeText + '// saved from tern\n' });
  s = await waitFor(send, (w) => w.activeDirty);
  check(s.activeDirty, 'an edit marks the tab unsaved');
  await send({ cmd: 'action', name: 'save' });
  await sleep(300);
  check(fs.readFileSync(path.join(repo, 'src', 'server.ts'), 'utf8').includes('// saved from tern'), 'Cmd+S saves the file');
  s = await waitFor(send, (w) => !w.activeDirty);
  check(!s.activeDirty, 'the tab is clean after saving');

  fs.writeFileSync(path.join(repo, 'README.md'), '# Demo app\n\nChanged by another program.\n');
  await send({ cmd: 'open', path: path.join(repo, 'README.md') });
  fs.appendFileSync(path.join(repo, 'README.md'), 'More from outside.\n');
  s = await waitFor(send, (w) => w.activeText?.includes('More from outside'), 6000);
  check(s.activeText?.includes('More from outside'), 'an open file picks up outside changes');

  await send({ cmd: 'action', name: 'toggle_git' });
  s = await waitFor(send, (w) => w.git.includes('src/routes.ts'));
  check(s.git.includes('src/server.ts') && s.git.includes('src/routes.ts'), 'Git panel lists changed and new files');
  check((s.gitCount ?? 0) >= 3, `Git button shows a change count (${s.gitCount})`);
  await send({ cmd: 'git_open', path: 'src/server.ts', staged: false });
  s = await waitFor(send, (w) => w.tabs.some((t) => t === 'diff:server.ts'));
  check(s.tabs.includes('diff:server.ts'), 'clicking a changed file opens its diff');
  await sleep(500);
  await shot(send, path.join(shots, 'native-3-git-diff.png'));

  await send({ cmd: 'type', text: 'tern ../package.json\n' });
  s = await waitFor(send, (w) => w.tabs.includes('package.json'));
  check(s.tabs.includes('package.json'), `the tern command opens a file${s.tabs.includes('package.json') ? '' : ` (screen: ${s.terminals[0].screen.split('\n').filter(Boolean).slice(-3).join(' / ')})`}`);

  await send({ cmd: 'action', name: 'new_terminal' });
  s = await waitFor(send, (w) => w.terminals.length === 4);
  check(s.terminals.length === 4, 'Cmd+T opens a new terminal');

  await send({ cmd: 'quit' });
  close();
  await new Promise((r) => child.once('exit', r));

  const saved = JSON.parse(fs.readFileSync(path.join(userData, 'state.json'), 'utf8'));
  const ws = saved.workspaces.find((w) => w.id === 'ws-demo');
  check(ws.terminals.length === 4, `saved state keeps all terminals (${ws.terminals.length})`);
  check(ws.terminals[0].cwd === path.join(repo, 'src'), 'saved state has the folder the terminal moved to');
  check(ws.terminals.find((t) => t.id === 't2')?.title === 'notes', 'saved state keeps the terminal name');
  check(ws.terminals.find((t) => t.id === 't3')?.cwd === path.join(work, 'deleted-folder'), 'saved state keeps a missing folder');
  check(ws.openFiles.some((f) => f.endsWith('server.ts')), 'saved state keeps open files');
  check(ws.layout.panel === 'git', 'saved state keeps the open panel');
  check(saved.openWindows.includes('ws-demo'), 'saved state remembers the open window');

  child = launch();
  ({ send, close } = await connect());
  s = await waitFor(send, (w) => w.terminals.length === 4 && w.tabs.length > 0);
  check(s.terminals.length === 4, 'relaunch restores terminals');
  s = await waitFor(send, (w) => w.terminals[0].cwd.endsWith('/src'));
  check(s.terminals[0].cwd.endsWith('/src'), 'relaunch opens the terminal in its saved folder');
  check(s.tabs.includes('server.ts'), 'relaunch reopens files');
  await sleep(1500);
  await shot(send, path.join(shots, 'native-4-relaunch.png'));
  await send({ cmd: 'new_window' });
  await sleep(800);
  const w = await send({ cmd: 'state' });
  check(w.welcome === 1, 'New window opens the welcome screen');
  const r = await send({ cmd: 'screenshot', window: 'welcome', path: path.join(shots, 'native-5-welcome.png') });
  if (r.error) console.log(`  (screenshot failed: ${r.error})`);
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
