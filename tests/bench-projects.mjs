// The five-project benchmark: Tern with five projects open at once, the way people use it, and the memory and CPU
// it takes. CircleCI runs it on every pull request that changes the app (.circleci/config.yml) and fails the check
// when a number goes over tests/bench-budget.json. Keeping Tern light is the point of Tern, so this is a rule:
// a change must pass it.
//
// Five throwaway git repositories (120 source files each, a few changed so the Git panel has work), with two
// terminals (tabs) per project: ten shells. The projects are in the list on the left, or with --projects top in the
// bar along the top. It measures, in order:
//   startup     until all ten terminals are up and each shows its branch
//   idle        five projects open, nothing else
//   allOpen     after visiting every project: Files panel, two files and a diff open, the Git panel
//   background  four hidden projects each printing 20 log lines a second, like dev servers
//   burst       300,000 lines printed at once in the shown terminal: CPU time spent, memory after
//   settled     after all of the above has finished
// Memory is the physical footprint (what Activity Monitor shows), the median of one reading a second (the peak and
// every reading go to --json); CPU is the share of one core. Only Tern is counted, not the shells or their programs.
//
// Build first: cargo build --release
// Usage: node tests/bench-projects.mjs [binary] [--projects left|top] [--budget file] [--json out.json] [--junit out.xml]
// The budget is set for CircleCI's Mac (an M4 Pro). On your own Mac, compare your branch with main instead.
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
const budgetFile = opt('--budget', path.join(root, 'tests/bench-budget.json'));
const jsonOut = opt('--json', null);
const junitOut = opt('--junit', null);
const projectsAt = opt('--projects', 'left');
const bin = path.resolve(args[0] ?? path.join(root, 'target/release/tern'));
if (!fs.existsSync(bin)) {
  console.error(`No Tern at ${bin}. Build it first: cargo build --release`);
  process.exit(2);
}

const PROJECTS = [
  { name: 'api', branch: 'main', color: 'blue' },
  { name: 'web', branch: 'develop', color: 'green' },
  { name: 'mobile', branch: 'feature/login', color: 'violet' },
  { name: 'infra', branch: 'main', color: 'orange' },
  { name: 'docs', branch: 'drafts', color: 'cyan' },
];
const FILES_PER_PROJECT = 120;

// What each number means, in the order printed, and its unit.
const METRICS = [
  ['startup.ms', 'Startup: ten terminals up', 'ms'],
  ['idle.memoryMB', 'Idle: memory', 'MB'],
  ['idle.cpu', 'Idle: CPU', '%'],
  ['allOpen.memoryMB', 'Every project open: memory', 'MB'],
  ['allOpen.cpu', 'Every project open: CPU', '%'],
  ['background.cpu', 'Four hidden projects printing: CPU', '%'],
  ['burst.cpuSeconds', '300,000 lines at once: CPU time', 's'],
  ['burst.memoryAfterMB', '300,000 lines at once: memory after', 'MB'],
  ['settled.memoryMB', 'Settled: memory', 'MB'],
  ['settled.cpu', 'Settled: CPU', '%'],
];

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const run = (cmd, a) => execFileSync(cmd, a, { encoding: 'utf8' });
const round = (n, d = 1) => Math.round(n * 10 ** d) / 10 ** d;

// ---------- the five projects ----------

const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-bench-'));
const ud = path.join(work, 'ud');
fs.mkdirSync(ud);
const repos = PROJECTS.map((p) => ({ ...p, dir: path.join(work, p.name) }));
for (const r of repos) {
  for (let f = 0; f < FILES_PER_PROJECT; f++) {
    const dir = path.join(r.dir, 'src', `module${f % 12}`);
    fs.mkdirSync(dir, { recursive: true });
    const body = Array.from({ length: 30 }, (_, i) => `export function ${r.name}Handler${f}_${i}(input: string): string {\n  return input + '${i}';\n}\n`).join('\n');
    fs.writeFileSync(path.join(dir, `file${f}.ts`), body);
  }
  fs.writeFileSync(path.join(r.dir, 'README.md'), `# ${r.name}\n\nA project for the benchmark.\n`);
  fs.writeFileSync(path.join(r.dir, 'package.json'), JSON.stringify({ name: r.name, scripts: { dev: 'node server.js' } }, null, 2));
  const git = (...a) => execFileSync('git', ['-C', r.dir, '-c', 'user.email=bench@example.com', '-c', 'user.name=bench', ...a]);
  git('init', '-q', '-b', r.branch);
  git('add', '.');
  git('commit', '-qm', 'start');
  // Work in progress, so the Git panel has changes to list and diff.
  for (let f = 0; f < 3; f++) fs.appendFileSync(path.join(r.dir, 'src', `module${f % 12}`, `file${f}.ts`), '\n// changed\n');
  fs.writeFileSync(path.join(r.dir, 'src', 'new-file.ts'), 'export const added = true;\n');
}

const terminals = repos.flatMap((r, i) => [
  { id: `p${i}a`, cwd: r.dir, project: r.dir, group: `g${i}` },
  { id: `p${i}b`, cwd: path.join(r.dir, 'src'), project: r.dir, group: `g${i}` },
]);
const groups = repos.map((r, i) => ({ id: `g${i}`, name: r.name, color: r.color }));
const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.5 };
fs.writeFileSync(path.join(ud, 'state.json'), JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{
  id: 'w', name: 'bench', folder: repos[0].dir, terminals, groups, activeTerminalId: 'p0a', openFiles: [], layout,
  bounds: { x: 0, y: 33, width: 1280, height: 800 },
}] }));
fs.writeFileSync(path.join(ud, 'settings.json'), JSON.stringify({ terminalList: { projects: projectsAt }, checkForUpdates: false }));

// ---------- measuring ----------

const t0 = Date.now();
// macOS sets what is in the app's Info.plist (scripts/bundle.sh) when it opens Tern.app; this starts the program itself.
const plist = fs.readFileSync(path.join(root, 'scripts/bundle.sh'), 'utf8').match(/<key>LSEnvironment<\/key><dict>(.*)<\/dict>/)?.[1] ?? '';
const appEnv = Object.fromEntries([...plist.matchAll(/<key>(.*?)<\/key><string>(.*?)<\/string>/g)].map((m) => [m[1], m[2]]));
const child = spawn(bin, [], { env: { ...process.env, ...appEnv, TERN_USER_DATA: ud, TERN_TEST: 'front' }, stdio: 'ignore' });
let exited = null;
child.on('exit', (code, signal) => { exited = signal ?? code; });
const pid = child.pid;

const footprintMB = () => {
  const m = /Footprint:\s*([\d.]+)\s*([KMG])B/.exec(run('footprint', ['-p', String(pid)]));
  return m ? Number(m[1]) * (m[2] === 'G' ? 1024 : m[2] === 'K' ? 1 / 1024 : 1) : 0;
};
const cpuSeconds = () => run('ps', ['-o', 'time=', '-p', String(pid)]).trim().split(':').map(Number).reduce((a, n) => a * 60 + n, 0);
/** Memory sampled each second over `ms`, and the CPU share. The budget is checked against the median: a
 *  reading can spike for a second or two, which would make the check fail at random. */
async function sample(ms) {
  const c0 = cpuSeconds();
  const s0 = Date.now();
  const mem = [];
  while (Date.now() - s0 < ms) {
    mem.push(Math.round(footprintMB()));
    await sleep(1000);
  }
  const cpu = ((cpuSeconds() - c0) / ((Date.now() - s0) / 1000)) * 100;
  const sorted = [...mem].sort((a, b) => a - b);
  return { memoryMB: sorted[Math.floor(sorted.length / 2)], peakMB: sorted[sorted.length - 1], samples: mem, cpu: round(cpu) };
}
const samples = {};

async function connect() {
  for (let i = 0; i < 300 && exited === null; i++) {
    await sleep(100);
    try {
      const c = await new Promise((res, rej) => { const s = net.connect(path.join(ud, 'tern.sock'), () => res(s)); s.once('error', rej); });
      let buf = '';
      const w = [];
      c.on('data', (d) => { buf += d; let i; while ((i = buf.indexOf('\n')) >= 0) { const l = buf.slice(0, i); buf = buf.slice(i + 1); w.shift()?.res(JSON.parse(l)); } });
      // If Tern crashes or stops answering, fail with a reason instead of waiting until CI gives up.
      let closed = null;
      c.on('close', () => {
        closed = new Error(exited === null ? 'the control socket closed' : `Tern quit during the benchmark (${exited})`);
        while (w.length) w.shift().rej(closed);
      });
      return (o) => new Promise((res, rej) => {
        if (closed) return rej(closed);
        const t = setTimeout(() => rej(new Error(`Tern did not answer "${o.cmd}" within 20 s`)), 20000);
        w.push({ res: (v) => { clearTimeout(t); res(v); }, rej: (e) => { clearTimeout(t); rej(e); } });
        c.write(JSON.stringify(o) + '\n');
      });
    } catch {}
  }
  throw new Error(exited === null ? 'Tern never opened its control socket' : `Tern quit at start (${exited})`);
}

async function waitFile(f, ms) {
  const s0 = Date.now();
  while (Date.now() - s0 < ms) {
    if (fs.existsSync(f)) return true;
    await sleep(50);
  }
  return false;
}

const results = {};
let error = null;
try {
  const send = await connect();
  const state = async () => (await send({ cmd: 'state' })).workspaces[0];
  const waitFor = async (pred, ms = 30000) => {
    const s0 = Date.now();
    let s;
    while (Date.now() - s0 < ms) {
      s = await state();
      if (s && pred(s)) return s;
      await sleep(100);
    }
    return null;
  };
  const indexOf = async (id) => (await state()).terminals.findIndex((t) => t.id === id);
  const selectTerminal = async (id) => send({ cmd: 'action', name: `select_terminal:${await indexOf(id)}` });

  // Startup.
  const up = await waitFor((s) => s.terminals.length === terminals.length && s.terminals.every((t) => t.branch));
  if (!up) throw new Error('the ten terminals did not come up within 30 s');
  results['startup.ms'] = Date.now() - t0;

  // Idle.
  await sleep(6000);
  const idle = (samples.idle = await sample(10000));
  results['idle.memoryMB'] = idle.memoryMB;
  results['idle.cpu'] = idle.cpu;

  // Visit every project: its files, two of them open, then its Git panel. Each keeps its own pane.
  for (let i = 0; i < repos.length; i++) {
    await send({ cmd: 'project', op: 'select', index: i });
    await waitFor((s) => s.projects[i]?.active, 5000);
    await send({ cmd: 'action', name: 'toggle_files' });
    if (!(await waitFor((s) => s.panel === 'files' && s.files.length > 0, 5000))) throw new Error(`${repos[i].name}: the Files panel did not open`);
    await send({ cmd: 'open', path: path.join(repos[i].dir, 'README.md') });
    await send({ cmd: 'open', path: path.join(repos[i].dir, 'src', 'module0', 'file0.ts') });
    if (!(await waitFor((s) => s.tabs.length === 2, 5000))) throw new Error(`${repos[i].name}: the two files did not open`);
    await send({ cmd: 'action', name: 'toggle_git' });
    if (!(await waitFor((s) => s.panel === 'git' && s.git.length > 0, 5000))) throw new Error(`${repos[i].name}: the Git panel did not list its changes`);
    await send({ cmd: 'git_open', path: 'src/module0/file0.ts', staged: false });
    if (!(await waitFor((s) => s.tabs.length === 3, 5000))) throw new Error(`${repos[i].name}: the diff did not open`);
  }
  // A measurement of nothing would pass: check each project kept its own pane.
  if ((await state()).panes !== repos.length) throw new Error(`expected ${repos.length} project panes, found ${(await state()).panes}`);
  await send({ cmd: 'project', op: 'select', index: 0 });
  await send({ cmd: 'action', name: 'focus_terminal' });
  await sleep(8000);
  const open = (samples.allOpen = await sample(10000));
  results['allOpen.memoryMB'] = open.memoryMB;
  results['allOpen.cpu'] = open.cpu;

  // Four hidden projects printing, while the first one is shown.
  for (let i = 1; i < repos.length; i++) {
    await selectTerminal(`p${i}b`);
    await send({ cmd: 'type', text: 'for i in $(seq 1 100000); do echo "GET /api/items/$i 200 in 3ms"; sleep 0.05; done\n' });
  }
  await selectTerminal('p0a');
  await sleep(2000);
  results['background.cpu'] = (samples.background = await sample(10000)).cpu;
  for (let i = 1; i < repos.length; i++) {
    await selectTerminal(`p${i}b`);
    await send({ cmd: 'type', text: '\x03' });
  }
  await selectTerminal('p0a');
  await sleep(3000);

  // A burst: the CPU time Tern spends on 300,000 lines, then the memory it keeps afterwards.
  const mark = path.join(work, 'burst-done');
  const c0 = cpuSeconds();
  await send({ cmd: 'type', text: `seq 1 300000; touch ${mark}\n` });
  if (!(await waitFile(mark, 120000))) throw new Error('the 300,000 lines did not finish within 2 minutes');
  await sleep(1500);
  results['burst.cpuSeconds'] = round(cpuSeconds() - c0, 2);
  await sleep(3000);
  results['burst.memoryAfterMB'] = (samples.burst = await sample(3000)).memoryMB;

  // Settled.
  await sleep(8000);
  const settled = (samples.settled = await sample(10000));
  results['settled.memoryMB'] = settled.memoryMB;
  results['settled.cpu'] = settled.cpu;

  await send({ cmd: 'quit' }).catch(() => {});
  await sleep(500);
} catch (e) {
  error = exited === null ? e.message : `Tern quit during the benchmark (${exited})`;
} finally {
  child.kill();
  if (!process.env.TERN_KEEP) fs.rmSync(work, { recursive: true, force: true });
}

// ---------- report ----------

const budget = fs.existsSync(budgetFile) ? JSON.parse(fs.readFileSync(budgetFile, 'utf8')) : {};
const rows = METRICS.map(([key, label, unit]) => {
  const value = results[key];
  const limit = budget[key];
  const over = value === undefined || (typeof limit === 'number' && value > limit);
  return { key, label, unit, value, limit, over };
});
const machine = `${os.cpus()[0]?.model ?? os.arch()}, ${Math.round(os.totalmem() / 2 ** 30)} GB, macOS ${run('sw_vers', ['-productVersion']).trim()}`;

console.log(`\nFive projects, ten terminals: ${path.relative(process.cwd(), bin) || bin}\n${machine}\n`);
console.log(`${''.padEnd(38)}${'value'.padStart(10)}${'budget'.padStart(10)}`);
for (const r of rows) {
  const v = r.value === undefined ? '—' : `${r.value} ${r.unit}`;
  const b = typeof r.limit === 'number' ? `${r.limit} ${r.unit}` : '—';
  console.log(`${r.label.padEnd(38)}${v.padStart(10)}${b.padStart(10)}  ${r.value === undefined ? 'not measured' : r.over ? 'OVER BUDGET' : 'ok'}`);
}
if (error) console.log(`\nThe benchmark stopped early: ${error}`);
const failed = rows.filter((r) => r.over);
if (failed.length && !error) {
  console.log(`\n${failed.length} over budget. Find what made it heavier (tests/measure.mjs and BREAKDOWN=1 help), or, if the`);
  console.log('cost is worth it, raise the number in tests/bench-budget.json in the same pull request and say why.');
}

if (jsonOut) {
  fs.mkdirSync(path.dirname(path.resolve(jsonOut)), { recursive: true });
  fs.writeFileSync(jsonOut, JSON.stringify({ binary: bin, machine, date: new Date().toISOString(), error, results, budget, samples }, null, 2) + '\n');
}
if (junitOut) {
  // CircleCI shows each number as a test, so a failure says which one went over without reading the log. Names stay
  // the same from run to run, so CircleCI can follow each one over time; the number goes in the output.
  const esc = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
  const cases = rows.map((r) => {
    const measured = `${r.value ?? '—'} ${r.unit}${typeof r.limit === 'number' ? `, budget ${r.limit} ${r.unit}` : ''}`;
    const why = r.value === undefined ? `not measured: ${error ?? 'unknown'}` : `${r.value} ${r.unit} is over the budget of ${r.limit} ${r.unit}`;
    const failure = r.over ? `<failure message="${esc(why)}"/>` : '';
    return `    <testcase classname="five-projects" name="${esc(r.label)}">${failure}<system-out>${esc(measured)}</system-out></testcase>`;
  });
  fs.mkdirSync(path.dirname(path.resolve(junitOut)), { recursive: true });
  fs.writeFileSync(junitOut, `<?xml version="1.0" encoding="UTF-8"?>\n<testsuites>\n  <testsuite name="five-projects" tests="${rows.length}" failures="${failed.length}">\n${cases.join('\n')}\n  </testsuite>\n</testsuites>\n`);
}
process.exit(error ? 2 : failed.length ? 1 : 0);
