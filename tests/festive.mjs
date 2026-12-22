// Checks the Christmas greeting (src/festive.rs) through the control socket (TERN_TEST=1): with TERN_FESTIVE=1 the
// first window shows it as Tern starts, a click during it still reaches the project list underneath, and after
// about six seconds it is gone. Without TERN_FESTIVE a test never sees it, whatever the date.
// Build first: cargo build --features test-support   Usage: node tests/festive.mjs [binary]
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
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-festive-'));
const ud = path.join(work, 'ud');
const one = path.join(work, 'one');
const two = path.join(work, 'two');
for (const d of [ud, one, two]) fs.mkdirSync(d, { recursive: true });
const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.5 };
const terms = [{ id: 't1', cwd: one, group: 'g1' }, { id: 't2', cwd: two, group: 'g2' }];
const groups = [{ id: 'g1', name: 'one', color: 'blue' }, { id: 'g2', name: 'two', color: 'green' }];
fs.writeFileSync(path.join(ud, 'state.json'), JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'festive', folder: one, terminals: terms, groups, activeTerminalId: 't1', openFiles: [], layout }] }));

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

// The environment without TERN_FESTIVE, which each run sets or leaves out.
const { TERN_FESTIVE: _, ...base } = process.env;

async function run(env, body) {
  const child = spawn(bin, [], { env: { ...base, ...env, TERN_USER_DATA: ud, TERN_TEST: '1' }, stdio: 'ignore' });
  try {
    const { send, close } = await connect();
    await body(send);
    await send({ cmd: 'quit' });
    close();
  } catch (e) {
    console.error(e);
    failures.push(String(e));
  } finally {
    child.kill();
    await sleep(300);
  }
}

await run({ TERN_FESTIVE: '1' }, async (send) => {
  const started = Date.now();
  const all = async () => send({ cmd: 'state' });
  let s = await all();
  for (let i = 0; i < 40 && !s.workspaces[0]?.rail?.some((r) => r.kind === 'project'); i++) {
    await sleep(50);
    s = await all();
  }
  check(s.greeting === true, 'the first window shows the greeting as Tern starts');
  // Past the fade-in, while the snow is falling.
  await sleep(Math.max(0, 3800 - (Date.now() - started)));
  await send({ cmd: 'screenshot', path: path.join(shots, 'festive-1-greeting.png') });

  // A click during the greeting goes through to the project list underneath.
  const second = s.workspaces[0].rail.filter((r) => r.kind === 'project')[1];
  await send({ cmd: 'mouse', kind: 'click', x: second.x + second.w / 2, y: second.y + second.h / 2 });
  await sleep(200);
  s = await all();
  check(s.greeting === true && s.workspaces[0].projects[1]?.active, `a click during it still selects a project (${second.name})`);

  for (let i = 0; i < 100 && s.greeting; i++) {
    await sleep(100);
    s = await all();
  }
  const took = Date.now() - started;
  check(s.greeting === false && took < 9000, `it is gone after a few seconds (${took} ms)`);
  await send({ cmd: 'screenshot', path: path.join(shots, 'festive-2-after.png') });
});

await run({}, async (send) => {
  await sleep(500);
  const s = await send({ cmd: 'state' });
  check(s.greeting === false, 'without TERN_FESTIVE a test never sees it, whatever the date');
});

if (!process.env.TERN_KEEP) fs.rmSync(work, { recursive: true, force: true });
console.log(failures.length ? `\n${failures.length} check(s) failed` : '\nAll checks passed');
process.exit(failures.length ? 1 : 0);
