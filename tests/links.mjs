// Checks links in a terminal through the control socket (TERN_TEST=1), with real pointer moves, ⌘ and ⌘-clicks on
// text a program printed: web addresses, paths with a line and column, folders, paths with spaces, wrapped lines,
// hyperlinks (OSC 8), what is not a link, paths on another computer, and paths on a drive that is slow or no longer
// answers (tests/fixtures/slow-disk.c, built with clang). No browser opens: Tern notes the address.
// Build first: cargo build --features test-support   Usage: node tests/links.mjs [binary]
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const bin = process.argv[2] ?? path.join(root, 'target/debug/tern');
const echo = path.join(root, 'tests/fixtures/mouse-echo.py');
const shots = process.env.TERN_SHOTS ?? os.tmpdir();
fs.mkdirSync(shots, { recursive: true });
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-links-'));
const proj = path.join(work, 'proj');
const outside = path.join(work, 'outside');
const ud = path.join(work, 'ud');
for (const d of [path.join(proj, 'src/components'), path.join(proj, 'docs'), outside, ud]) fs.mkdirSync(d, { recursive: true });
const write = (f, text) => fs.writeFileSync(path.join(proj, f), text);
write('src/components/Header.tsx', Array.from({ length: 60 }, (_, i) => `const line${i + 1} = ${i + 1};\n`).join(''));
write('docs/My Notes.md', '# Notes\n');
write('README.md', '# Proj\n');
execFileSync('git', ['-C', proj, 'init', '-q', '-b', 'main']);
const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.5 };
fs.writeFileSync(path.join(ud, 'state.json'), JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'links', folder: proj, terminals: [{ id: 't1', cwd: proj }], activeTerminalId: 't1', openFiles: [], layout }] }));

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

const slowDisk = path.join(work, 'slow-disk.dylib');
const slowChecks = path.join(work, 'slow-checks');
execFileSync('clang', ['-dynamiclib', '-o', slowDisk, path.join(root, 'tests/fixtures/slow-disk.c')]);

const child = spawn(bin, [], { env: { ...process.env, TERN_USER_DATA: ud, TERN_TEST: '1', DYLD_INSERT_LIBRARIES: slowDisk, SLOW_DISK_LOG: slowChecks }, stdio: 'ignore' });
try {
  const { send, close } = await connect();
  const all = () => send({ cmd: 'state' });
  const state = async () => (await all()).workspaces[0];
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
  const term = (s) => s.terminals[0];
  const type = (text) => send({ cmd: 'type', text });
  // Clears the screen and prints `text` with printf, so only the output is on screen, above the prompt.
  let n = 0;
  const print = async (text, then = '') => {
    const done = `done${++n}`;
    const octal = [...Buffer.from(text)].map((b) => `\\${b.toString(8).padStart(3, '0')}`).join('');
    await type(`clear; printf '${octal}\\n${done}\\n'${then}\n`);
    return waitFor((s) => term(s).screen.split('\n').some((l) => l.trim() === done) && !term(s).screen.includes('printf'));
  };
  // The middle of the first character of `text` on screen. (Lines are kept short: the editor takes half the width.)
  const spot = async (text) => {
    const t = term(await state());
    const row = t.screen.split('\n').findIndex((l) => l.includes(text));
    if (row < 0) throw new Error(`not on screen: ${text}\n${t.screen}`);
    const [x, y, w, h] = t.grid;
    return { x: x + (t.screen.split('\n')[row].indexOf(text) + 0.5) * w, y: y + (row + 0.5) * h };
  };
  const draw = () => send({ cmd: 'palette', op: 'focus' }); // macOS draws no window behind others
  // The link underlined, once the disk has answered and the frame after that is drawn.
  const link = async (ms = 10000) => {
    const t0 = Date.now();
    for (let answered = false; ; await sleep(10)) {
      await draw();
      const t = term(await state());
      if ((answered && !t.lookingForLink) || Date.now() - t0 > ms) return t.link;
      answered = !t.lookingForLink;
    }
  };
  const move = (at, mods = '') => send({ cmd: 'mouse', kind: 'move', ...at, mods });
  const hover = async (text) => {
    await move({ x: 900, y: 700 }, 'cmd'); // away first: a link is looked for again only on another cell
    await move(await spot(text), 'cmd');
    return link();
  };
  const click = async (text, mods = 'cmd') => send({ cmd: 'mouse', kind: 'click', ...(await spot(text)), mods });
  const hold = (mods) => send({ cmd: 'key', key: 'modifiers', mods });
  const opened = async () => (await all()).opened;
  const shot = (name) => send({ cmd: 'screenshot', path: path.join(shots, name) });

  await waitFor((s) => term(s).screen.trim().length > 0);

  // Web addresses, as agents print them.
  await print('⏺ It is at https://github.com/Nirmitee-tech/tern (see http://localhost:3000).');
  check((await hover('github.com')) === 'https://github.com/Nirmitee-tech/tern', `with ⌘ held the address under the pointer is underlined (${await link()})`);
  await shot('links-1-url.png');
  check((await hover('localhost')) === 'http://localhost:3000', `an address ends before the bracket and full stop around it (${await link()})`);
  check((await hover('It is')) === null, 'a word is not underlined');
  await move(await spot('github.com'));
  check((await link()) === null, 'without ⌘ nothing is underlined');
  await click('github.com', '');
  check((await opened()).length === 0, 'a plain click opens nothing');
  await click('github.com');
  await click('localhost');
  let got = await opened();
  check(JSON.stringify(got) === JSON.stringify([{ url: 'https://github.com/Nirmitee-tech/tern', browser: 'chrome' }, { url: 'http://localhost:3000', browser: 'chrome' }]), `⌘-click opens them in Chrome (${JSON.stringify(got)})`);

  // ⌘ pressed and let go with the pointer still, also after typing, and with the keyboard in the editor.
  const address = await spot('github.com');
  await move({ x: address.x, y: address.y });
  await send({ cmd: 'key', key: 'x', char: 'x' });
  await hold('cmd');
  check((await link()) === 'https://github.com/Nirmitee-tech/tern', 'pressing ⌘ underlines the link under a still pointer, right after typing');
  await hold('');
  check((await link()) === null, 'letting ⌘ go removes the underline');
  await send({ cmd: 'key', key: 'backspace' });

  // New output and the wheel move the text: the underline goes with it, or goes.
  await hover('github.com');
  await type('clear\n');
  await waitFor((s) => !term(s).screen.includes('github'));
  await shot('links-2-cleared.png');
  check((await link()) === null, 'the underline goes when the text under it does');
  await print(Array.from({ length: 80 }, (_, i) => (i % 2 ? `https://example.com/page/${i}` : `plain ${i}`)).join('\n'));
  const lines = term(await state()).screen.split('\n');
  const row = lines.findIndex((l) => l.startsWith('https://')) + 4;
  const [gx, gy, gw, gh] = term(await state()).grid;
  const at = { x: gx + 4.5 * gw, y: gy + (row + 0.5) * gh };
  await move(at, 'cmd');
  const before = await link();
  await send({ cmd: 'mouse', kind: 'scroll', ...at, lines: 2, mods: 'cmd' });
  await shot('links-3-scrolled.png');
  const scrolled = term(await state()).screen.split('\n')[row];
  check(before?.startsWith('https://') && scrolled !== before && (await link()) === scrolled, `after the wheel the link now under the pointer is underlined (${before} → ${await link()})`);
  await send({ cmd: 'mouse', kind: 'scroll', ...at, lines: 1, mods: 'cmd' });
  await shot('links-3-scrolled.png');
  check((await link()) === null, 'and none where the wheel brought plain text');
  await send({ cmd: 'mouse', kind: 'scroll', ...at, lines: -20 });

  // An address wrapped over several rows is one link, from any of them.
  const long = `https://example.com/${'segment/'.repeat(40)}end`;
  await print(`go to ${long} now`);
  await move({ x: gx + 2.5 * gw, y: gy + 1.5 * gh }, 'cmd');
  check((await link()) === long, `a wrapped address is one link (${(await link())?.length} characters)`);
  await shot('links-4-wrapped.png');
  await send({ cmd: 'mouse', kind: 'click', x: gx + 2.5 * gw, y: gy + 1.5 * gh, mods: 'cmd' });
  check((await opened()).at(-1).url === long, 'and opens whole');

  // Files, at their line and column. The Files panel stays closed.
  const header = path.join(proj, 'src/components/Header.tsx');
  await print('⏺ Update(src/components/Header.tsx)\n  error at src/components/Header.tsx:42:5: no\n  and [the header](src/components/Header.tsx#L7)\n  oops and/or v0.5.1, e.g. 1.2.3');
  check((await hover('Header.tsx)')) === 'src/components/Header.tsx', `a path in brackets is underlined (${await link()})`);
  await click('Header.tsx)');
  let s = await waitFor((w) => w.tabs.length === 1);
  check(s.tabs.join() === 'Header.tsx' && s.panel === null, `⌘-click opens a file in the editor and leaves Files closed (${s.tabs}, ${s.panel})`);
  check((await hover('components/Header.tsx:42')) === 'src/components/Header.tsx:42:5', `the position is part of the link (${await link()})`);
  await shot('links-5-path.png');
  await click('components/Header.tsx:42');
  s = await waitFor((w) => w.activeCursor?.[0] === 42);
  check(s.activeCursor.join() === '42,5' && s.tabs.length === 1, `and opens the file at its line and column (${s.activeCursor})`);
  await hold('');
  check((await link()) === null, 'with the keyboard in the editor, letting ⌘ go still removes the underline');
  check((await hover('the header')) === '[the header](src/components/Header.tsx#L7)', `a Markdown link is one link (${await link()})`);
  await click('the header');
  s = await waitFor((w) => w.activeCursor?.[0] === 7);
  check(s.activeCursor[0] === 7, `and opens its target at the line it names (${s.activeCursor})`);
  for (const text of ['and/or', 'v0.5.1', 'e.g.', '1.2.3', 'oops']) check((await hover(text)) === null, `"${text}" is not a link`);

  // A folder opens the Files panel on it; with the panel open, a file is selected in it.
  await print("look in src/components/\nor 'docs/My Notes.md' or not");
  check((await hover('src/components/')) === 'src/components/', `a folder is underlined (${await link()})`);
  await click('src/components/');
  const unfolded = (w) => w.files.some((f) => f.trim() === 'Header.tsx');
  s = await waitFor((w) => w.panel === 'files' && unfolded(w));
  check(s.panel === 'files' && s.selected === path.join(proj, 'src/components') && unfolded(s), `⌘-click on a folder shows it in Files (${s.selected})`);
  await waitFor((w) => term(w).screen.includes('docs'));
  check((await hover("My Notes.md' or")) === 'docs/My Notes.md', `a quoted path may have spaces (${await link()})`);
  await click("My Notes.md' or");
  s = await waitFor((w) => w.tabs.includes('My Notes.md') && w.selected?.endsWith('.md'));
  check(s.tabs.includes('My Notes.md') && s.selected === path.join(proj, 'docs/My Notes.md'), `and opens, selected in Files (${s.tabs}, ${s.selected})`);
  await print('wrote docs/My Notes.md today');
  check((await hover('Notes.md today')) === 'docs/My Notes.md', `so may one without quotes, when it exists (${await link()})`);

  // From another folder: that folder's paths first, then the project's.
  await type('cd src/components\n');
  await waitFor((w) => term(w).cwd.endsWith('components'));
  await print('Header.tsx:3\nsrc/components/Header.tsx:4\nREADME.md');
  for (const [text, want] of [['Header.tsx:3', 'Header.tsx:3'], ['src/components/Header', 'src/components/Header.tsx:4'], ['README', 'README.md']]) check((await hover(text)) === want, `${want} is found from src/components (${await link()})`);
  await click('src/components/Header');
  s = await waitFor((w) => w.activeText?.startsWith('const line1 ') && w.activeCursor?.[0] === 4);
  check(s.activeCursor[0] === 4 && s.selected === header, `a path from the repository's top folder opens in a subfolder (${s.activeCursor})`);
  await type('cd ../..\n');
  await waitFor((w) => term(w).cwd === proj);

  // What isn't there, and what is elsewhere.
  await print(`see src/gone.ts:3\n${outside}`);
  check((await hover('src/gone.ts')) === null, 'a path that is not there is not underlined');
  await click('src/gone.ts');
  s = await waitFor((w) => w.notice);
  check(s.notice?.text === "Can't find src/gone.ts." && !s.tabs.includes('gone.ts'), `⌘-click on it says so (${JSON.stringify(s.notice)})`);
  await shot('links-6-missing.png');
  const tail = outside.slice(-12);
  await click(tail);
  s = await waitFor((w) => w.notice?.text.includes('outside'));
  check(s.notice?.text.includes('is outside this project') && s.selected === header, `a folder outside the project says so (${s.notice?.text})`);

  // Hyperlinks (OSC 8): the address comes from the program, not the text. Only the web, mail and files open.
  const osc = (uri, text) => `\x1b]8;;${uri}\x1b\\${text}\x1b]8;;\x1b\\`;
  await print(`${osc('https://example.com/docs', 'the docs')}, ${osc('mailto:a@example.com', 'mail us')}, ${osc(`file://${header}#L9`, 'that file')}, ${osc('x-apple.systempreferences:', 'settings')}`);
  const count = (await opened()).length;
  check((await hover('the docs')) === 'the docs', `a hyperlink's text is underlined (${await link()})`);
  await click('the docs');
  await click('mail us');
  check((await hover('settings')) === null, 'a hyperlink to another app is not a link');
  await click('settings');
  got = (await opened()).slice(count);
  check(JSON.stringify(got) === JSON.stringify([{ url: 'https://example.com/docs', browser: 'chrome' }, { url: 'mailto:a@example.com', browser: 'system' }]), `hyperlinks open their address, mail in the mail app (${JSON.stringify(got)})`);
  await click('that file');
  s = await waitFor((w) => w.activeCursor?.[0] === 9);
  check(s.activeCursor[0] === 9, `a file hyperlink opens in the editor (${s.activeCursor})`);

  // ssh: paths on screen are another computer's. (It waits on a command that does nothing: no network is used.)
  await print('src/components/Header.tsx:5 https://example.com/remote', "; ssh -F /dev/null -o ProxyCommand='sleep 60' nowhere");
  s = await waitFor((w) => term(w).process === 'ssh');
  check(term(s).process === 'ssh', 'ssh is running');
  check((await hover('src/components')) === null, 'under ssh a path is not a link');
  await click('src/components');
  s = await waitFor((w) => w.notice?.text.includes('another computer'));
  check(s.notice?.text.includes('another computer') && s.activeCursor[0] === 9, `⌘-click on it says why (${s.notice?.text})`);
  check((await hover('example.com')) === 'https://example.com/remote', 'an address still is');
  await type('\x03');
  await waitFor((w) => !term(w).process);

  // A program that takes the mouse (Claude Code full screen) hears neither ⌘-clicks nor the pointer under ⌘.
  await type(`clear; python3 '${echo}' alt sgr\n`);
  await waitFor((w) => term(w).screen.includes('READY'));
  await type('https://example.com/agent');
  s = await waitFor((w) => term(w).screen.includes('IN https'));
  check((await hover('example.com')) === 'https://example.com/agent', `links work in a program that takes the mouse (${await link()})`);
  await click('example.com');
  check((await opened()).at(-1).url === 'https://example.com/agent', 'and open');
  await sleep(300);
  check(!term(await state()).screen.includes('ESC'), 'the program hears nothing of it');
  await type('q');
  await waitFor((w) => !term(w).screen.includes('READY'));

  // A drive that is slow, or no longer answers: Tern stays usable while ⌘ is held over a path on it, and looks for one
  // path at a time. Addresses don't wait for it.
  for (const d of ['slow-drive', 'dead-drive']) {
    fs.mkdirSync(path.join(work, d));
    fs.writeFileSync(path.join(work, d, 'notes.txt'), 'notes\n');
  }
  const slow = path.join(work, 'slow-drive/notes.txt');
  await print(`${slow}\nhttps://example.com/meanwhile\n${path.join(work, 'dead-drive/notes.txt')}`);
  const checks = () => (fs.existsSync(slowChecks) ? fs.statSync(slowChecks).size : 0);
  const [onSlow, onAddress, onDead] = [await spot('slow-drive'), await spot('example.com'), await spot('dead-drive')];
  let longest = 0;
  const timed = async (f) => {
    const t0 = Date.now();
    const r = await f();
    longest = Math.max(longest, Date.now() - t0);
    return r;
  };
  for (let i = 0; i < 8; i++) await timed(() => move({ x: onSlow.x + i * gw, y: onSlow.y }, 'cmd'));
  await timed(draw);
  check(longest < 1000 && checks() === 1, `⌘ held along a path on a slow drive doesn't hold Tern up, and asks for it once (${longest} ms, ${checks()} checks)`);
  if (longest >= 1000) throw new Error('Tern waits for the drive: the rest would take minutes');
  await timed(() => move(onAddress, 'cmd'));
  s = await timed(state);
  check(term(s).lookingForLink && term(s).link === 'https://example.com/meanwhile' && longest < 1000, `an address is underlined meanwhile (${term(s).link}, ${longest} ms)`);
  await move(onSlow, 'cmd');
  check((await link()) === slow, `the path is underlined once the drive has answered (${await link()})`);
  await timed(() => send({ cmd: 'mouse', kind: 'click', ...onDead, mods: 'cmd' }));
  await timed(() => move(onDead, 'cmd'));
  await timed(draw);
  check(longest < 1000, `nor does ⌘-click on a drive that no longer answers (${longest} ms)`);
  s = await waitFor((w) => w.notice?.text.includes("isn't answering"), 15000);
  check(s.notice?.text === "The disk isn't answering, so Tern can't open this.", `which says so after a while (${JSON.stringify(s.notice)})`);
  const tabs = s.tabs.length;
  await print('README.md');
  await click('README.md');
  s = await waitFor((w) => w.tabs.length > tabs);
  check(s.tabs.includes('README.md'), `and a click on a file that is there still opens it (${s.tabs})`);
  await hold('');

  // The browser is a setting.
  fs.writeFileSync(path.join(ud, 'settings.json'), JSON.stringify({ openLinksIn: 'system' }));
  await send({ cmd: 'settings', op: 'check' });
  await print('https://example.com/elsewhere');
  await click('example.com');
  got = (await opened()).at(-1);
  check(got.url === 'https://example.com/elsewhere' && got.browser === 'system', `with "openLinksIn": "system" the default browser opens links (${JSON.stringify(got)})`);

  await send({ cmd: 'settings_page', op: 'open' });
  await send({ cmd: 'settings_page', op: 'section', value: 'terminal' });
  await shot('links-7-settings.png');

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
