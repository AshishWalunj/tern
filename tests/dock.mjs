// Checks files and folders opened from outside Tern, as macOS hands them over when they are dropped on its Dock
// icon (#36), opened with `open -a Tern` or Finder's Open With: where each opens, with a workspace open, with only
// the welcome window, with no window and as Tern starts. Then what lights up while files from Finder are dragged
// over the window, and the document types in the app's Info.plist, without which the Dock takes no drop.
// Build first: cargo build --features test-support   Usage: node tests/dock.mjs [binary]
// Screenshots go to $TERN_SHOTS (default the temporary folder).
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const bin = process.argv[2] ?? path.join(root, 'target/debug/tern');
const shots = process.env.TERN_SHOTS ?? os.tmpdir();
fs.mkdirSync(shots, { recursive: true });
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-dock-'));
const ud = path.join(work, 'ud');
const write = (f, text) => {
  fs.mkdirSync(path.dirname(path.join(work, f)), { recursive: true });
  fs.writeFileSync(path.join(work, f), text);
  return path.join(work, f);
};
const dir = (name) => path.join(work, name);
const readme = write('proj/README.md', '# Proj\n');
const app = write('proj/src/app.ts', 'export {};\n');
const odd = write('plain/café 日本 100% #1?.txt', 'odd name\n');
const notes = write('plain/notes.txt', 'plain notes\n');
write('other/a.txt', 'a\n');
write('third/b.txt', 'b\n');
execFileSync('git', ['-C', dir('proj'), 'init', '-q', '-b', 'main']);

const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.5 };
const saved = (id, name) => ({ id, name, folder: dir(name), terminals: [{ id: `t-${id}`, cwd: dir(name) }], activeTerminalId: `t-${id}`, openFiles: [], layout });
const save = (openWindows) => {
  fs.rmSync(ud, { recursive: true, force: true });
  fs.mkdirSync(ud);
  fs.writeFileSync(path.join(ud, 'state.json'), JSON.stringify({ version: 1, openWindows, workspaces: [saved('w', 'proj')] }));
};

// Places in the default 1400×880 window with an editor open (logical pixels).
const PLACES = { titlebar: { x: 700, y: 20 }, tabs: { x: 800, y: 59 }, terminal: { x: 500, y: 400 }, editor: { x: 1100, y: 400 } };

const failures = [];
const check = (ok, what) => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`);
  if (!ok) failures.push(what);
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function connect() {
  for (let i = 0; i < 1000; i++) {
    await sleep(10);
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

let child;
async function start() {
  child = spawn(bin, [], { env: { ...process.env, TERN_USER_DATA: ud, TERN_TEST: '1' }, stdio: 'ignore' });
  const { send, close } = await connect();
  const open = (...paths) => send({ cmd: 'open_urls', urls: paths.map((p) => pathToFileURL(p).href) });
  const waitFor = async (pred, ms = 5000) => {
    const t0 = Date.now();
    let s;
    do {
      s = await send({ cmd: 'state' });
      s.open = (await send({ cmd: 'windows' })).open;
      if (pred(s)) return s;
      await sleep(100);
    } while (Date.now() - t0 < ms);
    return s;
  };
  const quit = async () => {
    const gone = new Promise((r) => child.once('exit', r));
    await send({ cmd: 'quit' });
    close();
    await gone;
  };
  return { send, open, waitFor, quit };
}
const brief = (w) => w && JSON.stringify({ projects: w.projects.map((p) => p.name + (p.active ? '*' : '')), tabs: w.tabs });
const shown = (w) => w?.projects.find((p) => p.active)?.name;

try {
  // ---- Tern starts with a file, and a workspace to bring back: it opens there ----
  save(['w']);
  let { send, open, waitFor, quit } = await start();
  await open(readme);
  let s = await waitFor((s) => s.workspaces[0]?.tabs.includes('README.md'));
  let w = s.workspaces[0];
  check(s.workspaces.length === 1 && s.welcome === 0 && w?.id === 'w' && w.activeText === '# Proj\n', `as Tern starts, a file opens in the workspace that comes back (${brief(w)})`);

  // ---- a workspace is open ----
  await open(odd);
  w = (await waitFor((s) => s.workspaces[0].tabs.length === 2)).workspaces[0];
  check(w.tabs.includes(path.basename(odd)) && w.activeText === 'odd name\n', `a file whose name has spaces, %, # and other alphabets (${brief(w)})`);

  await open(dir('other'));
  w = (await waitFor((s) => shown(s.workspaces[0]) === 'other')).workspaces[0];
  check(w.projects.length === 2 && shown(w) === 'other' && w.terminals.at(-1).cwd === dir('other'), `a folder becomes a project (${brief(w)})`);

  await send({ cmd: 'project', op: 'select', index: 0 });
  await waitFor((s) => shown(s.workspaces[0]) === 'proj');
  await open(dir('other'));
  w = (await waitFor((s) => shown(s.workspaces[0]) === 'other')).workspaces[0];
  check(w.projects.length === 2 && shown(w) === 'other', `a folder that is a project already is shown, not added again (${brief(w)})`);

  await open(dir('third'), notes, app);
  w = (await waitFor((s) => s.workspaces[0].tabs.length === 2 && shown(s.workspaces[0]) === 'third')).workspaces[0];
  check(shown(w) === 'third' && JSON.stringify(w.tabs) === '["notes.txt","app.ts"]', `a folder and two files at once: the files open beside it (${brief(w)})`);

  // A folder inside a repository: its project shows the whole repository, and it is still added only once.
  await open(dir('proj/src'));
  await waitFor((s) => s.workspaces[0].projects.length === 4 && s.workspaces[0].terminals.at(-1).project === dir('proj'));
  await open(dir('proj/src'));
  await sleep(500);
  w = (await waitFor(() => true)).workspaces[0];
  check(w.projects.length === 4 && shown(w) === 'src', `a folder inside a repository is added once (${brief(w)})`);

  const before = brief(w);
  await open(dir('gone.txt'), dir('gone'));
  await send({ cmd: 'open_urls', urls: ['https://example.com/README.md', 'tern://x', 'not a url', 'file://elsewhere/etc/hosts'] });
  await sleep(500);
  s = await waitFor(() => true);
  check(brief(s.workspaces[0]) === before && s.open === 1, `a missing path and other URLs open nothing (${brief(s.workspaces[0])})`);

  // Dropped on the window's title bar, a folder does what it does on the Dock icon.
  await send({ cmd: 'mouse', kind: 'file_drop', ...PLACES.titlebar, paths: [dir('other')] });
  w = (await waitFor((s) => shown(s.workspaces[0]) === 'other')).workspaces[0];
  check(shown(w) === 'other' && w.projects.length === 4, `a folder dropped on the title bar is shown too (${brief(w)})`);

  // ---- what lights up while files are over the window ----
  await open(notes);
  // The shell's prompt is on screen too, so that only the highlight changes between the screenshots.
  await waitFor((s) => s.workspaces[0].tabs.includes('notes.txt') && s.workspaces[0].terminals.find((t) => t.active).screen.trim(), 15000);
  for (const theme of ['dark', 'light']) {
    await send({ cmd: 'settings', op: 'theme', value: theme });
    await sleep(600);
    const shot = async (name) => {
      const file = path.join(shots, `dock-${theme}-${name}.png`);
      await send({ cmd: 'screenshot', path: file });
      return fs.readFileSync(file);
    };
    const idle = await shot('none');
    for (const [name, at] of Object.entries(PLACES)) {
      await send({ cmd: 'mouse', kind: 'file_drop', ...at, paths: [notes], hold: true });
      check(!idle.equals(await shot(name)), `${theme}: the ${name} lights up with a file over it`);
      await send({ cmd: 'mouse', kind: 'file_leave' });
    }
    check(idle.equals(await shot('left')), `${theme}: nothing stays lit once the file has left`);
  }
  await send({ cmd: 'settings', op: 'theme', value: 'dark' });

  // ---- no window, then two workspaces ----
  await send({ cmd: 'key', key: 'w', char: 'w', mods: 'cmd-shift' });
  await waitFor((s) => s.open === 0);
  await open(notes);
  s = await waitFor((s) => s.workspaces[0]?.tabs.includes('notes.txt'));
  w = s.workspaces[0];
  check(s.workspaces.length === 1 && w?.name === 'plain' && w.terminals[0].cwd === dir('plain') && w.activeText === 'plain notes\n',
    `with no window, a file outside a repository opens its folder as a workspace (${w?.name} ${brief(w)})`);
  await send({ cmd: 'open_workspace', id: 'w' });
  await waitFor((s) => s.workspaces.length === 2);
  await send({ cmd: 'new_window' });
  await waitFor((s) => s.welcome === 1);
  await open(dir('third/b.txt'));
  s = await waitFor((s) => s.workspaces.some((w) => w.tabs.includes('b.txt')));
  check(s.workspaces.filter((w) => w.tabs.includes('b.txt')).map((w) => w.id).join() === 'w' && s.welcome === 1,
    `a file opens in the workspace in front, behind the welcome window (${s.workspaces.map((w) => `${w.name} ${brief(w)}`).join(', ')})`);
  // `tern <file>` brings its workspace forward as well: the one opened first.
  await send({ cmd: 'open', path: notes });
  await open(dir('other/a.txt'));
  s = await waitFor((s) => s.workspaces.some((w) => w.tabs.includes('a.txt')));
  check(s.workspaces.filter((w) => w.tabs.includes('a.txt')).map((w) => w.name).join() === 'plain',
    `and then in the one \`tern <file>\` brought forward (${s.workspaces.map((w) => `${w.name} ${brief(w)}`).join(', ')})`);
  await quit();

  // ---- only the welcome window: the workspace takes its place ----
  save([]);
  ({ send, open, waitFor, quit } = await start());
  await waitFor((s) => s.welcome === 1);
  await open(app);
  s = await waitFor((s) => s.workspaces[0]?.tabs.includes('app.ts') && s.open === 1);
  w = s.workspaces[0];
  check(w?.id === 'w' && w.activeText === 'export {};\n', `a file in a repository opens the saved workspace of the repository (${w?.id} ${brief(w)})`);
  check(s.welcome === 0 && s.open === 1, `in place of the welcome window (${s.open} windows open)`);

  await send({ cmd: 'key', key: 'w', char: 'w', mods: 'cmd-shift' });
  await waitFor((s) => s.open === 0);
  await send({ cmd: 'new_window' });
  await waitFor((s) => s.welcome === 1);
  await open(notes, dir('other'));
  s = await waitFor((s) => s.workspaces[0]?.tabs.includes('notes.txt') && s.open === 1);
  w = s.workspaces[0];
  check(s.workspaces.length === 1 && s.open === 1 && w?.name === 'other' && w.projects.length === 1 && w.tabs.join() === 'notes.txt',
    `a folder and a file: the folder opens as a workspace, with the file in it (${w?.name} ${brief(w)})`);
  await quit();

  // ---- what the app tells macOS it opens ----
  const script = fs.readFileSync(path.join(root, 'scripts/bundle.sh'), 'utf8');
  const plist = write('Info.plist', script.match(/<<PLIST\n([\s\S]*?)\nPLIST\n/)[1].replaceAll('$VERSION', '1.0.0'));
  const types = JSON.parse(execFileSync('plutil', ['-convert', 'json', '-o', '-', plist], { encoding: 'utf8' })).CFBundleDocumentTypes ?? [];
  const claimed = types.flatMap((t) => t.LSItemContentTypes);
  check(claimed.includes('public.data') && claimed.includes('public.folder'), `the Dock icon takes files and folders (${claimed})`);
  // A type only Tern claims would open in Tern by default, whatever the rank: see scripts/bundle.sh.
  const shared = ['public.data', 'public.text', 'public.folder'];
  check(types.length > 0 && types.every((t) => t.LSHandlerRank === 'Alternate') && claimed.every((t) => shared.includes(t)), 'and Tern does not become the default app for any');
} catch (e) {
  console.error(e);
  failures.push(String(e));
} finally {
  child?.kill();
  if (!process.env.TERN_KEEP) fs.rmSync(work, { recursive: true, force: true });
}
console.log(failures.length ? `\n${failures.length} check(s) failed` : '\nAll checks passed');
process.exit(failures.length ? 1 : 0);
