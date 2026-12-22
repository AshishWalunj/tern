// Checks reading aloud and dictation (src/voice.rs, issue #99) through the control socket (TERN_TEST=1). Under tests
// reading aloud says nothing and reports what it would say; dictation takes its words from the test, as if heard
// (the microphone and Apple's recognizer are tried by hand). Both have to work whatever runs in the terminal.
// Build first: cargo build --features test-support   Usage: node tests/voice.mjs [binary]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';

const bin = process.argv[2] ?? path.resolve('target/debug/tern');
const work = fs.mkdtempSync(path.join(os.tmpdir(), 'tern-voice-'));
const ud = path.join(work, 'data');
const proj = path.join(work, 'proj');
for (const d of [ud, proj]) fs.mkdirSync(d, { recursive: true });
fs.writeFileSync(
  path.join(proj, 'PLAN.md'),
  '# Plan\n\nWritten by the agent, **reviewed** by a person.\n\n- [ ] Store the token in a cookie\n- [x] Add a test\n\n```bash\nnpm test\n```\n',
);
const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.5 };
fs.writeFileSync(
  path.join(ud, 'state.json'),
  JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'voice', folder: proj, terminals: [{ id: 't1', cwd: proj, group: 'g1' }], groups: [{ id: 'g1', name: 'voice', color: 'blue' }], activeTerminalId: 't1', openFiles: [], layout }] }),
);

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
      const c = await new Promise((res, rej) => {
        const s = net.connect(path.join(ud, 'tern.sock'), () => res(s));
        s.once('error', rej);
      });
      let buf = '';
      const w = [];
      c.on('data', (d) => {
        buf += d;
        let i;
        while ((i = buf.indexOf('\n')) >= 0) {
          const l = buf.slice(0, i);
          buf = buf.slice(i + 1);
          w.shift()(JSON.parse(l));
        }
      });
      return { send: (o) => new Promise((r) => { w.push(r); c.write(JSON.stringify(o) + '\n'); }), close: () => c.end() };
    } catch {}
  }
  throw new Error('no control socket');
}

const child = spawn(bin, [], { env: { ...process.env, TERN_USER_DATA: ud, TERN_TEST: '1' }, stdio: 'ignore' });
try {
  const { send, close } = await connect();
  const state = async () => (await send({ cmd: 'state' })).workspaces[0];
  const screen = async () => ((await state()).terminals ?? []).find((t) => t.active)?.screen ?? '';
  const waitFor = async (test, ms = 8000) => {
    for (const end = Date.now() + ms; Date.now() < end; await sleep(100)) if (await test()) return true;
    return false;
  };
  await waitFor(async () => (await screen()).includes('%') || (await screen()).includes('$'));

  // Before anything was run there is nothing to read, and it says so.
  let r = await send({ cmd: 'voice', op: 'read_last' });
  let s = await state();
  check(r.read?.length === 0 && /Nothing to read/.test(s.notice?.text ?? ''), 'with nothing run yet, reading the last response says there is nothing to read');

  // A command's output, without the command line, the next prompt or Markdown's marks.
  await send({ cmd: 'type', text: "printf 'hello from tern\\n## Next step\\n**bold** words\\n'\n" });
  await waitFor(async () => (await screen()).includes('bold words'));
  await sleep(300);
  r = await send({ cmd: 'voice', op: 'read_last' });
  check(JSON.stringify(r.read) === JSON.stringify(['hello from tern', 'Next step', 'bold words']), `reads a command's output, cleaned, and nothing else (${JSON.stringify(r.read)})`);

  // A program that draws an input box and a status line below its answer, the way CLI models do: only the
  // answer is read. The box and status were on screen when Enter was pressed, so they are left out.
  const box = "printf '╭────────╮\\n│ > ask  │\\n╰────────╯\\n  ⏵⏵ auto mode\\n'";
  await send({ cmd: 'type', text: `clear; ${box}\n` });
  await waitFor(async () => (await screen()).includes('auto mode'));
  await sleep(500); // the prompt is back: Enter is pressed at a prompt
  await send({ cmd: 'type', text: `printf '⏺ The answer is **42**.\\n'; ${box}\n` });
  await waitFor(async () => (await screen()).includes('42'));
  await sleep(300);
  r = await send({ cmd: 'voice', op: 'read_last' });
  check(JSON.stringify(r.read) === JSON.stringify(['The answer is 42.']), `an agent-style answer is read without its input box and status line (${JSON.stringify(r.read)})`);

  // Dictation into the terminal types the words at the prompt and doesn't press Enter.
  await send({ cmd: 'voice', op: 'dictate', text: 'echo dictated words' });
  await sleep(500);
  let sc = await screen();
  check(sc.includes('echo dictated words') && !/^dictated words$/m.test(sc), 'dictation types into the terminal without running it');
  await send({ cmd: 'type', text: '\u0015' }); // Ctrl+U clears the line again

  // A file: read from the cursor, each line selected as it is read; code blocks summed up.
  await send({ cmd: 'open', path: path.join(proj, 'PLAN.md') });
  await waitFor(async () => (await state()).activeText?.includes('# Plan'));
  await sleep(300);
  r = await send({ cmd: 'voice', op: 'read' });
  const expected = ['Plan', 'Written by the agent, reviewed by a person.', 'To do: Store the token in a cookie', 'Done: Add a test', 'Code block, 1 line.'];
  check(JSON.stringify(r.read) === JSON.stringify(expected), `reads the open file as words (${JSON.stringify(r.read)})`);
  s = await state();
  check(JSON.stringify(s.activeCursor) === JSON.stringify([8, 8]), `the line being read is selected in the editor, here the last one (${JSON.stringify(s.activeCursor)})`);

  // Dictation into the editor types at the cursor, as an edit.
  await send({ cmd: 'voice', op: 'dictate', text: 'Check the cookie.' });
  s = await state();
  check(s.activeText?.includes('Check the cookie.') && s.activeDirty === true, 'dictation types into the editor as an edit');

  // And into the palette's search box.
  await send({ cmd: 'palette', op: 'open' });
  await waitFor(async () => (await state()).palette);
  await sleep(500);
  await send({ cmd: 'voice', op: 'dictate', text: 'read aloud' });
  s = await state();
  check(s.palette?.query === 'read aloud' && s.palette.items?.some((i) => /Read aloud/.test(JSON.stringify(i))), `dictation types into the palette, which finds the command (${s.palette?.query})`);
  await send({ cmd: 'palette', op: 'close' });

  await send({ cmd: 'quit' });
  close();
} catch (e) {
  console.error(e);
  failures.push(String(e));
} finally {
  child.kill();
  await sleep(300);
}

console.log(failures.length ? `\n${failures.length} failed` : '\nAll checks passed');
process.exit(failures.length ? 1 : 0);
