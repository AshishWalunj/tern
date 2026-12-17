// Checks Remote Access through the control socket (TERN_TEST=1), with real clicks: the panel slides in over the
// terminals without changing their size; without Homebrew it says so; it installs Tether and says why when that
// fails; a quick link starts with a setup code that goes once the login is made; a Tether account waits for
// approval and can be cancelled; a command that fails says why; a link that changes shows; Stop asks first; what is
// done in a terminal shows when the panel is open; the mark on the title bar's button; Escape.
// `brew` and `tether` are stand-ins in a folder TERN_TOOLS names, and TETHER_HOME is a folder of the test's own: it
// never runs or reads yours, and nothing can be reached from outside.
// Build first: cargo build --features test-support   Usage: node tests/remote.mjs [binary]
// Uses your clipboard. Screenshots go to $TERN_SHOTS (default /tmp).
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
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-remote-'));
const at = (...p) => path.join(work, ...p);
// A space and a quote in the folder's name, as a path may have.
const tools = at("it's tools");
const home = at('tether');
for (const d of [at('ud'), at('zsh'), at('project'), tools]) fs.mkdirSync(d);
const calls = at('calls.txt');
const called = () => (fs.existsSync(calls) ? fs.readFileSync(calls, 'utf8').trim().split('\n') : []);
// What only a login shell adds to the PATH.
fs.writeFileSync(at('zsh/.zprofile'), 'export PATH="$PATH:/from/my/profile"\n');

// Tether's own server, which says who can sign in.
const about = { host: 'Test-Mac', setupRequired: true, hub: null, passwordSignIn: false };
const server = http.createServer((req, res) => {
  res.writeHead(req.url === '/api/auth/state' ? 200 : 404, { 'Content-Type': 'application/json' });
  res.end(JSON.stringify(about));
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const addr = `127.0.0.1:${server.address().port}`;
const stateFile = path.join(home, 'run/state.json');
const runs = (publicUrl) => {
  fs.mkdirSync(path.join(home, 'run'), { recursive: true });
  fs.writeFileSync(stateFile + '.tmp', JSON.stringify({ pid: process.pid, version: '0.11.0', addr, publicUrl, previewUrl: '', startedAt: 1 }));
  fs.renameSync(stateFile + '.tmp', stateFile);
};

const script = (file, text) => fs.writeFileSync(file, `#!/bin/sh\n${text}`, { mode: 0o755 });
const tetherScript = `
echo "tether $*" >> '${calls}'
echo "$PATH" > '${at('path.txt')}'
H='${home}'
case "$1" in
start)
  if [ -e '${at('start-fails')}' ]; then echo "Starting Tether..." >&2; echo "tether: cloudflared is needed for the public link." >&2; exit 1; fi
  url=https://three-random-words.trycloudflare.com
  mkdir -p "$H/run"
  if [ "$2" = --hosted ]; then
    trap 'echo "tether: cancelled; nothing was changed" >&2; exit 1' TERM
    echo "  Add Test-Mac to your Tether account" >&2
    echo "  Open   https://tether.ahabyte.com/pair?code=WXYZ-2345" >&2
    echo "  Code   WXYZ-2345   (expires in 15 minutes)" >&2
    echo "Waiting for you to approve it... (Ctrl-C to cancel)" >&2
    while [ ! -e '${at('approved')}' ]; do sleep 0.1; done
    echo "Approved. Test-Mac is on someone's Tether account" >&2
    url=https://test-mac.ahabyte.com
  else
    echo ABCD-EFGH > "$H/run/setup-code"
  fi
  echo "Opening a Cloudflare tunnel..." >&2
  sleep 1
  touch "$H/tether.db"
  echo '{"pid":${process.pid},"version":"0.11.0","addr":"${addr}","publicUrl":"'$url'","previewUrl":"","startedAt":1}' > "$H/run/state.json.tmp"
  mv "$H/run/state.json.tmp" "$H/run/state.json"
  echo "$url" ;;
stop) sleep 0.3; rm -f "$H/run/state.json" ;;
esac
`;
script(at('tether.sh'), tetherScript);
const brewScript = `
echo "brew $*" >> '${calls}'
echo "==> Fetching tether"
sleep 1
if [ -e '${at('brew-fails')}' ]; then echo "Error: Couldn't connect to" >&2; echo "the server." >&2; exit 1; fi
cp '${at('tether.sh')}' "$(dirname "$0")/tether"
`;

const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.5 };
fs.writeFileSync(at('ud/state.json'), JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'remote', folder: at('project'), terminals: [{ id: 't1', cwd: at('project') }], activeTerminalId: 't1', openFiles: [], layout }] }));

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
      const c = await new Promise((res, rej) => { const s = net.connect(at('ud/tern.sock'), () => res(s)); s.once('error', rej); });
      let buf = '';
      const w = [];
      c.on('data', (d) => { buf += d; let i; while ((i = buf.indexOf('\n')) >= 0) { const l = buf.slice(0, i); buf = buf.slice(i + 1); w.shift()(JSON.parse(l)); } });
      return { send: (o) => new Promise((r) => { w.push(r); c.write(JSON.stringify(o) + '\n'); }), close: () => c.end() };
    } catch {}
  }
  throw new Error('no control socket');
}

const env = { ...process.env, TERN_USER_DATA: at('ud'), TERN_TEST: '1', TERN_TOOLS: tools, TETHER_HOME: home, SHELL: '/bin/zsh', ZDOTDIR: at('zsh') };
delete env.TETHER_APP_URL;
const child = spawn(bin, [], { env, stdio: 'ignore' });
try {
  const { send, close } = await connect();
  const state = () => send({ cmd: 'state' });
  const waitFor = async (pred, ms = 10000) => {
    const t0 = Date.now();
    let s;
    while (Date.now() - t0 < ms) {
      s = await state();
      if (pred(s.tether, s)) return s;
      await sleep(100);
    }
    return s;
  };
  const shot = async (name) => {
    await sleep(400); // the panel has slid in
    await send({ cmd: 'screenshot', path: path.join(shots, name) });
  };
  const click = async (p) => {
    await sleep(350);
    await send({ cmd: 'mouse', kind: 'click', x: p.x, y: p.y });
  };
  // In the test window, 1400 by 880: the panel is 420 wide, at x 980.
  const TITLE_BUTTON = { x: 1320, y: 20 };
  const CLOSE = { x: 1377, y: 62 };
  const open = async () => (await state()).workspaces[0].remote;
  const FIRST = (s) => s.workspaces[0];

  let s = await waitFor((_, s) => FIRST(s)?.terminals[0]?.screen?.trim());
  const grid = JSON.stringify(FIRST(s).terminals[0].grid);
  check(!FIRST(s).remote && !s.tether.on, 'the panel is closed and remote access off');

  // Without Homebrew.
  await click(TITLE_BUTTON);
  s = await waitFor((t) => t.phase === 'no homebrew');
  check(FIRST(s).remote && s.tether.phase === 'no homebrew', `the button opens the panel, which says Homebrew is needed (${s.tether.phase})`);
  await shot('remote-1-no-homebrew.png');
  check(JSON.stringify(FIRST(await state()).terminals[0].grid) === grid, 'the terminal keeps its size under it');
  await click({ x: 1040, y: 241 });
  s = await state();
  check(s.opened.at(-1)?.url === 'https://brew.sh', `Open brew.sh opens it (${JSON.stringify(s.opened)})`);
  script(path.join(tools, 'brew'), brewScript);
  await click({ x: 1162, y: 241 });
  s = await waitFor((t) => t.phase === 'missing');
  check(s.tether.phase === 'missing', `Check again finds it, and offers to install Tether (${s.tether.phase})`);
  await shot('remote-2-missing.png');

  // Installing: a failure says why, and Try again installs it.
  fs.writeFileSync(at('brew-fails'), '');
  await click({ x: 1040, y: 206 });
  s = await waitFor((t) => t.job && t.line);
  check(s.tether.job === 'Install' && s.tether.line === '==> Fetching tether', `Install Tether runs Homebrew and shows what it says (${s.tether.line})`);
  await shot('remote-3-installing.png');
  s = await waitFor((t) => t.failure);
  check(s.tether.failure === "Couldn't connect to the server.", `a failed install says why (${s.tether.failure})`);
  await shot('remote-4-failed.png');
  fs.rmSync(at('brew-fails'));
  await click({ x: 1040, y: 187 });
  s = await waitFor((t) => t.phase === 'new');
  check(s.tether.phase === 'new' && !s.tether.failure, `Try again installs it, and it asks how to connect (${s.tether.phase})`);
  check(called().join() === 'brew install Nirmitee-tech/tap/tether,brew install Nirmitee-tech/tap/tether', `from its tap (${called()})`);
  await shot('remote-5-new.png');

  // A Tether account: it waits for approval, which can be cancelled.
  await click({ x: 1150, y: 300 });
  await click({ x: 1020, y: 377 });
  s = await waitFor((t) => t.pairing);
  check(s.tether.pairing?.code === 'WXYZ-2345' && s.tether.pairing?.link.endsWith('/pair?code=WXYZ-2345'), `a Tether account shows the link and code to approve this Mac (${JSON.stringify(s.tether.pairing)})`);
  check(called().at(-1) === 'tether start --hosted', `with --hosted (${called().at(-1)})`);
  await shot('remote-6-pairing.png');
  await click({ x: 1170, y: 521 });
  s = await waitFor((t) => !t.job);
  check(!s.tether.job && !s.tether.failure && s.tether.phase === 'new' && !s.tether.on, `Cancel goes back, with no error (${JSON.stringify(s.tether)})`);

  // A quick link: the first phone needs the setup code.
  await click({ x: 1150, y: 190 });
  await click({ x: 1020, y: 377 });
  s = await waitFor((t) => t.job);
  check(/^Start/.test(s.tether.job ?? ''), `Start starts it (${s.tether.job})`);
  await shot('remote-7-starting.png');
  s = await waitFor((t) => t.phase === 'running' && !t.job);
  check(called().at(-1) === 'tether start --self-host', `a quick link with --self-host (${called().at(-1)})`);
  check(fs.readFileSync(at('path.txt'), 'utf8').includes(':/from/my/profile'), "with your login shell's PATH, which Tether keeps for its terminals");
  const link = 'https://tether.ahabyte.com/?host=three-random-words.trycloudflare.com';
  check(s.tether.on && s.tether.link === link && s.tether.name === 'Test-Mac', `it runs, with the link the code holds (${s.tether.link})`);
  check(s.tether.setupCode === 'ABCD-EFGH' && s.tether.account === false, `and the setup code (${s.tether.setupCode})`);
  await shot('remote-8-running-new.png');

  // The login is made on the phone: Tether deletes the code, and the panel follows.
  about.setupRequired = false;
  about.passwordSignIn = true;
  fs.rmSync(path.join(home, 'run/setup-code'));
  s = await waitFor((t) => !t.setupCode);
  check(!s.tether.setupCode, 'the setup code goes once the phone has made a login');
  await shot('remote-9-running.png');

  // Copy and Open, with the link a phone uses.
  await click({ x: 1042, y: 494 });
  check(execFileSync('pbpaste', { encoding: 'utf8' }) === link, 'Copy link copies it');
  await click({ x: 1124, y: 494 });
  check((await state()).opened.at(-1)?.url === link, 'Open opens it');

  // The link drops, and comes back as another.
  runs('');
  s = await waitFor((t) => !t.link);
  check(s.tether.on && !s.tether.link, 'while Tether gets a new link, there is none to scan');
  await shot('remote-10-no-link.png');
  runs('https://four-other-random-words.trycloudflare.com');
  s = await waitFor((t) => /four-other/.test(t.link ?? ''));
  check(/four-other/.test(s.tether.link ?? ''), `the new link shows (${s.tether.link})`);

  // Escape closes the panel, and it keeps running, marked on the button.
  await send({ cmd: 'key', key: 'escape' });
  await sleep(200);
  s = await state();
  check(!FIRST(s).remote && s.tether.on, 'Escape closes the panel, and remote access stays on');
  await shot('remote-11-on-mark.png');

  // Nothing follows Tether while the panel is closed; opening it looks again.
  fs.rmSync(stateFile);
  await sleep(700);
  check((await state()).tether.phase === 'running', 'while the panel is closed, nothing follows Tether');
  await send({ cmd: 'action', name: 'toggle_remote' });
  s = await waitFor((t) => t.phase === 'stopped');
  check(s.tether.phase === 'stopped' && !s.tether.on, `stopped in a terminal, it shows as off once the panel opens (${s.tether.phase})`);
  await shot('remote-12-stopped.png');

  // One set up before starts as it was. A failure says why, and Back goes back.
  fs.writeFileSync(at('start-fails'), '');
  await click({ x: 1028, y: 206 });
  s = await waitFor((t) => t.failure);
  check(called().at(-1) === 'tether start', `one set up before starts as it was (${called().at(-1)})`);
  check(s.tether.failure === 'Cloudflared is needed for the public link.', `a failed start says why (${s.tether.failure})`);
  await shot('remote-13-start-failed.png');
  fs.rmSync(at('start-fails'));
  await click({ x: 1122, y: 187 });
  s = await waitFor((t) => !t.failure);
  check(!s.tether.failure && s.tether.phase === 'stopped', 'Back goes back');

  // Move to a Tether account, approved this time.
  fs.writeFileSync(at('approved'), '');
  about.hub = { machineId: 'm1' };
  await click({ x: 1145, y: 206 });
  s = await waitFor((t) => t.phase === 'running' && !t.job);
  check(s.tether.account === true && s.tether.link === 'https://tether.ahabyte.com/?host=test-mac.ahabyte.com', `approved, it runs at its own address (${s.tether.link})`);
  await shot('remote-14-account.png');
  await send({ cmd: 'settings', op: 'theme', value: 'light' });
  await shot('remote-15-light.png');
  await send({ cmd: 'settings', op: 'theme', value: 'dark' });

  // Stop asks first.
  const STOP = { x: 1191, y: 494 };
  await click(STOP);
  s = await waitFor((_, s) => s.prompt, 3000);
  check(s.prompt?.message === 'Stop remote access?' && !/new one/.test(s.prompt.detail), `Stop asks first, and an address that stays isn't called new (${JSON.stringify(s.prompt)})`);
  await send({ cmd: 'prompt', answer: 'Cancel' });
  await sleep(400);
  s = await state();
  check(s.tether.phase === 'running' && !s.tether.job, 'Cancel leaves it on');
  await click(STOP);
  await waitFor((_, s) => s.prompt, 3000);
  await send({ cmd: 'prompt', answer: 'Stop' });
  s = await waitFor((t) => t.phase === 'stopped' && !t.job);
  check(called().at(-1) === 'tether stop' && s.tether.phase === 'stopped' && !s.tether.on, `Stop stops it (${called().at(-1)}, ${s.tether.phase})`);

  // The panel's own close button, and the title bar's.
  await click(CLOSE);
  check(!(await open()), 'the cross closes the panel');
  await click(TITLE_BUTTON);
  check(await open(), 'the button opens it');
  await click(TITLE_BUTTON);
  check(!(await open()), 'and closes it');

  // From the command palette.
  await send({ cmd: 'palette', op: 'open', value: 'commands' });
  await send({ cmd: 'palette', op: 'query', value: 'phone' });
  await send({ cmd: 'key', key: 'enter' });
  await sleep(400);
  check(await open(), 'the command palette opens it, found by "phone"');
  close();
} catch (e) {
  console.error(e);
  failures.push(String(e));
} finally {
  child.kill();
  server.close();
  // Its shell may still be writing its history.
  if (!process.env.TERN_KEEP) fs.rmSync(work, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
}
console.log(failures.length ? `\n${failures.length} check(s) failed` : '\nAll checks passed');
process.exit(failures.length ? 1 : 0);
