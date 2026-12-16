// Checks that Tern gives back the memory of pictures and big files once they are closed, and of a formatted Markdown
// file's pictures while it isn't on screen, started as the app is: with what its Info.plist (scripts/bundle.sh) sets.
// Also that programs in its terminals don't get that setting.
// Memory is the physical footprint, as Activity Monitor shows it. macOS draws nothing while the screen is locked.
// Build first: cargo build --features test-support   Usage: node tests/memory.mjs [binary]
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import zlib from 'node:zlib';

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const bin = process.argv[2] ?? path.join(root, 'target/debug/tern');
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-memory-'));
const ud = path.join(work, 'ud');
const zdot = path.join(work, 'zdot');
const proj = path.join(work, 'proj');
const other = path.join(work, 'other');
for (const d of [ud, zdot, proj, other]) fs.mkdirSync(d);

// A screenshot's worth of pixels: about 20 MB once decoded.
const picture = (name, shade) => {
  const [w, h] = [2880, 1800];
  const chunk = (type, data) => {
    const body = Buffer.concat([Buffer.from(type), data]);
    const [size, crc] = [Buffer.alloc(4), Buffer.alloc(4)];
    size.writeUInt32BE(data.length);
    crc.writeUInt32BE(zlib.crc32(body));
    return Buffer.concat([size, body, crc]);
  };
  const header = Buffer.alloc(13);
  header.writeUInt32BE(w, 0);
  header.writeUInt32BE(h, 4);
  header.set([8, 6], 8); // 8 bits each of red, green, blue and alpha
  const rows = Buffer.alloc((w * 4 + 1) * h, shade);
  for (let y = 0; y < h; y++) rows[y * (w * 4 + 1)] = 0; // no filter
  const file = path.join(proj, name);
  fs.writeFileSync(file, Buffer.concat([Buffer.from('\x89PNG\r\n\x1a\n', 'latin1'), chunk('IHDR', header), chunk('IDAT', zlib.deflateSync(rows)), chunk('IEND', Buffer.alloc(0))]));
  return file;
};
const pictures = Array.from({ length: 6 }, (_, i) => picture(`p${i}.png`, 40 + 30 * i));
const code = Array.from({ length: 5500 }, (_, i) => `export function handler${i}(req: Request): Response {\n  return new Response('ok ${i}');\n}\n`).join('\n');
const files = Array.from({ length: 5 }, (_, i) => path.join(proj, `b${i}.ts`));
for (const f of files) fs.writeFileSync(f, code);
// Short, so that without its pictures it would fit on the screen and leave nothing to scroll.
const doc = path.join(proj, 'doc.md');
fs.writeFileSync(doc, '# Screenshots\n\n![one](p0.png)\n\n![two](p1.png)\n\n![three](p2.png)\n\nThe end.\n');
fs.writeFileSync(path.join(ud, 'settings.json'), JSON.stringify({ checkForUpdates: false }));
const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.6 };
fs.writeFileSync(path.join(ud, 'state.json'), JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'memory', folder: proj, terminals: [{ id: 't1', cwd: proj, group: 'g1' }, { id: 't2', cwd: other, group: 'g2' }], groups: [{ id: 'g1', name: 'proj' }, { id: 'g2', name: 'other' }], activeTerminalId: 't1', openFiles: [], layout }] }));

const failures = [];
const check = (ok, what) => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`);
  if (!ok) failures.push(what);
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const script = fs.readFileSync(path.join(root, 'scripts/bundle.sh'), 'utf8');
const plist = path.join(work, 'Info.plist');
fs.writeFileSync(plist, script.match(/<<PLIST\n([\s\S]*?)\nPLIST\n/)[1].replaceAll('$VERSION', '1.0.0'));
const appEnv = JSON.parse(execFileSync('plutil', ['-convert', 'json', '-o', '-', plist], { encoding: 'utf8' })).LSEnvironment ?? {};
check(appEnv.MallocLargeCache === '0', `the app is opened with macOS's cache of freed memory off (${JSON.stringify(appEnv)})`);

const child = spawn(bin, [], { env: { ...process.env, ...appEnv, TERN_USER_DATA: ud, TERN_TEST: '1', SHELL: '/bin/zsh', ZDOTDIR: zdot }, stdio: 'ignore' });
try {
  let send;
  for (let i = 0; i < 100 && !send; i++) {
    await sleep(100);
    try {
      const c = await new Promise((res, rej) => { const s = net.connect(path.join(ud, 'tern.sock'), () => res(s)); s.once('error', rej); });
      let buf = '';
      const w = [];
      c.on('data', (d) => { buf += d; let i; while ((i = buf.indexOf('\n')) >= 0) { const l = buf.slice(0, i); buf = buf.slice(i + 1); w.shift()(JSON.parse(l)); } });
      send = (o) => new Promise((r) => { w.push(r); c.write(JSON.stringify(o) + '\n'); });
    } catch {}
  }
  if (!send) throw new Error('no control socket');
  const state = async () => (await send({ cmd: 'state' })).workspaces[0];
  const waitFor = async (pred, ms = 15000) => {
    const t0 = Date.now();
    let s = await state();
    while (!pred(s) && Date.now() - t0 < ms) {
      await sleep(100);
      s = await state();
    }
    return s;
  };
  const draw = () => send({ cmd: 'palette', op: 'focus' });
  const memory = () => {
    const m = /Footprint:\s*([\d.]+)\s*([KMG])B/.exec(execFileSync('footprint', ['-p', String(child.pid)], { encoding: 'utf8' }));
    return Math.round(Number(m[1]) * { K: 1 / 1024, M: 1, G: 1024 }[m[2]]);
  };
  // The lowest of a few readings: for the first seconds, about 100 MB extra comes and goes in any build.
  const settled = async () => {
    const all = [];
    for (let i = 0; i < 8; i++) {
      await sleep(1000);
      all.push(memory());
    }
    return Math.min(...all);
  };
  const open = async (paths) => {
    for (const p of paths) {
      await send({ cmd: 'open', path: p });
      await draw();
      await sleep(400); // it is read and decoded apart from drawing
      await draw();
    }
    return memory();
  };
  const closeAll = async () => {
    for (let n = (await state()).tabs.length; n > 0; n--) {
      await send({ cmd: 'mouse', x: 722, y: 57 }); // the first tab: ⌘W closes a tab only while the editor has the keyboard
      await draw();
      await send({ cmd: 'action', name: 'close_tab' });
      await draw();
    }
    const s = await waitFor((s) => s.tabs.length === 0);
    check(s.tabs.length === 0 && s.terminals.length === 2, `every tab is closed, and the terminals stay (${s.tabs})`);
  };

  await waitFor((s) => s.terminals[0]?.screen.trim());
  await send({ cmd: 'type', text: 'echo "shell: [$MallocLargeCache]"\n' });
  const s = await waitFor((s) => /^shell: \[/m.test(s.terminals[0].screen));
  check(/^shell: \[\]/m.test(s.terminals[0].screen), 'a program in a terminal does not get that setting');

  const start = await settled();
  const withPictures = await open(pictures);
  check(withPictures > start + 100, `six pictures take memory while they are open (${start} → ${withPictures} MB)`);
  await closeAll();
  const afterPictures = await settled();
  check(afterPictures < start + 50, `and give it back once closed (${afterPictures} MB)`);

  const withFiles = await open(files);
  await closeAll();
  const afterFiles = await settled();
  check(afterFiles < start + 70, `so do five big files (${withFiles} → ${afterFiles} MB)`);

  // A formatted Markdown file keeps its pictures only while it is on screen, and is as it was when it is again: from the
  // first time it is drawn, while they load.
  const inView = async () => {
    const r = (await state()).rendered;
    return { pictures: r?.pictures, place: r && JSON.stringify(r.blocks.map((b) => [b.ix, Math.round(b.y), Math.round(b.h)])), text: r?.text };
  };
  const drawn = async (pred) => {
    let v;
    for (let i = 0; i < 100; i++) {
      await draw();
      v = await inView();
      if (pred(v)) break;
      await sleep(100);
    }
    return v;
  };
  await send({ cmd: 'open', path: doc });
  await draw();
  await send({ cmd: 'key', key: 'p', mods: 'cmd-shift' });
  await waitFor((s) => s.palette);
  await send({ cmd: 'palette', op: 'query', value: 'markdown' });
  await waitFor((s) => s.palette?.query === 'markdown');
  await send({ cmd: 'key', key: 'enter' });
  await drawn((v) => v.pictures === 3);
  const top = (await state()).rendered.blocks[1];
  await send({ cmd: 'mouse', kind: 'scroll', x: top.x + 60, y: top.y + 40, lines: -27 });
  await draw();
  const before = await inView();
  check(before.pictures === 3 && !before.place.startsWith('[[0,'), `a formatted file with three pictures is scrolled down (${before.pictures}, ${before.place})`);
  const shown = await settled();
  const hidden = async (what, hide, show) => {
    await hide();
    await draw();
    const without = await settled();
    check(without < shown - 80, `its pictures leave memory with ${what} on screen (${shown} → ${without} MB)`);
    await show();
    await draw();
    const first = await inView();
    const then = await drawn((v) => v.pictures === 3);
    check(first.place === before.place, `back from ${what}, it is where it was at once (${first.pictures} pictures, ${first.place})`);
    check(then.pictures === 3 && then.place === before.place, `and once its pictures are there again (${then.pictures} pictures, ${then.place})`);
  };
  const openDoc = () => send({ cmd: 'open', path: doc });
  await hidden('another tab', () => send({ cmd: 'open', path: files[0] }), openDoc);
  await hidden('another project', () => send({ cmd: 'project', op: 'select', index: 1 }), () => send({ cmd: 'project', op: 'select', index: 0 }));
  await hidden('the Settings page', () => send({ cmd: 'settings_page', op: 'open' }), () => send({ cmd: 'settings_page', op: 'close' }));

  // Also when the file changed meanwhile.
  await send({ cmd: 'open', path: files[0] });
  await draw();
  fs.appendFileSync(doc, '\nOne more line.\n');
  await openDoc();
  const changed = await drawn((v) => v.pictures === 3 && v.text.includes('One more line.'));
  const places = (v) => JSON.parse(v.place).slice(0, 3).join(' ');
  check(changed.text.includes('One more line.') && places(changed) === places(before), `with a line added to the file meanwhile, it is still there (${changed.place})`);
  await send({ cmd: 'quit' });
} catch (e) {
  console.error(e);
  failures.push(String(e));
} finally {
  child.kill();
  // The shell may still be writing its history there.
  if (!process.env.TERN_KEEP) fs.rmSync(work, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
}
console.log(failures.length ? `\n${failures.length} check(s) failed` : '\nAll checks passed');
process.exit(failures.length ? 1 : 0);
