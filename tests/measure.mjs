// Memory (macOS physical footprint, as Activity Monitor shows) and CPU of the native app in the
// same four situations used for the Electron version. Usage: node tests/measure.mjs [binary] [label]
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const bin = process.argv[2] ?? path.join(root, 'target/release/tern');
const label = process.argv[3] ?? 'native';
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-measure-'));
const repo = path.join(work, 'demo-app');
const ud = path.join(work, 'ud');
fs.mkdirSync(path.join(repo, 'src'), { recursive: true });
fs.mkdirSync(ud);
const ts = Array.from({ length: 400 }, (_, i) => `export function handler${i}(req: Request): Response {\n  return new Response('ok ${i}');\n}\n`).join('\n');
fs.writeFileSync(path.join(repo, 'src', 'server.ts'), ts);
fs.writeFileSync(path.join(repo, 'package.json'), JSON.stringify({ name: 'demo', scripts: { dev: 'node server.js' } }, null, 2));
const git = (...a) => execFileSync('git', ['-C', repo, '-c', 'user.email=t@t', '-c', 'user.name=t', ...a]);
git('init', '-q', '-b', 'main');
git('add', '.');
git('commit', '-qm', 'init');
fs.appendFileSync(path.join(repo, 'src', 'server.ts'), '\n// changed\n');
const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.5 };
fs.writeFileSync(path.join(ud, 'state.json'), JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'demo-app', folder: repo, layout, openFiles: [], activeTerminalId: 't1',
  terminals: [{ id: 't1', cwd: repo }, { id: 't2', cwd: path.join(repo, 'src') }, { id: 't3', cwd: work }] }] }));

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
// macOS sets what is in the app's Info.plist (scripts/bundle.sh) when it opens Tern.app; this starts the program itself.
const plist = fs.readFileSync(path.join(root, 'scripts/bundle.sh'), 'utf8').match(/<key>LSEnvironment<\/key><dict>(.*)<\/dict>/)?.[1] ?? '';
const appEnv = Object.fromEntries([...plist.matchAll(/<key>(.*?)<\/key><string>(.*?)<\/string>/g)].map((m) => [m[1], m[2]]));
const child = spawn(bin, [], { env: { ...process.env, ...appEnv, TERN_USER_DATA: ud, TERN_TEST: 'front' }, stdio: 'ignore' });
const pid = child.pid;
const footprint = () => {
  const out = execFileSync('footprint', ['-p', String(pid)], { encoding: 'utf8' });
  const m = /Footprint:\s*([\d.]+)\s*([KMG])B/.exec(out);
  return m ? Math.round(Number(m[1]) * (m[2] === 'G' ? 1024 : m[2] === 'K' ? 1 / 1024 : 1)) : 0;
};
const breakdown = (label) => {
  if (!process.env.BREAKDOWN) return;
  const out = execFileSync('footprint', ['-p', String(pid)], { encoding: 'utf8' });
  const rows = out.split('\n').filter((l) => /^\s*[\d.]+ [KMG]?B/.test(l)).slice(0, 6);
  console.log(`--- ${label}\n${rows.join('\n')}`);
};
const cpuSeconds = () => execFileSync('ps', ['-o', 'time=', '-p', String(pid)], { encoding: 'utf8' }).trim().split(':').map(Number).reduce((a, n) => a * 60 + n, 0);
const cpu = async (ms) => {
  const a = cpuSeconds();
  const t0 = Date.now();
  await sleep(ms);
  return Math.round(((cpuSeconds() - a) / ((Date.now() - t0) / 1000)) * 1000) / 10;
};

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

const results = {};
await sleep(6000);
results.idle = { memoryMB: footprint(), cpu: await cpu(10000) };

await send({ cmd: 'action', name: 'toggle_files' });
await send({ cmd: 'open', path: path.join(repo, 'package.json') });
await send({ cmd: 'open', path: path.join(repo, 'src', 'server.ts') });
await sleep(1000);
await send({ cmd: 'git_open', path: 'src/server.ts', staged: false });
await send({ cmd: 'open', path: path.join(repo, 'src', 'server.ts') });
await sleep(6000);
results.files = { memoryMB: footprint(), cpu: await cpu(10000) };
await sleep(20000);
results.files.settledMB = footprint();
results.files.settledCpu = await cpu(10000);
breakdown('files settled');
if (process.env.BREAKDOWN) {
  await send({ cmd: 'action', name: 'focus_terminal' });
  const samples = [];
  for (let i = 0; i < 8; i++) {
    await sleep(5000);
    samples.push(footprint());
  }
  console.log('after focusing the terminal, every 5 s:', samples.join(', '), 'MB');
  breakdown('files, terminal focused');
}

await send({ cmd: 'action', name: 'select_terminal:1' });
await send({ cmd: 'type', text: 'for i in $(seq 1 100000); do echo "GET /api/items/$i 200 in 3ms"; sleep 0.02; done\n' });
await send({ cmd: 'action', name: 'select_terminal:0' });
await sleep(1500);
results.background = { cpu: await cpu(10000) };
await send({ cmd: 'action', name: 'select_terminal:1' });
await send({ cmd: 'type', text: '\x03' });
await send({ cmd: 'action', name: 'select_terminal:0' });
await sleep(1500);

const burst = cpu(6000);
await send({ cmd: 'type', text: 'seq 1 300000\n' });
results.burst = { cpu: await burst };
await sleep(4000);
results.burst.memoryAfterMB = footprint();
breakdown('after burst');

await send({ cmd: 'quit' });
await sleep(500);
child.kill();
fs.rmSync(work, { recursive: true, force: true });
console.log(`\n=== ${label} (one process) ===`);
for (const [k, v] of Object.entries(results)) console.log(k.padEnd(11), JSON.stringify(v));
