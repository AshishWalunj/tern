// Checks Tab and the path suggestions at the shell prompt, through the control socket (TERN_TEST=1):
// Tab reaches the shell (its own completion); typing an argument lists the folder's matching entries,
// only folders after `cd`; Enter, Tab, ↑/↓ and Escape work the list, and Enter runs the command when
// no entry is highlighted; programs in the foreground get no list.
// The shell is zsh without your own config (ZDOTDIR is a throwaway folder) unless TERN_USER_SHELL is set.
// Build first: cargo build --features test-support   Usage: node tests/complete.mjs [binary]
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
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-complete-'));
const ud = path.join(work, 'ud');
const zdot = path.join(work, 'zdot');
const proj = path.join(work, 'proj');
for (const d of [ud, zdot, 'src/terminal', 'scripts', 'My Folder', '.hidden', 'docs']) fs.mkdirSync(path.isAbsolute(d) ? d : path.join(proj, d), { recursive: true });
for (const f of ['server.rs', 'setup.sh', 'README.md']) fs.writeFileSync(path.join(proj, f), '');
fs.writeFileSync(path.join(proj, 'src/main.rs'), 'fn main() {}\n');
const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.5 };
fs.writeFileSync(path.join(ud, 'state.json'), JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'complete', folder: proj, terminals: [{ id: 't1', cwd: proj }], activeTerminalId: 't1', openFiles: [], layout }] }));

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

const env = { ...process.env, TERN_USER_DATA: ud, TERN_TEST: '1' };
if (!process.env.TERN_USER_SHELL) Object.assign(env, { SHELL: '/bin/zsh', ZDOTDIR: zdot });
const child = spawn(bin, [], { env, stdio: 'ignore' });
try {
  const { send, close } = await connect();
  const term = async () => (await send({ cmd: 'state' })).workspaces[0].terminals[0];
  const waitFor = async (pred, ms = 5000) => {
    const t0 = Date.now();
    let t;
    while (Date.now() - t0 < ms) {
      t = await term();
      if (pred(t)) return t;
      await sleep(80);
    }
    return t;
  };
  // The last non-empty screen line: the command line being typed.
  const line = (t) => t.screen.split('\n').filter((l) => l.trim()).at(-1) ?? '';
  // Real key presses, as the keyboard sends them (the `type` command writes to the shell directly).
  const press = (key, char) => send({ cmd: 'key', key, char });
  const keys = async (text) => {
    for (const ch of text) await press(ch === ' ' ? 'space' : ch.toLowerCase(), ch);
  };
  const killLine = async () => {
    await send({ cmd: 'type', text: '\x15' }); // Ctrl+U
    await sleep(300);
  };

  await waitFor((t) => t.screen.trim().length > 0, 8000); // the prompt
  await send({ cmd: 'action', name: 'focus_terminal' });
  await sleep(300);

  // Tab goes to the shell instead of moving focus to the next control.
  await send({ cmd: 'type', text: 'cd scrip' });
  await waitFor((t) => line(t).endsWith('cd scrip'));
  await press('tab');
  let t = await waitFor((t) => line(t).includes('cd scripts'));
  check(line(t).includes('cd scripts'), `Tab reaches the shell, which completes "cd scrip" (${JSON.stringify(line(t))})`);
  await killLine();

  // After cd, only folders.
  await keys('cd s');
  t = await waitFor((t) => t.suggested === 0); // "cd " alone lists every folder, none highlighted
  check(JSON.stringify(t.suggestions) === '["scripts","src"]', `"cd s" suggests the folders, not server.rs or setup.sh (${JSON.stringify(t.suggestions)})`);
  check(t.suggested === 0, 'the first suggestion is highlighted');
  await send({ cmd: 'screenshot', path: path.join(shots, 'tern-complete.png') });

  await press('down');
  t = await term();
  check(t.suggested === 1 && line(t).endsWith('cd s'), '↓ moves through the list and is not sent to the shell');
  await press('enter');
  t = await waitFor((t) => line(t).endsWith('cd src/') && t.suggestions.includes('terminal'));
  check(line(t).endsWith('cd src/'), `Enter types the highlighted folder and a slash (${JSON.stringify(line(t))})`);
  check(JSON.stringify(t.suggestions) === '["terminal"]', `then the folder's own folders are listed (${JSON.stringify(t.suggestions)})`);
  check(t.suggested === null && t.cwd === proj, 'none of them is highlighted, and the command has not run');
  await press('enter');
  t = await waitFor((t) => t.cwd.endsWith('/src'));
  check(t.cwd.endsWith('/src'), 'Enter again runs the command, as no entry is highlighted');

  // Other commands: files too, and nothing is highlighted until ↓ picks an entry.
  await keys('cat m');
  t = await waitFor((t) => t.suggestions.length > 0);
  check(JSON.stringify(t.suggestions) === '["main.rs"]', `"cat m" suggests files (${JSON.stringify(t.suggestions)})`);
  check(t.suggested === null, 'after a command other than cd, no entry is highlighted');
  await press('down');
  t = await term();
  check(t.suggested === 0, '↓ highlights the first entry');
  await press('enter');
  t = await waitFor((t) => line(t).endsWith('cat main.rs'));
  await sleep(300);
  t = await term();
  check(line(t).endsWith('cat main.rs') && t.suggestions.length === 0, `Enter completes the file and the list closes (${JSON.stringify(line(t))})`);
  check(!t.screen.includes('fn main() {}'), 'the command has not run');
  await press('enter');
  t = await waitFor((t) => t.screen.includes('fn main() {}'));
  check(t.screen.includes('fn main() {}'), 'Enter again runs it');

  // After cd the first folder is highlighted as soon as the list opens: Enter, then Enter.
  await keys('cd ..');
  await press('enter');
  await waitFor((t) => t.cwd === proj);
  await keys('cd s');
  await waitFor((t) => t.suggested === 0);
  await press('enter');
  t = await waitFor((t) => line(t).endsWith('cd scripts/'));
  await sleep(300);
  t = await term();
  check(line(t).endsWith('cd scripts/') && t.cwd === proj, `Enter types the first folder without running the command (${JSON.stringify(line(t))})`);
  await press('enter');
  t = await waitFor((t) => t.cwd.endsWith('/scripts'));
  check(t.cwd.endsWith('/scripts'), 'and the next Enter runs it');
  await keys('cd ..');
  await press('enter');
  await waitFor((t) => t.cwd === proj);

  // A folder typed in full is listed (Tab looks inside it) but not highlighted, so Enter runs the command.
  await keys('cd src');
  t = await waitFor((t) => JSON.stringify(t.suggestions) === '["src"]' && t.suggested === null);
  check(JSON.stringify(t.suggestions) === '["src"]' && t.suggested === null, `"cd src" highlights nothing (${JSON.stringify([t.suggestions, t.suggested])})`);
  await press('enter');
  t = await waitFor((t) => t.cwd.endsWith('/src'));
  check(t.cwd.endsWith('/src'), 'Enter runs "cd src" at once');
  await keys('cd ..');
  await press('enter');
  await waitFor((t) => t.cwd === proj);

  // A word that only looks like the start of a name is left alone: Enter runs what was typed.
  await keys('echo s');
  t = await waitFor((t) => t.suggestions.length > 0);
  check(JSON.stringify(t.suggestions) === '["scripts","src","server.rs","setup.sh"]' && t.suggested === null, `"echo s" lists the entries and highlights none (${JSON.stringify([t.suggestions, t.suggested])})`);
  await press('enter');
  const printed = (t) => t.screen.split('\n').some((l) => l.trim() === 's');
  t = await waitFor(printed);
  check(printed(t) && t.suggestions.length === 0, 'Enter runs "echo s" as typed');

  // Tab types the first entry when none is highlighted; names with spaces are escaped.
  await keys('ls My');
  t = await waitFor((t) => t.suggestions.length > 0);
  check(JSON.stringify(t.suggestions) === '["My Folder"]', `"ls My" suggests "My Folder" (${JSON.stringify(t.suggestions)})`);
  await press('tab');
  t = await waitFor((t) => line(t).endsWith('ls My\\ Folder/'));
  check(line(t).endsWith('ls My\\ Folder/'), `Tab types it, its space escaped (${JSON.stringify(line(t))})`);
  await killLine();

  // Hidden folders show once a dot is typed. Escape closes the list, and Enter is the shell's again.
  await keys('cd .h');
  t = await waitFor((t) => t.suggested === 0); // "cd ." lists it too, not highlighted
  check(JSON.stringify(t.suggestions) === '[".hidden"]' && t.suggested === 0, `hidden folders once a dot is typed (${JSON.stringify(t.suggestions)})`);
  await press('escape');
  t = await term();
  check(t.suggestions.length === 0 && line(t).endsWith('cd .h'), 'Escape closes the list and leaves the line alone');
  await press('enter');
  t = await waitFor((t) => t.screen.includes('no such file or directory: .h'));
  check(t.screen.includes('no such file or directory: .h') && t.cwd === proj, 'then Enter runs what was typed');

  // Without a list, ↑ is the shell's history again, and recalling a command shows no list.
  await press('up');
  t = await waitFor((t) => line(t).includes('cd .h'), 2000);
  await sleep(300);
  t = await term();
  check(line(t).includes('cd .h') && t.suggestions.length === 0, `↑ recalls history without opening the list (${JSON.stringify(line(t))})`);
  await killLine();

  // While the scrollback is shown the list is not, so Enter can't take an entry nobody sees.
  await send({ cmd: 'type', text: 'seq 100\n' });
  await waitFor((t) => t.screen.includes('\n100\n'));
  await sleep(600);
  await keys('cd s');
  t = await waitFor((t) => t.suggested === 0);
  await send({ cmd: 'mouse', kind: 'scroll', x: t.grid[0] + 40, y: t.grid[1] + 40, lines: 3 });
  await press('enter');
  t = await waitFor((t) => t.screen.includes('no such file or directory: s'));
  check(t.suggested === null && t.screen.includes('no such file or directory: s'), 'with the scrollback shown, Enter runs what was typed');

  // A program in the foreground gets its keys untouched and no list.
  await send({ cmd: 'type', text: 'cat\n' });
  await sleep(600);
  await keys('cd s');
  await sleep(500);
  t = await term();
  check(t.suggestions.length === 0, 'no list while a program (cat) is running');
  await send({ cmd: 'type', text: '\x03' });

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
