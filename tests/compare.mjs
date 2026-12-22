// Compares Tern with Apple's Terminal and Warp on the same work: three terminals, each running Claude Code in
// the given folders, at the same window size; then heavy output and steady output in the first terminal.
// Memory is the physical footprint (what Activity Monitor shows) of every process of the app, not counting the
// shells and programs running in it; CPU is the share of one core.
//
// Tern starts a fresh instance of the given binary. Terminal is measured only when it is not already running
// (it is opened, measured, and its windows closed). Warp is never touched: a running Warp is measured as it is,
// in moments when the Claude Code sessions inside it are idle, so its numbers include whatever it has open.
//
// Usage: node tests/compare.mjs <folder1> <folder2> <folder3> [--tern target/release/tern] [--size 1512x949]
// The folders should be ones Claude Code already trusts, so it opens straight to its prompt.
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const args = process.argv.slice(2);
const opt = (name, def) => {
  const i = args.indexOf(name);
  return i >= 0 ? args.splice(i, 2)[1] : def;
};
const ternBin = path.resolve(opt('--tern', path.join(root, 'target/release/tern')));
const [winW, winH] = opt('--size', '1512x949').split('x').map(Number);
const dirs = args.map((d) => path.resolve(d));
if (dirs.length !== 3) {
  console.error('Give three folders for the three Claude Code sessions.');
  process.exit(2);
}
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-compare-'));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const run = (cmd, a) => execFileSync(cmd, a, { encoding: 'utf8' });
const osa = (...lines) => run('osascript', lines.flatMap((l) => ['-e', l]));

// ---------- measuring ----------

const procs = () =>
  run('ps', ['-axo', 'pid=,ppid=,comm=']).split('\n').filter(Boolean).map((l) => {
    const m = /^\s*(\d+)\s+(\d+)\s+(.*)$/.exec(l);
    return { pid: +m[1], ppid: +m[2], comm: m[3] };
  });
const appPids = (prefix) => procs().filter((p) => p.comm.startsWith(prefix)).map((p) => p.pid);
const footprintMB = (pids) =>
  pids.reduce((sum, pid) => {
    try {
      const m = /Footprint:\s*([\d.]+)\s*([KMG])B/.exec(run('footprint', ['-p', String(pid)]));
      return sum + (m ? Number(m[1]) * (m[2] === 'G' ? 1024 : m[2] === 'K' ? 1 / 1024 : 1) : 0);
    } catch {
      return sum;
    }
  }, 0);
const cpuSeconds = (pids) => {
  if (!pids.length) return 0;
  return run('ps', ['-o', 'time=', '-p', pids.join(',')])
    .split('\n')
    .filter(Boolean)
    .reduce((sum, t) => sum + t.trim().split(':').map(Number).reduce((a, n) => a * 60 + n, 0), 0);
};
/** Memory (average and peak, sampled each second) and CPU % over `ms`. */
async function sample(pids, ms) {
  const c0 = cpuSeconds(pids);
  const t0 = Date.now();
  const mem = [];
  while (Date.now() - t0 < ms) {
    mem.push(footprintMB(pids));
    await sleep(1000);
  }
  const cpu = ((cpuSeconds(pids) - c0) / ((Date.now() - t0) / 1000)) * 100;
  return { memAvg: Math.round(mem.reduce((a, b) => a + b, 0) / mem.length), memMax: Math.round(Math.max(...mem)), cpu: Math.round(cpu * 10) / 10 };
}
const descendants = (pid) => {
  const all = procs();
  const out = [];
  const walk = (p) => all.filter((x) => x.ppid === p).forEach((x) => { out.push(x); walk(x.pid); });
  walk(pid);
  return out;
};

// The commands every terminal runs, writing their start and end times to a file.
const stamp = `perl -MTime::HiRes=time -e 'printf "%.3f\\n", time'`;
const burstCmd = (mark) => `clear; t0=$(${stamp}); seq 1 1000000; t1=$(${stamp}); echo "$t0 $t1" > ${mark}`;
const streamCmd = (mark) => `clear; perl -e '$|=1; for (1..1000) { print "line $_ ", "x" x 70, "\\n"; select(undef,undef,undef,0.02) }'; echo done > ${mark}`;
async function waitFile(f, ms = 120000) {
  const t0 = Date.now();
  while (Date.now() - t0 < ms) {
    if (fs.existsSync(f) && fs.readFileSync(f, 'utf8').trim()) return fs.readFileSync(f, 'utf8').trim();
    await sleep(100);
  }
  throw new Error(`timed out waiting for ${f}`);
}
/** Runs the heavy-output and steady-output tests in the first terminal; `type` runs a command there. */
async function outputTests(pids, type, name) {
  const burstMark = path.join(work, `${name}-burst`);
  const c0 = cpuSeconds(pids);
  await type(burstCmd(burstMark));
  const [t0, t1] = (await waitFile(burstMark)).split(' ').map(Number);
  const burstSecs = t1 - t0;
  const burstCpu = ((cpuSeconds(pids) - c0) / burstSecs) * 100;
  await sleep(1500);
  const afterBurst = Math.round(footprintMB(pids));
  await sleep(5000);
  const streamMark = path.join(work, `${name}-stream`);
  await type(streamCmd(streamMark));
  await sleep(2000);
  const stream = await sample(pids, 15000);
  await waitFile(streamMark);
  await sleep(8000);
  const settled = Math.round(footprintMB(pids));
  return { burstSecs: Math.round(burstSecs * 100) / 100, burstCpu: Math.round(burstCpu), afterBurst, streamCpu: stream.cpu, streamMem: stream.memAvg, settled };
}

const results = {};

// ---------- Warp (measured as it is) ----------

const warpMain = appPids('/Applications/Warp.app/');
if (warpMain.length) {
  console.log('Warp: measuring as it is, in 5-second slices; slices where its Claude Code sessions work are left out.');
  const server = warpMain.find((p) => procs().some((x) => x.ppid === p && x.comm.endsWith('zsh'))) ?? warpMain[warpMain.length - 1];
  const claudes = () => descendants(server).filter((p) => !/zsh|login/.test(p.comm)).map((p) => p.pid);
  const sessions = procs().filter((x) => x.ppid === server).length;
  const idle = [];
  const busy = [];
  for (let i = 0; i < 24 && idle.length < 6; i++) {
    const kids = claudes();
    const k0 = cpuSeconds(kids);
    const s = await sample(warpMain, 5000);
    const kidCpu = ((cpuSeconds(kids) - k0) / 5) * 100;
    (kidCpu < 3 ? idle : busy).push(s);
  }
  const avg = (xs, k) => (xs.length ? Math.round((xs.reduce((a, s) => a + s[k], 0) / xs.length) * 10) / 10 : null);
  results.warp = { sessions, idleSlices: idle.length, busySlices: busy.length, idleCpu: avg(idle, 'cpu'), idleMem: avg(idle, 'memAvg'), busyCpu: avg(busy, 'cpu'), mem: Math.round(footprintMB(warpMain)) };
  console.log('  ', JSON.stringify(results.warp));
} else {
  console.log('Warp is not running; skipped.');
}

// ---------- Tern (a fresh instance) ----------

{
  console.log(`Tern: ${ternBin}`);
  const ud = path.join(work, 'tern-data');
  fs.mkdirSync(ud);
  const terminals = dirs.map((cwd, i) => ({ id: `t${i}`, cwd }));
  fs.writeFileSync(path.join(ud, 'state.json'), JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'compare', folder: dirs[0], terminals, activeTerminalId: 't0', openFiles: [],
    layout: { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.5 }, bounds: { x: 0, y: 33, width: winW, height: winH } }] }));
  const child = spawn(ternBin, [], { env: { ...process.env, TERN_USER_DATA: ud, TERN_TEST: 'front' }, stdio: 'ignore' });
  let c;
  for (let i = 0; i < 100 && !c; i++) {
    await sleep(100);
    try { c = await new Promise((res, rej) => { const s = net.connect(path.join(ud, 'tern.sock'), () => res(s)); s.once('error', rej); }); } catch {}
  }
  let buf = '';
  const w = [];
  c.on('data', (d) => { buf += d; let i; while ((i = buf.indexOf('\n')) >= 0) { const l = buf.slice(0, i); buf = buf.slice(i + 1); w.shift()(JSON.parse(l)); } });
  const send = (o) => new Promise((r) => { w.push(r); c.write(JSON.stringify(o) + '\n'); });
  const pids = [child.pid];
  await sleep(4000);
  for (let i = 2; i >= 0; i--) {
    await send({ cmd: 'action', name: `select_terminal:${i}` });
    await send({ cmd: 'type', text: 'claude\n' });
    await sleep(1500);
  }
  await sleep(25000);
  const idle = await sample(pids, 30000);
  // Leave Claude Code in the first terminal, then run the output tests there.
  await send({ cmd: 'type', text: '\u0003' });
  await sleep(500);
  await send({ cmd: 'type', text: '\u0003' });
  await sleep(3000);
  const out = await outputTests(pids, async (cmd) => { await send({ cmd: 'type', text: `${cmd}\n` }); }, 'tern');
  results.tern = { idleMem: idle.memAvg, idleMax: idle.memMax, idleCpu: idle.cpu, ...out };
  console.log('  ', JSON.stringify(results.tern));
  for (let i = 1; i < 3; i++) {
    await send({ cmd: 'action', name: `select_terminal:${i}` });
    await send({ cmd: 'type', text: '\u0003' });
    await sleep(300);
    await send({ cmd: 'type', text: '\u0003' });
  }
  await sleep(1000);
  await send({ cmd: 'quit' });
  c.end();
  await sleep(1000);
  child.kill();
}

// ---------- Terminal (only when it is not already running) ----------

const TERMINAL = '/System/Applications/Utilities/Terminal.app/';
if (appPids(TERMINAL).length) {
  console.log('Terminal is already running; skipped so its windows are left alone.');
} else {
  console.log('Terminal: three windows of the same size, stacked (tabs cannot be opened without Accessibility permission).');
  const q = (s) => s.replace(/\\/g, '\\\\').replace(/"/g, '\\"');
  const bounds = `{0, 33, ${winW}, ${33 + winH}}`;
  // Terminal's shells do not inherit this environment; pass on the setting that keeps these Claude Code
  // sessions out of the saved history, as the ones in Tern are (when this runs inside Claude Code).
  const child = process.env.CLAUDE_CODE_CHILD_SESSION ? `CLAUDE_CODE_CHILD_SESSION='${process.env.CLAUDE_CODE_CHILD_SESSION}' ` : '';
  osa('tell application "Terminal" to activate');
  await sleep(3000);
  // Close the window(s) Terminal opens at launch, then one window per folder.
  osa('tell application "Terminal" to close every window saving no');
  for (const d of dirs) osa(`tell application "Terminal" to do script "cd '${q(d)}' && ${q(child)}claude"`);
  osa(`tell application "Terminal" to set bounds of every window to ${bounds}`);
  const pids = appPids(TERMINAL);
  await sleep(25000);
  const idle = await sample(pids, 30000);
  // Each window's tty, to stop the Claude Code running in it.
  const ttys = osa('tell application "Terminal" to get tty of tab 1 of every window').trim().split(', ').map((t) => t.replace('/dev/', ''));
  const front = osa('tell application "Terminal" to get tty of tab 1 of window 1').trim().replace('/dev/', '');
  // Ctrl-C twice, typed into the window as a person would; then make sure it is gone.
  const ctrlC = (win) => osa(`tell application "Terminal" to do script (ASCII character 3) in window ${win}`);
  const stopClaude = async (win, tty) => {
    ctrlC(win);
    await sleep(500);
    ctrlC(win);
    await sleep(2500);
    try { execFileSync('pkill', ['-TERM', '-t', tty, '-f', 'claude']); } catch {}
  };
  await stopClaude(1, front);
  await sleep(3000);
  const out = await outputTests(pids, async (cmd) => { osa(`tell application "Terminal" to do script "${q(cmd)}" in window 1`); }, 'terminal');
  results.terminal = { windows: ttys.length, idleMem: idle.memAvg, idleMax: idle.memMax, idleCpu: idle.cpu, ...out };
  console.log('  ', JSON.stringify(results.terminal));
  for (let i = 0; i < ttys.length; i++) await stopClaude(i + 1, ttys[i]);
  await sleep(2000);
  osa('tell application "Terminal" to close every window saving no');
  await sleep(1000);
  osa('tell application "Terminal" to quit');
}

fs.writeFileSync(path.join(work, 'results.json'), JSON.stringify(results, null, 2));
console.log(`\n${JSON.stringify(results, null, 2)}`);
if (!process.env.TERN_KEEP) fs.rmSync(work, { recursive: true, force: true });
