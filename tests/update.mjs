// Checks the updater through the control socket (TERN_TEST=1) against a release made on disk: a check that failed
// is tried again soon, a release that comes out while Tern is open is offered, also after the Mac slept, and the
// card that offers it shows wherever the projects are. The release is offered after the automatic check, "Later"
// hides it, a manual check says when Tern is up to date, a download that doesn't match its checksum is refused and
// leaves the app alone, Retry installs it in place of the app, and Restart, clicked on the card or the Settings
// page, asks about running programs and unsaved files, then quits and opens the new app.
// TERN_UPDATE_URL points the updater at the fake release, TERN_UPDATE_APP at a fake installed app, and
// TERN_UPDATE_EVERY sets the seconds between checks.
// Build first: cargo build --features test-support   Usage: node tests/update.mjs [binary]
// Screenshots go to $TERN_SHOTS (default /tmp).
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const bin = process.argv[2] ?? path.join(root, 'target/debug/tern');
const shots = process.env.TERN_SHOTS ?? os.tmpdir();
fs.mkdirSync(shots, { recursive: true });
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-update-'));
const ud = path.join(work, 'ud');
const apps = path.join(work, 'Apps');
const release = path.join(work, 'release');
const opened = path.join(work, 'opened.txt');
for (const d of [ud, apps, release]) fs.mkdirSync(d);

// A stand-in Tern.app: its program only notes that it was opened.
const makeApp = (dir, version) => {
  const app = path.join(dir, 'Tern.app');
  fs.mkdirSync(path.join(app, 'Contents/MacOS'), { recursive: true });
  fs.writeFileSync(path.join(app, 'Contents/Info.plist'), `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>dev.tern.updatetest</string>
  <key>CFBundleName</key><string>Tern</string>
  <key>CFBundleExecutable</key><string>Tern</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${version}</string>
  <key>CFBundleVersion</key><string>${version}</string>
</dict></plist>
`);
  const exe = path.join(app, 'Contents/MacOS/Tern');
  fs.writeFileSync(exe, `#!/bin/sh\necho "opened ${version}" >> '${opened}'\n`);
  fs.chmodSync(exe, 0o755);
  execFileSync('codesign', ['--force', '--deep', '--sign', '-', app], { stdio: 'ignore' });
  return app;
};
const installed = makeApp(apps, '0.0.1');
const staging = path.join(work, 'staging');
fs.mkdirSync(staging);
makeApp(staging, '9.9.9');
const zip = path.join(release, 'Tern-macos.zip');
execFileSync('ditto', ['-c', '-k', '--keepParent', path.join(staging, 'Tern.app'), zip]);
const goodSha = execFileSync('shasum', ['-a', '256', 'Tern-macos.zip'], { cwd: release, encoding: 'utf8' });
const shaFile = path.join(release, 'Tern-macos.zip.sha256');
const latest = path.join(release, 'latest.json');
const publish = (tag) => fs.writeFileSync(latest, JSON.stringify({
  tag_name: tag, html_url: 'https://example.invalid/releases/tag/' + tag, draft: false, prerelease: false,
  assets: [
    { name: 'Tern-macos.zip', browser_download_url: 'file://' + zip },
    { name: 'Tern-macos.zip.sha256', browser_download_url: 'file://' + shaFile },
  ],
}));
fs.writeFileSync(shaFile, goodSha);
const plistVersion = (app) => execFileSync('plutil', ['-extract', 'CFBundleShortVersionString', 'raw', '-o', '-', path.join(app, 'Contents/Info.plist')], { encoding: 'utf8' }).trim();

const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.5 };
const savedState = JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'update', folder: work, terminals: [{ id: 't1', cwd: work }], activeTerminalId: 't1', openFiles: [], layout }] });

const FLOATING_LATER = { x: 1370, y: 795 }; // the card's close button, at the bottom right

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

// Opens Tern afresh; `more` adds to its environment.
let child;
async function start(more = {}) {
  fs.rmSync(path.join(ud, 'tern.sock'), { force: true });
  fs.writeFileSync(path.join(ud, 'state.json'), savedState);
  const env = { ...process.env, TERN_USER_DATA: ud, TERN_TEST: '1', TERN_UPDATE_URL: 'file://' + latest, TERN_UPDATE_APP: installed, ...more };
  child = spawn(bin, [], { env, stdio: 'ignore' });
  const exited = new Promise((r) => child.once('exit', r));
  const { send, close } = await connect();
  const waitUpdate = async (pred, ms = 10000) => {
    const t0 = Date.now();
    let u;
    while (Date.now() - t0 < ms) {
      u = (await send({ cmd: 'state' })).update;
      if (pred(u)) return u;
      await sleep(100);
    }
    return u;
  };
  return { send, close, exited, waitUpdate };
}

try {
  // Left open (#68), with six seconds between checks rather than an hour. The release server can't be reached at
  // first: that is tried again soon, and then a release that comes out is offered without asking.
  {
    const { send, close, exited, waitUpdate } = await start({ TERN_UPDATE_EVERY: '6' });
    let u = await waitUpdate((u) => u.checked === 'failed');
    check(u.checked === 'failed' && u.status === 'idle', `a failed automatic check shows no card (${JSON.stringify(u)})`);
    publish('v0.0.1');
    u = await waitUpdate((u) => u.checked === 'ok', 4000);
    check(u.checked === 'ok', `and is tried again before the next one is due (${u.checked})`);
    publish('v9.9.9');
    u = await waitUpdate((u) => u.status === 'available');
    check(u.status === 'available' && u.version === '9.9.9', `a release that comes out while Tern is open is offered (${u.status})`);
    close();
    child.kill();
    await exited;
  }

  const { send, close, exited, waitUpdate } = await start();
  const shot = async (name) => {
    await sleep(300);
    await send({ cmd: 'screenshot', path: path.join(shots, name) });
  };

  // Offered once the automatic check finds it, with a dot on the settings button.
  let u = await waitUpdate((u) => u.status === 'available');
  check(u.status === 'available' && u.version === '9.9.9', `the automatic check offers the new release (${JSON.stringify(u)})`);
  check(u.app === installed, `it would replace the installed app (${u.app})`);
  await shot('update-1-available.png');

  // "Later" hides it; a manual check says so when there is nothing newer, then offers it again.
  u = await send({ cmd: 'update', op: 'later' });
  check(u.status === 'idle', `"Later" hides the offer (${u.status})`);
  publish('v0.0.1');
  await send({ cmd: 'update', op: 'check' });
  u = await waitUpdate((u) => u.status === 'uptodate');
  check(u.status === 'uptodate', `a manual check with nothing newer says Tern is up to date (${u.status})`);
  await shot('update-2-up-to-date.png');
  u = await waitUpdate((u) => u.status === 'idle', 8000);
  check(u.status === 'idle', 'and that message goes away by itself');
  publish('v9.9.9');
  await send({ cmd: 'update', op: 'check' });
  u = await waitUpdate((u) => u.status === 'available');
  check(u.status === 'available', `checking again offers it again (${u.status})`);

  // Timers stand still while the Mac sleeps, so waking up looks at the clock: an hour or more since the last
  // check makes one due, a minute doesn't.
  publish('v0.0.1');
  await send({ cmd: 'update', op: 'check' });
  await waitUpdate((u) => u.status === 'uptodate');
  await waitUpdate((u) => u.status === 'idle', 8000);
  publish('v9.9.9');
  await send({ cmd: 'update', op: 'woke', asleep: 60 });
  u = await waitUpdate((u) => u.status === 'available', 2000);
  check(u.status === 'idle', `waking after a minute doesn't check (${u.status})`);
  await send({ cmd: 'update', op: 'woke', asleep: 2 * 60 * 60 });
  u = await waitUpdate((u) => u.status === 'available');
  check(u.status === 'available', `waking after two hours checks, and offers the release (${u.status})`);

  // With no full list on the left to hold it, the card floats at the bottom right: its "Later" is clicked there.
  const clickLater = async (what) => {
    await send({ cmd: 'update', op: 'check' });
    const before = await waitUpdate((u) => u.status === 'available');
    await shot(`update-card-${what.replaceAll(' ', '-')}.png`);
    await send({ cmd: 'mouse', kind: 'click', ...FLOATING_LATER });
    const u = await waitUpdate((u) => u.status === 'idle', 2000);
    check(before.status === 'available' && u.status === 'idle', `the card shows ${what} (${before.status}, after "Later": ${u.status})`);
  };
  await send({ cmd: 'action', name: 'toggle_sidebar' });
  await clickLater('with the sidebar collapsed');
  await send({ cmd: 'settings', op: 'projects', value: 'top' });
  await clickLater('with the projects on top');
  await send({ cmd: 'settings', op: 'projects', value: 'left' });
  await send({ cmd: 'action', name: 'toggle_sidebar' });
  await send({ cmd: 'update', op: 'check' });
  await waitUpdate((u) => u.status === 'available');

  // A download that doesn't match its checksum is refused, and the app is left alone.
  fs.writeFileSync(shaFile, `${'0'.repeat(64)}  Tern-macos.zip\n`);
  await send({ cmd: 'update', op: 'install' });
  u = await waitUpdate((u) => u.status === 'failed');
  check(u.status === 'failed' && /checksum/.test(u.error ?? ''), `a download that doesn't match its checksum is refused (${u.error})`);
  check(plistVersion(installed) === '0.0.1', 'the installed app is left as it was');
  check(!fs.readdirSync(apps).some((f) => f.startsWith('.tern-update')), 'and nothing is left next to it');
  await shot('update-3-failed.png');

  // Retry with a good download: the new app takes the old one's place.
  fs.writeFileSync(shaFile, goodSha);
  await send({ cmd: 'update', op: 'install' });
  u = await waitUpdate((u) => u.status === 'ready');
  check(u.status === 'ready' && u.version === '9.9.9', `Retry installs it (${JSON.stringify(u)})`);
  check(plistVersion(installed) === '9.9.9', `the app in place is the new version (${plistVersion(installed)})`);
  check(fs.readdirSync(apps).join() === 'Tern.app', `the old app and the download are cleaned up (${fs.readdirSync(apps)})`);
  await shot('update-4-ready.png');
  await send({ cmd: 'settings_page', op: 'open' });
  await send({ cmd: 'settings_page', op: 'section', value: 'updates' });
  await shot('update-5-settings.png');
  await send({ cmd: 'settings_page', op: 'close' });

  // Restart, clicked as you click it: the click arrives while its window is busy with it, and the
  // questions Restart asks must still show (#34). Tests see them in the window, not as macOS sheets.
  const state = () => send({ cmd: 'state' });
  const waitState = async (pred, ms = 6000) => {
    const t0 = Date.now();
    let s;
    while (Date.now() - t0 < ms) {
      s = await state();
      if (pred(s)) return s;
      await sleep(100);
    }
    return s;
  };
  const click = (p) => send({ cmd: 'mouse', kind: 'click', x: p.x, y: p.y });
  const CARD_RESTART = { x: 72, y: 805 }; // the card's button, above the settings button
  const PAGE_RESTART = { x: 854, y: 209 }; // Settings > Updates
  const running = () => child.exitCode === null && child.signalCode === null;
  const program = (s) => s.workspaces[0]?.terminals[0]?.process;

  // On the card, with a program running in a terminal: it asks first, and "Later" leaves Tern running.
  await send({ cmd: 'type', text: 'sleep 600\r' });
  let s = await waitState((s) => program(s) === 'sleep', 10000);
  check(program(s) === 'sleep', `a program runs in the terminal (${program(s)}: ${JSON.stringify(s.workspaces[0]?.terminals[0]?.screen?.trim().slice(-80))})`);
  await click(CARD_RESTART);
  s = await waitState((s) => s.prompt);
  check(s.prompt?.message === 'Restart Tern to finish updating?' && /sleep/.test(s.prompt?.detail ?? ''), `Restart on the card asks first while a program runs (${JSON.stringify(s.prompt)})`);
  await send({ cmd: 'prompt', answer: 'Later' });
  await sleep(500);
  s = await state();
  check(!s.prompt && running() && s.update.status === 'ready', `"Later" leaves Tern running (${JSON.stringify(s.prompt)})`);

  // On the Settings page, with a file unsaved too: Restart asks about the program, then about the file.
  const notes = path.join(work, 'notes.md');
  fs.writeFileSync(notes, 'notes\n');
  await send({ cmd: 'open', path: notes });
  await send({ cmd: 'editor_set', text: 'changed, not saved\n' });
  s = await waitState((s) => s.workspaces[0].activeDirty);
  check(s.workspaces[0].activeDirty, 'a file has unsaved changes');
  await send({ cmd: 'settings_page', op: 'open' });
  await send({ cmd: 'settings_page', op: 'section', value: 'updates' });
  await click(PAGE_RESTART);
  s = await waitState((s) => s.prompt);
  check(s.prompt?.message === 'Restart Tern to finish updating?', `Restart on the Settings page asks first (${JSON.stringify(s.prompt)})`);
  await send({ cmd: 'prompt', answer: 'Restart' });
  s = await waitState((s) => s.prompt?.message === 'A file has unsaved changes.');
  check(s.prompt?.message === 'A file has unsaved changes.', `then about the unsaved file (${JSON.stringify(s.prompt)})`);
  await send({ cmd: 'prompt', answer: 'Cancel' });
  await sleep(500);
  check(running() && fs.readFileSync(notes, 'utf8') === 'notes\n', 'Cancel leaves Tern running and the file as it was');

  // With the program ended, Restart asks only about the file; quitting without saving opens the new app.
  await send({ cmd: 'type', text: '\x03' });
  s = await waitState((s) => !program(s));
  check(!program(s), `the program has ended (${program(s)})`);
  await click(PAGE_RESTART);
  s = await waitState((s) => s.prompt);
  check(s.prompt?.message === 'A file has unsaved changes.', `Restart asks about the unsaved file (${JSON.stringify(s.prompt)})`);
  await send({ cmd: 'prompt', answer: 'Quit without saving' });
  const code = await Promise.race([exited.then(() => 'exited'), sleep(8000).then(() => 'still running')]);
  check(code === 'exited', `Restart quits Tern (${code})`);
  for (let i = 0; i < 50 && !fs.existsSync(opened); i++) await sleep(200);
  const log = fs.existsSync(opened) ? fs.readFileSync(opened, 'utf8').trim() : '';
  check(log === 'opened 9.9.9', `and opens the updated app (${JSON.stringify(log)})`);
  close();
} catch (e) {
  console.error(e);
  failures.push(String(e));
} finally {
  child?.kill();
  if (!process.env.TERN_KEEP) fs.rmSync(work, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
}
console.log(failures.length ? `\n${failures.length} check(s) failed` : '\nAll checks passed');
process.exit(failures.length ? 1 : 0);
