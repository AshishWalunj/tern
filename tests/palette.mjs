// Checks the command palette, quick open and project shortcuts through the control socket (TERN_TEST=1), with real
// keys where it matters: ⇧⌘P opens the palette and Escape closes it; picking Format document formats the open file
// (rustfmt here), says when a file is already formatted and when its type has no formatter; ⌘P finds files and
// terminals by name and opens or shows the one picked; a click outside closes it; ⌘1…⌘9 show projects in the list
// order and ⌥⌘1…⌥⌘9 the terminals. The shell is zsh without your own config.
// Build first: cargo build --features test-support   Usage: node tests/palette.mjs [binary]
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
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-palette-'));
const proj = path.join(work, 'proj');
const logs = path.join(work, 'logs-dir');
const ud = path.join(work, 'ud');
const zdot = path.join(work, 'zdot');
for (const d of [path.join(proj, 'src'), logs, ud, zdot]) fs.mkdirSync(d, { recursive: true });
fs.writeFileSync(path.join(proj, 'Cargo.toml'), '[package]\nname = "demo"\nedition = "2021"\n');
fs.writeFileSync(path.join(proj, 'src/main.rs'), 'fn main(){let x=1;println!("{}",x);}\n');
fs.writeFileSync(path.join(proj, 'README.md'), '# Demo\n');
fs.writeFileSync(path.join(proj, 'notes.xyz'), 'not a known type\n');
const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.5 };
// Two projects for ⌘1…⌘9: the terminals in no group (two tabs, for ⌥⌘1…⌥⌘9), and logs.
const terms = [{ id: 't1', cwd: proj }, { id: 't3', cwd: proj }, { id: 't2', cwd: logs, title: 'logs', group: 'g1' }];
const groups = [{ id: 'g1', name: 'logs' }];
fs.writeFileSync(path.join(ud, 'state.json'), JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'palette', folder: proj, terminals: terms, groups, activeTerminalId: 't1', openFiles: [], layout }] }));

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

const child = spawn(bin, [], { env: { ...process.env, TERN_USER_DATA: ud, TERN_TEST: '1', SHELL: '/bin/zsh', ZDOTDIR: zdot }, stdio: 'ignore' });
try {
  const { send, close } = await connect();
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
  const active = (s) => s.terminals.find((t) => t.active)?.id ?? s.terminals.findIndex((t) => t.active);
  const query = (q) => send({ cmd: 'palette', op: 'query', value: q });

  await waitFor((s) => s.terminals.length === 3 && s.terminals[0].screen.trim().length > 0, 8000);
  await send({ cmd: 'action', name: 'focus_terminal' });
  await sleep(300);

  // ⇧⌘P: the palette, every command listed, Format document first; typing narrows it; Escape closes it.
  await key('p', 'cmd-shift');
  let s = await waitFor((s) => s.palette);
  check(s.palette?.mode === 'commands' && s.palette.items[0] === 'Format document' && s.palette.items.length > 15, `⇧⌘P opens the command palette (${JSON.stringify(s.palette?.items?.slice(0, 3))}…)`);
  await shot('palette-1-commands.png');
  await query('format');
  s = await waitFor((s) => s.palette?.query === 'format');
  check(JSON.stringify(s.palette.items) === '["Format document"]', `typing narrows the list (${JSON.stringify(s.palette.items)})`);
  await query('beautify');
  s = await waitFor((s) => s.palette?.query === 'beautify');
  check(JSON.stringify(s.palette.items) === '["Format document"]', 'a command is found by other words for it too');
  await key('escape');
  s = await waitFor((s) => !s.palette);
  check(!s.palette, 'Escape closes it, with something typed');

  // Format document on a Rust file: picked with Enter, the text formatted and left unsaved.
  await send({ cmd: 'open', path: path.join(proj, 'src/main.rs') });
  s = await waitFor((s) => s.tabs.includes('main.rs'));
  await key('p', 'cmd-shift');
  await waitFor((s) => s.palette);
  await query('format');
  await waitFor((s) => s.palette?.query === 'format' && s.palette.selected === 0);
  await key('enter');
  s = await waitFor((s) => s.notice, 15000);
  check(!s.palette, 'Enter runs the command and closes the palette');
  check(s.notice?.text === 'Formatted main.rs with rustfmt. Save it with ⌘S.' && !s.notice.error, `it says what it did (${JSON.stringify(s.notice)})`);
  check(s.activeText === 'fn main() {\n    let x = 1;\n    println!("{}", x);\n}\n' && s.activeDirty, `the file is formatted and not saved yet (${JSON.stringify(s.activeText)})`);
  check(fs.readFileSync(path.join(proj, 'src/main.rs'), 'utf8').startsWith('fn main(){'), 'the file on disk is untouched until ⌘S');
  await shot('palette-2-formatted.png');
  await send({ cmd: 'action', name: 'format_document' });
  s = await waitFor((s) => s.notice?.text?.includes('already'), 15000);
  check(s.notice?.text === 'main.rs is already formatted (rustfmt).', `formatting again changes nothing (${s.notice?.text})`);

  // A file type with no formatter.
  await send({ cmd: 'open', path: path.join(proj, 'notes.xyz') });
  await waitFor((s) => s.tabs.includes('notes.xyz'));
  await send({ cmd: 'action', name: 'format_document' });
  s = await waitFor((s) => s.notice?.error, 5000);
  check(s.notice?.text?.startsWith("Tern can't format notes.xyz: Format Document works on Rust"), `an unknown file type is reported (${s.notice?.text})`);
  await shot('palette-3-unsupported.png');

  // ⌘P: files and terminals by name. A file is opened, a terminal shown.
  await send({ cmd: 'action', name: 'focus_terminal' });
  await key('p', 'cmd');
  s = await waitFor((s) => s.palette?.files > 0);
  check(s.palette?.mode === 'open' && s.palette.items[0] === 'terminal:proj' && s.palette.items.includes('src/main.rs'), `⌘P lists the terminals, then the project's files (${JSON.stringify(s.palette?.items)})`);
  await query('readme');
  s = await waitFor((s) => s.palette?.query === 'readme');
  check(JSON.stringify(s.palette.items) === '["README.md"]', `a file is found by its name (${JSON.stringify(s.palette.items)})`);
  await shot('palette-4-quick-open.png');
  await key('enter');
  s = await waitFor((s) => !s.palette && s.tabs.includes('README.md'));
  check(s.tabs.includes('README.md') && !s.palette, `Enter opens it (${JSON.stringify(s.tabs)})`);
  await key('p', 'cmd');
  await waitFor((s) => s.palette?.files > 0);
  await query('logs');
  s = await waitFor((s) => s.palette?.query === 'logs');
  check(s.palette.items[0] === 'terminal:logs', `a terminal is found by its name, marked as one (${JSON.stringify(s.palette.items)})`);
  await key('enter');
  s = await waitFor((s) => !s.palette && active(s) === 't2');
  check(active(s) === 't2', `Enter on a terminal shows it (${active(s)})`);

  // A click outside closes it.
  await key('p', 'cmd-shift');
  await waitFor((s) => s.palette);
  await send({ cmd: 'mouse', kind: 'click', x: 40, y: 600 });
  s = await waitFor((s) => !s.palette);
  check(!s.palette, 'a click outside closes the palette');

  // ⌘1…⌘9: projects in the list order; ⌥⌘1…⌥⌘9: the shown project's tabs.
  await key('1', 'cmd');
  s = await waitFor((s) => active(s) === 't1');
  check(active(s) === 't1', `⌘1 shows the first project (${active(s)})`);
  await key('2', 'cmd');
  s = await waitFor((s) => active(s) === 't2');
  check(active(s) === 't2', `⌘2 the second (${active(s)})`);
  await key('9', 'cmd');
  s = await state();
  check(active(s) === 't2', '⌘9 with no ninth project does nothing');
  await key('1', 'cmd');
  await key('2', 'cmd-alt');
  s = await waitFor((s) => active(s) === 't3');
  check(active(s) === 't3', `⌥⌘2 shows the project's second tab (${active(s)})`);
  await key('1', 'cmd-alt');
  s = await waitFor((s) => active(s) === 't1');
  check(active(s) === 't1', `⌥⌘1 its first (${active(s)})`);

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
