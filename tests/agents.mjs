// Checks the dots that show what the AI agent in each terminal is doing, through the control socket (TERN_TEST=1):
// on its tab and on its project, shown or not. The agents are stand-ins (tests/fixtures/agent.mjs) that print what
// Claude Code and Codex were recorded sending (OSC 7501); the parsing itself is unit-tested in terminal/status.rs.
// Build first: cargo build --features test-support   Usage: node tests/agents.mjs [binary]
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
// Short, as a socket's path can only be about 100 characters long.
const work = fs.mkdtempSync('/private/tmp/tern-agents-');
const ud = path.join(work, 'ud');
const zdot = path.join(work, 'zdot');
for (const d of [ud, zdot, path.join(work, 'api'), path.join(work, 'web'), path.join(work, 'docs')]) fs.mkdirSync(d, { recursive: true });
const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.5 };
const terms = [
  { id: 'a1', cwd: path.join(work, 'api'), group: 'ga' },
  { id: 'a2', cwd: path.join(work, 'api'), group: 'ga' },
  { id: 'a3', cwd: path.join(work, 'api'), group: 'ga' },
  { id: 'w1', cwd: path.join(work, 'web'), group: 'gw' },
  { id: 'd1', cwd: path.join(work, 'docs'), group: 'gd' },
  { id: 'd2', cwd: path.join(work, 'docs'), group: 'gd' },
];
const groups = [{ id: 'ga', name: 'api', color: 'blue' }, { id: 'gw', name: 'web', color: 'green' }, { id: 'gd', name: 'docs' }];
const stateFile = path.join(ud, 'state.json');
fs.writeFileSync(stateFile, JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'agents', folder: work, terminals: terms, groups, activeTerminalId: 'w1', openFiles: [], layout }] }));
fs.writeFileSync(path.join(ud, 'settings.json'), JSON.stringify({ checkForUpdates: false }));

// As recorded from Claude Code 2.1.347, and from Codex 0.177.4 for the one named so.
const START = '\x1b]0;✳ Claude Code\x07\x1b]7501;?\x07\x1b[c';
const IDLE = '\x1b]7501;state=idle:app=claude-code\x07';
const WORKING = '\x1b]7501;state=working:app=claude-code\x07';
const CODEX_WORKING = '\x1b]7501;state=working:app=codex\x1b\\';
const WAITING = '\x1b]7501;state=blocked:app=claude-code:kind=permission:msg=YXBwcm92ZSBCYXNoOiB0b3VjaCBtYWRlLnR4dA==\x07';
const DONE = '\x1b]7501;state=done:app=claude-code\x07';
const FAILED = '\x1b]7501;state=error:app=claude-code\x07';
const CLEAR = '\x1b]7501;state=clear\x07\x1b]0;\x07';

const failures = [];
const check = (ok, what) => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`);
  if (!ok) failures.push(what);
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const dial = (p) => new Promise((res, rej) => { const s = net.connect(p, () => res(s)); s.once('error', rej); });
async function until(f, ms = 10000) {
  for (const t0 = Date.now(); ;) {
    try { const v = await f(); if (v) return v; } catch {}
    if (Date.now() - t0 > ms) return null;
    await sleep(50);
  }
}

const child = spawn(bin, [], { env: { ...process.env, TERN_USER_DATA: ud, TERN_TEST: '1', SHELL: '/bin/zsh', ZDOTDIR: zdot }, stdio: 'ignore' });
try {
  const c = await until(() => dial(path.join(ud, 'tern.sock')));
  let buf = '';
  const w = [];
  c.on('data', (d) => { buf += d; let i; while ((i = buf.indexOf('\n')) >= 0) { const l = buf.slice(0, i); buf = buf.slice(i + 1); w.shift()(JSON.parse(l)); } });
  const send = (o) => new Promise((r) => { w.push(r); c.write(JSON.stringify(o) + '\n'); });
  const state = async () => (await send({ cmd: 'state' })).workspaces[0];
  const term = (s, id) => s.terminals.find((t) => t.id === id);
  const status = async (id) => term(await state(), id)?.status;
  const dots = async (name) => (await state()).projects.find((p) => p.name === name)?.dots;
  /** Waits for a value to be `want`, and says what it was. */
  const is = async (get, want, what) => {
    await until(async () => (await get()) === want, 5000);
    const got = await get();
    check(got === want, `${what} (${JSON.stringify(got)})`);
  };
  const shot = (name) => send({ cmd: 'screenshot', path: path.join(shots, name) });
  const PROJECTS = { api: 0, web: 1, docs: 2 };
  const show = async (project, tab = 1) => {
    await send({ cmd: 'project', op: 'select', index: PROJECTS[project] });
    await send({ cmd: 'key', key: String(tab), mods: 'alt-cmd' });
    await sleep(150);
  };
  const type = (text) => send({ cmd: 'type', text });

  /** Starts a stand-in in the shown terminal. */
  let started = 0;
  const agent = async (after = '') => {
    const sock = path.join(work, `s${++started}`);
    const answers = path.join(work, `answers${started}`);
    await type(`node ${path.join(root, 'tests/fixtures/agent.mjs')} ${sock} ${answers}${after}\n`);
    const s = await until(() => dial(sock));
    const pid = Number(await new Promise((r) => s.once('data', r)));
    return {
      pid,
      says: (bytes) => new Promise((r) => { s.once('data', r); s.write(bytes); }),
      quit: () => s.write('quit'),
      answers: () => fs.readFileSync(answers, 'latin1'),
    };
  };

  await until(async () => (await state()).terminals.length === 6);
  await sleep(1000);

  // An agent that is open and at rest shows nothing; the query it starts with is answered first.
  await show('api', 1);
  const a1 = await agent();
  await a1.says(START);
  const answered = await until(() => /\x1b\[\?[\d;]*c/.test(a1.answers()) && a1.answers());
  check(answered?.startsWith('\x1b]7501;?\x1b\\\x1b[?'), `the status query is answered before the one after it (${JSON.stringify(answered)})`);
  await a1.says(IDLE);
  await sleep(400);
  check(await status('a1') === 'Idle' && await dots('api') === '', 'an open agent at rest has no dot');

  // Working, waiting, done and failed, in the terminal being looked at.
  await a1.says(WORKING);
  await is(() => status('a1'), 'Working', 'a prompt: working');
  await a1.says(WAITING);
  await is(() => status('a1'), 'Waiting', 'a permission asked for: waiting');
  await a1.says(WORKING);
  await is(() => status('a1'), 'Working', 'and given: working again');
  await a1.says(DONE);
  await is(() => status('a1'), 'Idle', 'finished while looked at: no dot');

  // Two in a project that isn't shown.
  await show('api', 2);
  const a2 = await agent();
  await show('web');
  await a1.says(WORKING);
  await a2.says(CODEX_WORKING);
  await is(() => dots('api'), '2 Working', 'two working in a hidden project: two dots');
  check(await dots('web') === '' && await dots('docs') === '', 'and none on the other projects');
  await a1.says(DONE);
  await is(() => dots('api'), '1 Working, 1 Done', 'one finishes: one working');
  await a2.says(IDLE);
  await is(() => dots('api'), '1 Done', 'the other is stopped: none working');
  await show('api', 2);
  check(await dots('api') === '1 Done', 'the finished one is news until its own tab is shown');
  await show('api', 1);
  await is(() => dots('api'), '', 'and not after');
  await show('web');
  check(await dots('api') === '', 'nor when it is hidden again');

  // Saying the same again and again, as a spinner does, saves nothing.
  await a1.says(WORKING);
  await is(() => dots('api'), '1 Working', 'working again');
  await sleep(1500);
  const saved = fs.statSync(stateFile).mtimeMs;
  for (let i = 0; i < 40; i++) {
    await a1.says(`\x1b]0;${'⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏'[i % 10]} a title\x07${WORKING}`);
    if (i === 20) await a1.says(WAITING);
    await sleep(50);
  }
  await sleep(1000);
  check(fs.statSync(stateFile).mtimeMs === saved, 'nothing is written to state.json for it');

  // An agent that is killed can't take back what it said.
  await is(() => dots('api'), '1 Working', 'still working');
  process.kill(a1.pid, 'SIGKILL');
  await is(() => dots('api'), '', 'kill -9 in a hidden terminal clears it');

  // With another program right after it, the shell is never back at its prompt. (That program has to print something
  // for Tern to look: nothing is checked on a timer.)
  await show('api', 1);
  const a3 = await agent('; echo next; sleep 10');
  await show('web');
  await a3.says(WAITING);
  await is(() => dots('api'), '1 Waiting', 'waiting in a hidden project');
  // Tern looks at what runs once output pauses, and has to have seen it to tell that something else does.
  await until(async () => term(await state(), 'a1').process === 'node');
  process.kill(a3.pid, 'SIGKILL');
  await is(() => dots('api'), '', 'kill -9 clears it when another program follows');
  check((await until(async () => term(await state(), 'a1').process === 'sleep')) !== null, 'which is running');

  // Quitting, with and without taking it back.
  await a2.says(WORKING);
  await is(() => dots('api'), '1 Working', 'working');
  await a2.says(CLEAR);
  await is(() => dots('api'), '', 'an agent that quits takes it back');
  await a2.says(WORKING);
  await is(() => dots('api'), '1 Working', 'working');
  a2.quit();
  await is(() => dots('api'), '', 'and need not');

  // One that says it is done and ends leaves that to be found; one killed while it works leaves nothing.
  await show('api', 2);
  const a4 = await agent();
  await show('web');
  await a4.says(WORKING);
  await a4.says(DONE);
  await is(() => dots('api'), '1 Done', 'done in a hidden project');
  a4.quit();
  await until(async () => term(await state(), 'a2').process === null);
  await sleep(1000);
  check(term(await state(), 'a2').process === null && await dots('api') === '1 Done', 'and still there once it has ended and the shell is back');
  await show('api', 2);
  await is(() => dots('api'), '', 'until its terminal is shown');
  const a5 = await agent();
  await show('web');
  await a5.says(DONE);
  await a5.says(WORKING);
  await is(() => dots('api'), '1 Working', 'working in a hidden project');
  process.kill(a5.pid, 'SIGKILL');
  await is(() => dots('api'), '', 'kill -9 leaves nothing');

  // Closing the terminal.
  await show('docs', 2);
  const d2 = await agent();
  await d2.says(WORKING);
  await is(() => dots('docs'), '1 Working', 'working in a terminal of docs');
  await until(async () => term(await state(), 'd2').process === 'node');
  await send({ cmd: 'key', key: 'w', mods: 'cmd' });
  await until(async () => (await send({ cmd: 'prompt', answer: 'Close terminal' })).ok);
  await is(() => dots('docs'), '', 'closing the terminal clears it');
  check((await state()).terminals.length === 5, 'the terminal is gone');
  check((await until(() => { try { process.kill(d2.pid, 0); return false; } catch { return true; } })) === true, 'and its program was hung up');

  // A shell that ends by itself closes its tab.
  await send({ cmd: 'project', op: 'new_terminal', index: PROJECTS.docs });
  await until(async () => (await state()).terminals.length === 6);
  await sleep(1000);
  await type('exit\n');
  await is(async () => (await state()).terminals.length, 5, 'a shell that exits closes its tab');

  // Programs that only set a title or print, and a file that holds a report.
  await show('web');
  await type(`printf '\\033]0;◐ Claude Code\\007\\033]2;⠋ codex\\007'; sleep 2\n`);
  await sleep(700);
  check(await status('w1') === 'Idle', 'a title with a spinner is no report');
  fs.writeFileSync(path.join(work, 'web/log.txt'), `some output\n${WORKING}\n`);
  fs.writeFileSync(path.join(work, 'web/done.txt'), `some output\n${DONE}${WAITING}\n`);
  await sleep(1800);
  for (const file of ['log.txt', 'done.txt']) {
    await type(`cat ${file}\n`);
    await sleep(1200);
    check(await status('w1') === 'Idle', `cat ${file}, which holds a report, leaves no dot`);
  }

  // All the states at once, to look at, in both themes and everywhere projects are listed.
  const open = async (project, tab) => {
    await show(project, tab);
    return agent();
  };
  await until(async () => term(await state(), 'a1').process === null, 15000);
  await show('api', 1);
  const all = [await agent(), await open('api', 2), await open('api', 3), await open('web', 1), await open('docs', 1)];
  await show('api', 2);
  for (const [i, said] of [WORKING, WAITING, DONE, WORKING, FAILED].entries()) await all[i].says(said);
  await is(() => dots('api'), '1 Waiting, 1 Working, 1 Done', 'a working, a waiting and a finished one');
  await is(() => dots('docs'), '1 Failed', 'and a failed one');
  for (const theme of ['dark', 'light']) {
    await send({ cmd: 'settings', op: 'theme', value: theme });
    await sleep(300);
    await shot(`agents-${theme}-1-list.png`);
    await send({ cmd: 'action', name: 'toggle_sidebar' });
    await shot(`agents-${theme}-2-collapsed.png`);
    await send({ cmd: 'action', name: 'toggle_sidebar' });
    await send({ cmd: 'settings', op: 'projects', value: 'top' });
    await shot(`agents-${theme}-3-top.png`);
    await send({ cmd: 'settings', op: 'projects', value: 'left' });
  }

  // More than three: counts. And a folded section shows its projects' dots.
  for (let i = 0; i < 2; i++) {
    await send({ cmd: 'project', op: 'new_terminal', index: PROJECTS.api });
    await sleep(1200);
    await (await agent()).says(WORKING);
  }
  await show('web');
  await is(() => dots('api'), '1 Waiting, 3 Working, 1 Done', 'five in one project');
  await shot('agents-4-counts.png');
  await send({ cmd: 'action', name: 'toggle_sidebar' });
  await shot('agents-5-counts-collapsed.png');
  await send({ cmd: 'action', name: 'toggle_sidebar' });
  await send({ cmd: 'project', op: 'new_section', index: PROJECTS.api });
  await send({ cmd: 'key', key: 'enter' });
  await send({ cmd: 'project', op: 'toggle_section', section: 0 });
  await sleep(300);
  await shot('agents-6-folded-section.png');

  await send({ cmd: 'quit' });
  c.end();
} catch (e) {
  console.error(e);
  failures.push(String(e));
} finally {
  child.kill();
  if (!process.env.TERN_KEEP) fs.rmSync(work, { recursive: true, force: true });
}
console.log(failures.length ? `\n${failures.length} failed` : '\nall passed');
process.exit(failures.length ? 1 : 0);
