// Checks a Markdown file shown formatted, through the control socket (TERN_TEST=1) with real keys and clicks: the
// palette offers it for Markdown files only; it follows unsaved edits and changes on disk, keeps its place, and going
// back to the source keeps the edits; a relative link opens its file, a heading link scrolls, a web link is the
// browser's (noted, not opened, in tests) and a javascript: link does nothing; no picture is fetched from a server
// (one here counts requests); a document the parser panics on is refused, with Tern still running; and a preview
// moved to another project's editor keeps its links.
// Build first: cargo build --features test-support   Usage: node tests/markdown.mjs [binary]
// Uses your clipboard (its text is put back). Screenshots go to $TERN_SHOTS (default /tmp).
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const bin = process.argv[2] ?? path.join(root, 'target/debug/tern');
const shots = process.env.TERN_SHOTS ?? os.tmpdir();
fs.mkdirSync(shots, { recursive: true });
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-markdown-'));
const proj = path.join(work, 'proj');
const ud = path.join(work, 'ud');
fs.mkdirSync(ud);

// A web server a document's pictures point to. Nothing may ask it for anything.
const requests = [];
const server = http.createServer((req, res) => { requests.push(req.url); res.end(); });
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const port = server.address().port;

fs.cpSync(path.join(root, 'tests/fixtures/markdown'), proj, { recursive: true });
const every = path.join(proj, 'every-element.md');
fs.writeFileSync(every, fs.readFileSync(every, 'utf8').replaceAll('PORT', port));
fs.writeFileSync(path.join(proj, 'main.rs'), 'fn main() {}\n');
const links = path.join(proj, 'links.md');
const filler = Array.from({ length: 60 }, (_, i) => `Paragraph ${i + 1}.`).join('\n\n');
fs.writeFileSync(links, ['[To the guide](docs/guide%20one.md)', '[To nowhere](docs/gone.md)', '[To run](javascript:alert(1))', '[To an app](file:///System/Applications/Calculator.app)', '[To the web](https://example.com/page)', '[To the end](#the-end)', filler, '## The end', 'Last words.', ''].join('\n\n'));
const broken = path.join(proj, 'broken.md');
fs.writeFileSync(broken, 'a\n===\n---\nb\n===');
const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.6 };
fs.writeFileSync(path.join(ud, 'state.json'), JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'markdown', folder: proj, terminals: [{ id: 't1', cwd: proj }], activeTerminalId: 't1', openFiles: [], layout }] }));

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

const child = spawn(bin, [], { env: { ...process.env, TERN_USER_DATA: ud, TERN_TEST: '1', SHELL: '/bin/zsh', ZDOTDIR: ud }, stdio: ['ignore', 'ignore', 'inherit'] });
let exited = false;
child.on('exit', () => (exited = true));
try {
  const { send, close } = await connect();
  const state = async () => (await send({ cmd: 'state' })).workspaces[0];
  const waitFor = async (pred, ms = 6000) => {
    const t0 = Date.now();
    let s;
    while (Date.now() - t0 < ms) {
      s = await state();
      if (pred(s)) return s;
      await sleep(50);
    }
    return s;
  };
  const key = (k, mods, char) => send({ cmd: 'key', key: k, mods, char });
  const shot = async (name) => {
    await sleep(300);
    await send({ cmd: 'screenshot', path: path.join(shots, name) });
  };
  const open = async (file) => {
    await send({ cmd: 'open', path: file });
    await waitFor((s) => s.tabs.includes(path.basename(file)) && s.activeText !== null);
  };
  // What the palette lists for "markdown", with real keys; then Enter on the first, or Escape.
  const palette = async (pick) => {
    await key('p', 'cmd-shift');
    await waitFor((s) => s.palette);
    await send({ cmd: 'palette', op: 'query', value: 'markdown' });
    const s = await waitFor((s) => s.palette?.query === 'markdown');
    await key(pick ? 'enter' : 'escape');
    await waitFor((s) => !s.palette);
    return s.palette.items;
  };
  // The preview reads its file as it is drawn, and macOS draws no window behind others: draw it ("palette" does).
  const drawn = async (pred, ms = 6000) => {
    const t0 = Date.now();
    let s;
    do {
      await sleep(50);
      await send({ cmd: 'palette', op: 'focus' });
      s = await state();
    } while (!(s.rendered && !s.rendered.reading && pred(s.rendered)) && Date.now() - t0 < ms);
    return s;
  };
  // A real click on the text at the start of a block.
  const clickBlock = async (ix) => {
    const r = (await state()).rendered;
    const b = r.blocks.find((b) => b.ix === ix);
    if (!b) throw new Error(`block ${ix} is not on screen: ${JSON.stringify(r)}`);
    await send({ cmd: 'mouse', x: b.x + 60, y: b.y + b.h - 10 });
  };

  await waitFor((s) => s.terminals[0].screen.trim().length > 0, 8000);

  // Only for a Markdown file.
  await open(path.join(proj, 'main.rs'));
  let items = await palette(false);
  check(items.length === 0, `the palette has no Markdown command for a .rs file (${JSON.stringify(items)})`);
  await open(every);
  items = await palette(true);
  check(JSON.stringify(items) === '["Markdown: Open preview"]', `it offers the preview for a .md file (${JSON.stringify(items)})`);
  let s = await drawn((r) => r.text.includes('A paragraph'));
  check(!!s.rendered && !s.rendered.failed, 'Enter shows the file formatted');
  check(s.tabs.length === 2 && s.activeText === fs.readFileSync(every, 'utf8') && !s.activeDirty, 'it is the same tab, its source unchanged');
  // Only what is near the screen is drawn, so its text is gathered page by page.
  let text = s.rendered?.text ?? '';
  let pictures = 0;
  await shot('markdown-1-dark-top.png');
  for (const [i, name] of ['middle', 'end', 'last'].entries()) {
    await key('pagedown');
    await shot(`markdown-${i + 2}-dark-${name}.png`);
    s = await drawn(() => true);
    text += s.rendered.text;
    pictures = Math.max(pictures, s.rendered.pictures);
  }
  check(text.includes('A paragraph with bold, italic, struck out, inline code') && !text.includes('**') && text.includes('The end.'), 'the text is drawn without its Markdown');
  check(!text.includes('must not run') && text.includes('Bold from HTML'), 'simple HTML is drawn; a script is neither run nor shown');
  for (const alt of ['A picture on the web', 'A linked badge', 'A picture by reference', 'A picture in HTML']) check(text.includes(alt), `a picture on the web shows its description: ${alt}`);
  check(pictures === 1, `the local picture is drawn (${pictures})`);
  await send({ cmd: 'settings', op: 'theme', value: 'light' });
  await key('home');
  await shot('markdown-5-light-top.png');
  for (const [i, name] of ['middle', 'end', 'last'].entries()) {
    await key('pagedown');
    await shot(`markdown-${i + 6}-light-${name}.png`);
  }
  await send({ cmd: 'settings', op: 'theme', value: 'dark' });
  check(requests.length === 0, `no picture was asked for from the server (${requests})`);

  // Back to the source, an edit typed there, and the preview shows it. Nothing is written.
  items = await palette(true);
  check(JSON.stringify(items) === '["Markdown: Show source"]', `from the preview the palette offers the source (${JSON.stringify(items)})`);
  s = await waitFor((s) => !s.rendered);
  check(!s.rendered, 'Enter shows the source');
  const onDisk = fs.readFileSync(every, 'utf8');
  for (let i = 0; i < 7; i++) await key('down');
  await key('delete'); // the "A" of "A paragraph"
  s = await waitFor((s) => s.activeDirty);
  check(s.activeDirty && s.activeText.includes('\n paragraph with'), 'the keyboard is in the source: keys edit it');
  await palette(true);
  s = await drawn((r) => r.text.includes('paragraph with bold'));
  check(s.rendered?.text.includes('paragraph with bold') && !s.rendered.text.includes('A paragraph') && s.activeDirty, 'the preview shows the unsaved edit');
  const edited = s.activeText;
  for (const k of ['delete', 'enter', 'backspace']) await key(k);
  s = await state();
  check(s.activeText === edited, 'keys in the preview edit nothing');
  await send({ cmd: 'editor_set', text: s.activeText.replace('# Every element', '# Every element, edited') });
  s = await drawn((r) => r.text.includes('Every element, edited'));
  check(s.rendered.text.includes('Every element, edited'), 'an edit made while it shows is drawn');
  // The button in the file's bar, left of Show in Finder.
  await send({ cmd: 'mouse', x: 1351, y: 91 });
  s = await waitFor((s) => !s.rendered);
  check(!s.rendered && s.activeDirty && s.activeText.includes('\n paragraph with') && s.activeText.includes('Every element, edited'), 'the button in the bar goes back to the source, edits and unsaved mark kept');
  check(fs.readFileSync(every, 'utf8') === onDisk, 'the file on disk is untouched');

  // Links, with real clicks.
  await open(links);
  await send({ cmd: 'mouse', x: 1351, y: 91 });
  s = await drawn((r) => r.count > 0 && r.near > 0);
  check(s.rendered?.count === 68, `the button in the bar opens the preview (${s.rendered?.count} blocks)`);
  check(s.rendered.near < 50, `only the blocks near the screen are kept (${s.rendered.near})`);
  await shot('markdown-9-links.png');
  const tabs = s.tabs.length;
  await clickBlock(2);
  await clickBlock(3);
  await sleep(300);
  s = await state();
  check(s.tabs.length === tabs && s.rendered.opened.length === 0 && !s.notice, 'a javascript: link and a file: link to an app do nothing');
  await clickBlock(4);
  s = await waitFor((s) => s.rendered.opened.length);
  check(JSON.stringify(s.rendered.opened) === '["https://example.com/page"]', `a web link goes to the browser, once clicked (${s.rendered.opened})`);
  await clickBlock(1);
  s = await waitFor((s) => s.notice);
  check(s.notice?.text === 'There is no file docs/gone.md.' && s.tabs.length === tabs, `a link to a missing file says so (${s.notice?.text})`);
  await clickBlock(5);
  s = await drawn((r) => r.top > 10);
  await shot('markdown-10-heading.png');
  check(s.rendered.top > 30 && s.rendered.blocks.some((b) => b.ix === 66), `a heading link scrolls to it (block ${s.rendered.top})`);

  // A change on disk, as an agent makes it: drawn, at the same place.
  s = await drawn((r) => r.top < 66); // the end of the file is on screen, so it stops a little before the heading
  const top = s.rendered.top;
  fs.writeFileSync(links, fs.readFileSync(links, 'utf8') + '\nAdded by an agent.\n\nAnd more.\n');
  s = await drawn((r) => r.text.includes('Added by an agent.'));
  check(s.rendered.text.includes('Added by an agent.') && s.rendered.top === top, `a change on disk is drawn, without moving (block ${s.rendered.top}, was ${top})`);
  fs.writeFileSync(links, fs.readFileSync(links, 'utf8').replace('Paragraph 2.', 'Second.').replace('And more.', 'No more.'));
  s = await drawn((r) => r.text.includes('No more.'));
  check(s.rendered.text.includes('No more.') && s.rendered.top === top, `nor do changes above and below (block ${s.rendered.top})`);
  await key('home');
  s = await drawn((r) => r.top === 0 && r.near > 0);
  await clickBlock(0);
  s = await waitFor((s) => s.tabs.includes('guide one.md'));
  check(s.tabs.includes('guide one.md') && s.activeText.startsWith('# The guide'), `a relative link opens its file in the editor (${s.tabs})`);

  // Opened at a line, as from a search result, a file shown formatted goes to its source.
  await open(links);
  check(!!(await drawn((r) => r.count > 0)).rendered, 'a tab keeps its preview while another is shown');
  await send({ cmd: 'open', path: links, line: 3 });
  s = await waitFor((s) => !s.rendered);
  check(!s.rendered && s.activeText.includes('[To nowhere]'), 'opening it at a line shows the source');
  await open(path.join(proj, 'docs/guide one.md'));

  // Selected and copied.
  const clipboard = execFileSync('pbpaste', { encoding: 'utf8' });
  await palette(true);
  s = await drawn((r) => r.text.includes('Opened from a link.'));
  const [first, line] = s.rendered.blocks;
  await send({ cmd: 'mouse', kind: 'drag', x: first.x + 1, y: first.y + first.h - 12, to_x: line.x + 400, to_y: line.y + line.h - 8 });
  await shot('markdown-11-selected.png');
  await key('c', 'cmd');
  await sleep(200);
  const copied = execFileSync('pbpaste', { encoding: 'utf8' });
  execFileSync('pbcopy', { input: clipboard });
  check(/^The guide\s+Opened from a link\.$/.test(copied), `text is selected across blocks and copied (${JSON.stringify(copied)})`);

  // A document the parser panics on is refused; mended, it is drawn.
  await open(broken);
  await palette(true);
  s = await drawn((r) => r.failed);
  await shot('markdown-12-refused.png');
  check(s.rendered?.failed && !exited, 'a document that makes the parser panic is refused, and Tern is still running');
  await send({ cmd: 'editor_set', text: '# Mended\n' });
  s = await drawn((r) => r.text.includes('Mended'));
  check(s.rendered.text.includes('Mended') && !s.rendered.failed, 'once mended it is drawn');
  await send({ cmd: 'editor_set', text: 'a\n===\n---\nb\n===' });
  s = await drawn((r) => r.failed);
  // ⌘W closes the tab (asking, as it has edits made here), not the terminal.
  await send({ cmd: 'action', name: 'save' });
  await key('w', 'cmd');
  s = await waitFor((s) => !s.tabs.includes('broken.md'));
  check(!s.tabs.includes('broken.md') && s.terminals.length === 1, `⌘W closes the tab, not the terminal (${s.tabs})`);
  // So it does after a click on text since scrolled away.
  await open(links);
  await palette(true);
  await drawn((r) => r.near > 0);
  await clickBlock(8);
  await key('end');
  await drawn((r) => r.top > 20);
  await key('w', 'cmd');
  s = await waitFor((s) => !s.tabs.includes('links.md'));
  check(!s.tabs.includes('links.md') && s.terminals.length === 1, `also after a click on text since scrolled away (${s.tabs})`);
  // A second project, emptied into the first: its preview moves to the first one's editor, and its links open there.
  const other = path.join(work, 'other');
  fs.mkdirSync(other);
  fs.writeFileSync(path.join(other, 'moved.md'), '[To the next](next.md)\n\nMore.\n');
  fs.writeFileSync(path.join(other, 'next.md'), '# Next\n');
  await send({ cmd: 'project', op: 'new', path: other });
  s = await waitFor((s) => s.terminals.length === 2 && s.terminals[1].active);
  if (s.renaming) await key('enter');
  await open(path.join(other, 'moved.md'));
  await palette(true);
  await drawn((r) => r.text.includes('To the next'));
  await send({ cmd: 'action', name: 'select_terminal:0' });
  s = await waitFor((s) => s.terminals[0].active && !s.tabs.includes('moved.md'));
  check(s.panes === 2 && !s.tabs.includes('moved.md'), `each project has its own files (${s.tabs}; ${s.panes} panes)`);
  await send({ cmd: 'tab', op: 'move', index: 1, value: null });
  s = await waitFor((s) => s.panes === 1 && s.tabs.includes('moved.md'));
  await open(path.join(other, 'moved.md'));
  s = await drawn((r) => r.text.includes('To the next'));
  check(s.panes === 1 && s.rendered?.text.includes('To the next'), `the preview moves with its tab (${s.tabs}; ${s.panes} pane)`);
  await clickBlock(0);
  s = await waitFor((s) => s.tabs.includes('next.md'));
  check(s.tabs.includes('next.md') && s.activeText === '# Next\n', `and its link opens a file in the editor it moved to (${s.tabs})`);
  check(requests.length === 0, `still nothing asked for from the server (${requests})`);

  await send({ cmd: 'quit' });
  close();
} catch (e) {
  console.error(e);
  failures.push(String(e));
} finally {
  child.kill();
  server.close();
  await sleep(500); // the shell writes its history as it ends
  if (!process.env.TERN_KEEP) fs.rmSync(work, { recursive: true, force: true });
}
console.log(failures.length ? `\n${failures.length} check(s) failed` : '\nAll checks passed');
process.exit(failures.length ? 1 : 0);
