// Checks projects through the control socket (TERN_TEST=1): projects in the list on the left, the selected
// project's terminals as tabs on top, ⌘T adding a tab to the project, ⌥⌘1…⌥⌘9 and ⇧⌘[ / ⇧⌘] moving through the
// project's tabs, a new project (what ⌘N adds after its folder picker), closing a tab, moving the projects to a
// bar on top (saved, with an older layout setting dropped from the file), and ⇧⌘N opening a new window. Also that the file browser and Git panel stay on the
// project a terminal was opened in while its shell moves around with cd, and so does the branch its row shows;
// that each project keeps its own open files, side panel and Git panel, saved with it; that the shown
// project's colour is the window's accent while every project's row keeps its own colour; that a file from
// Finder dropped on the tab bar opens in the editor; a new untitled text file, saved where you choose; and a VS Code /
// Cursor .code-workspace imported as a section of projects.
// Build first: cargo build --features test-support   Usage: node tests/projects.mjs [binary]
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
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-projects-'));
const app = path.join(work, 'demo-app');
const blog = path.join(work, 'blog');
const ud = path.join(work, 'ud');
for (const d of [path.join(app, 'src'), blog, ud]) fs.mkdirSync(d, { recursive: true });
// Two repositories on different branches, each with an empty first commit so it has one.
for (const [repo, branch] of [[app, 'main'], [blog, 'drafts']]) {
  fs.writeFileSync(path.join(repo, 'README.md'), '# demo\n');
  execFileSync('git', ['-C', repo, 'init', '-q', '-b', branch]);
  execFileSync('git', ['-C', repo, '-c', 'user.name=t', '-c', 'user.email=t@example.com', 'commit', '-q', '--allow-empty', '-m', 'start']);
}
fs.writeFileSync(path.join(blog, 'post.md'), '# post\n'); // so the Git panel tells the two repositories apart
const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.5 };
// A terminal in no group comes first: the terminals in no group are a project too.
const terms = [
  { id: 'h1', cwd: work },
  { id: 'a1', cwd: app, title: 'server', group: 'g1' },
  { id: 'a2', cwd: path.join(app, 'src'), group: 'g1' },
];
const groups = [{ id: 'g1', name: 'demo-app', color: 'blue' }];
fs.writeFileSync(path.join(ud, 'state.json'), JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'projects', folder: app, terminals: terms, groups, activeTerminalId: 'a2', openFiles: [], layout }] }));
const settingsFile = path.join(ud, 'settings.json');
// As an older Tern wrote it: "layout" chose between a list of terminals and tabs, which are all there is now.
fs.writeFileSync(settingsFile, JSON.stringify({ terminalList: { layout: 'list' } }));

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

const child = spawn(bin, [], { env: { ...process.env, TERN_USER_DATA: ud, TERN_TEST: '1' }, stdio: 'ignore' });
try {
  const { send, close } = await connect();
  const state = async () => (await send({ cmd: 'state' })).workspaces[0];
  const waitFor = async (pred, ms = 8000) => {
    const t0 = Date.now();
    let s;
    while (Date.now() - t0 < ms) {
      s = await state();
      if (pred(s)) return s;
      await sleep(100);
    }
    return s;
  };
  const active = (s) => s.terminals.find((t) => t.active);
  const projects = (s) => s.projects.map((p) => `${p.name}:${p.count}${p.active ? '*' : ''}`).join(' ');
  const shot = async (name) => {
    await sleep(400);
    await send({ cmd: 'screenshot', path: path.join(shots, name) });
  };
  const key = (k, mods) => send({ cmd: 'key', key: k, mods });

  let s = await waitFor((s) => s.terminals.length === 3 && s.terminals.every((t) => t.branch || t.id === 'h1'));
  const workName = path.basename(work);
  check(projects(s) === `${workName}:1 demo-app:2*`, `the list shows projects, the active one marked (${projects(s)})`);
  check(JSON.stringify(s.tabBar) === '["server","src"]', `the active project's terminals are tabs on top, named after their folders (${JSON.stringify(s.tabBar)})`);
  await send({ cmd: 'action', name: 'focus_terminal' });

  // The shown project's colour is the window's accent (the cursor, the active marker, the Files and Git
  // buttons); a project with no colour has the theme's own. A pointer move draws the window first.
  const dark = (await send({ cmd: 'state' })).settings.dark;
  const hues = dark ? { accent: '#e9a84c', blue: '#7fb0e6', green: '#8cc67a' } : { accent: '#b06d10', blue: '#2d6bb0', green: '#3a8735' };
  const accent = async () => {
    await send({ cmd: 'mouse', kind: 'move', x: 900, y: 500 });
    return (await state()).accent;
  };
  check(await accent() === hues.blue, `a blue project makes the accent blue (${await accent()})`);
  await shot('projects-0-blue-accent.png');
  await send({ cmd: 'project', op: 'select', index: 0 });
  check(await accent() === hues.accent, `a project with no colour keeps the theme's accent (${await accent()})`);
  await send({ cmd: 'project', op: 'select', index: 1 });
  check(await accent() === hues.blue, 'and back to blue');
  await send({ cmd: 'action', name: 'focus_terminal' });

  // ⌘T: a new tab in the same project, in the same folder as the active terminal.
  await key('t', 'cmd');
  s = await waitFor((s) => s.tabBar.length === 3 && active(s).id !== 'a2');
  const added = active(s);
  check(s.tabBar.length === 3 && added.group === 'g1', `⌘T adds a tab to the project (${JSON.stringify(s.tabBar)})`);
  s = await waitFor((s) => active(s).cwd === path.join(app, 'src'));
  check(active(s).cwd === path.join(app, 'src'), `the new tab opens in the active terminal's folder (${active(s).cwd})`);
  check(projects(s) === `${workName}:1 demo-app:3*`, `the project's count follows (${projects(s)})`);
  await shot('projects-1-tabs.png');

  // ⌥⌘1 is the project's first tab, not the list's first terminal; ⇧⌘[ / ⇧⌘] stay in the project.
  await key('1', 'cmd-alt');
  s = await state();
  check(active(s).id === 'a1', `⌥⌘1 shows the project's first tab (${active(s).id})`);
  await key('[', 'cmd-shift');
  s = await state();
  check(active(s).id === added.id, `⇧⌘[ wraps to the project's last tab, not to another project (${active(s).id})`);
  await key(']', 'cmd-shift');
  s = await state();
  check(active(s).id === 'a1', `⇧⌘] wraps back to the first tab (${active(s).id})`);
  await key('2', 'cmd-alt');
  s = await state();
  check(active(s).id === 'a2', `⌥⌘2 shows its second tab (${active(s).id})`);
  // ⌘1…⌘9 are the projects in the list, each at the tab it showed last.
  await key('1', 'cmd');
  s = await state();
  check(active(s).id === 'h1', `⌘1 shows the first project in the list (${active(s).id})`);
  await key('2', 'cmd');
  s = await state();
  check(active(s).id === 'a2', `⌘2 shows the second, at the tab it showed last (${active(s).id})`);

  // A new project (what ⌘N adds once a folder is picked) goes to the end of the list and is shown.
  await send({ cmd: 'project', op: 'new', path: blog });
  s = await waitFor((s) => s.projects.length === 3 && active(s)?.cwd === blog);
  check(projects(s) === `${workName}:1 demo-app:3 blog:1*`, `a new project is added and shown (${projects(s)})`);
  check(JSON.stringify(s.tabBar) === '["blog"]', `with one tab in its folder (${JSON.stringify(s.tabBar)}, ${active(s).cwd})`);
  await shot('projects-2-new-project.png');

  // Going back to a project shows the tab last shown in it.
  await send({ cmd: 'project', op: 'select', index: 1 });
  s = await state();
  check(active(s).id === 'a2', `a project shows its last shown tab (${active(s).id})`);

  // Closing a tab shows another tab of the same project.
  await send({ cmd: 'action', name: 'close_terminal' });
  s = await waitFor((s) => s.terminals.length === 4 && s.tabBar.length === 2);
  check(active(s)?.group === 'g1' && s.tabBar.length === 2, `closing a tab stays in the project (${JSON.stringify(s.tabBar)}, active ${active(s)?.id})`);

  // The terminals in no group are a project too, with the same menu (a right-click on its row).
  await send({ cmd: 'mouse', x: 120, y: 64, button: 'right' });
  await shot('projects-2b-menu.png');
  await key('escape');

  // Copy path, in a project's menu, puts the project's folder on the clipboard: for a git project its
  // repository's top folder, even when the tab it shows is in a subfolder.
  const pasted = () => execFileSync('pbpaste', { encoding: 'utf8' });
  execFileSync('pbcopy', { input: '' });
  await send({ cmd: 'project', op: 'copy_path', index: 0 });
  check(pasted() === work, `Copy path on a project copies its folder (${pasted()})`);
  await send({ cmd: 'project', op: 'copy_path', index: 1 });
  check(pasted() === app, `Copy path on a git project copies the repository's folder (${pasted()})`);
  await send({ cmd: 'project', op: 'new_terminal', index: 0 });
  s = await waitFor((s) => s.projects[0].count === 2);
  check(projects(s).startsWith(`${workName}:2*`) && active(s).group === null, `"New terminal" on that project adds one to it (${projects(s)})`);
  await send({ cmd: 'project', op: 'color', index: 0, value: 'green' });
  s = await state();
  const adopted = s.groups.find((g) => g.name === workName);
  check(adopted?.color === 'green' && s.terminals.filter((t) => t.group === adopted.id).length === 2, `colouring it makes its terminals a group (${JSON.stringify(adopted)})`);
  check(projects(s).startsWith(`${workName}:2*`) && s.projects.length === 3, `and it stays the same project in the list (${projects(s)})`);
  check(await accent() === hues.green, `colouring the shown project changes the accent at once (${await accent()})`);
  // The accent is the shown project's colour, but each project's row keeps its own (what runs in it is drawn
  // in it): demo-app's stays blue while the green project is shown.
  s = await state();
  const hue = (name) => s.projects.find((p) => p.name === name)?.hue;
  check(hue('demo-app') === hues.blue && hue(workName) === hues.green, `each project's row keeps its own colour (demo-app ${hue('demo-app')}, shown ${hue(workName)})`);
  await send({ cmd: 'project', op: 'rename', index: 0 });
  s = await waitFor((s) => s.renaming === 'group', 2000);
  check(s.renaming === 'group', 'Rename project… edits its name in the list');
  await key('enter');
  await send({ cmd: 'project', op: 'select', index: 1 });

  // The file browser and Git panel stay on the project while its shell moves around with cd: into another
  // repository, or out of any. A tab opened from there is still in the project.
  await send({ cmd: 'action', name: 'toggle_git' });
  s = await waitFor((s) => s.panel === 'git' && s.git.includes('README.md'));
  check(JSON.stringify(s.git) === '["README.md"]' && active(s).project === app, `the Git panel shows the project's changes (${JSON.stringify(s.git)}, ${active(s).project})`);
  await send({ cmd: 'type', text: `cd ${blog}\n` });
  s = await waitFor((s) => active(s).cwd === blog);
  await sleep(1500); // the panels refresh once the command has finished
  s = await state();
  check(active(s).cwd === blog && active(s).project === app, `cd into another repository moves the shell, not the project (${active(s).cwd}, ${active(s).project})`);
  check(active(s).branch === 'main', `the project's row keeps the project's branch, not the folder's (${active(s).branch})`);
  check(JSON.stringify(s.git) === '["README.md"]', `the Git panel stays on the project (${JSON.stringify(s.git)})`);
  await shot('projects-2c-cd-git.png');
  await send({ cmd: 'action', name: 'toggle_files' });
  s = await waitFor((s) => s.panel === 'files' && s.files.includes('src'));
  check(s.files.join() === 'src,README.md', `so does the file browser (${s.files})`);
  await send({ cmd: 'type', text: 'cd ..\n' });
  s = await waitFor((s) => active(s).cwd === work);
  await sleep(1500);
  s = await state();
  check(active(s).cwd === work && active(s).project === app && s.files.join() === 'src,README.md', `cd .. out of any repository leaves them too (${active(s).cwd}, ${s.files})`);
  await send({ cmd: 'action', name: 'new_terminal' });
  s = await waitFor((s) => active(s).cwd === work && s.tabBar.length === 3);
  check(active(s).project === app && s.files.join() === 'src,README.md', `a tab opened there starts in that folder but stays in the project (${active(s).cwd}, ${active(s).project})`);
  await shot('projects-2d-cd-files.png');

  // Each project keeps its own open files, side panel and Git panel: switching projects swaps them, so
  // nothing of one project shows up in another.
  await send({ cmd: 'open', path: path.join(app, 'README.md') });
  s = await waitFor((s) => s.tabs.includes('README.md'));
  check(JSON.stringify(s.tabs) === '["README.md"]' && s.panel === 'files', `demo-app has a file open and the file browser (${JSON.stringify(s.tabs)}, ${s.panel})`);
  await send({ cmd: 'project', op: 'select', index: 2 });
  s = await waitFor((s) => active(s)?.cwd === blog);
  check(s.tabs.length === 0 && s.panel === null, `blog shows neither demo-app's files nor its panel (${JSON.stringify(s.tabs)}, ${s.panel})`);
  await send({ cmd: 'open', path: path.join(blog, 'post.md') });
  await send({ cmd: 'action', name: 'toggle_git' });
  await send({ cmd: 'git', op: 'message', value: 'a new post' });
  s = await waitFor((s) => s.tabs.includes('post.md') && s.git.includes('post.md'));
  check(JSON.stringify(s.tabs) === '["post.md"]' && s.panel === 'git' && s.git.includes('post.md'), `blog has its own files and Git panel (${JSON.stringify(s.tabs)}, ${s.panel}, ${JSON.stringify(s.git)})`);
  await shot('projects-2e-own-files.png');
  await send({ cmd: 'project', op: 'select', index: 1 });
  s = await waitFor((s) => s.tabs.includes('README.md') && s.files.length > 0);
  check(JSON.stringify(s.tabs) === '["README.md"]' && s.panel === 'files' && s.files.join() === 'src,README.md', `back in demo-app, its files and file browser are as it left them (${JSON.stringify(s.tabs)}, ${s.panel}, ${s.files})`);
  check(s.gitInfo.message === '' && JSON.stringify(s.git) === '["README.md"]', `blog's commit message stays in blog (${JSON.stringify(s.gitInfo.message)}, ${JSON.stringify(s.git)})`);
  await send({ cmd: 'project', op: 'select', index: 2 });
  s = await waitFor((s) => s.tabs.includes('post.md'));
  check(s.panel === 'git' && s.gitInfo.message === 'a new post', `and blog's panel and message are still there (${s.panel}, ${JSON.stringify(s.gitInfo.message)})`);
  await sleep(800); // saved a moment after a change
  const saved = JSON.parse(fs.readFileSync(path.join(ud, 'state.json'), 'utf8')).workspaces[0];
  const blogId = s.groups.find((g) => g.name === 'blog')?.id;
  const readme = path.join(app, 'README.md');
  check(JSON.stringify(saved.projects?.g1) === JSON.stringify({ openFiles: [readme], activeFile: readme, panel: 'files' }) && saved.projects?.[blogId]?.panel === 'git',
    `each project's files and panel are saved with it (${JSON.stringify(saved.projects)})`);

  // Closing a project's last terminal keeps it, with its files. Closing the project closes them, except one with
  // unsaved changes: it moves to the project shown next.
  await send({ cmd: 'editor_set', text: '# post\n\nnot saved yet\n' });
  await send({ cmd: 'action', name: 'close_terminal' });
  s = await waitFor((s) => s.projects.find((p) => p.name === 'blog')?.count === 0);
  check(projects(s).endsWith('blog:0*') && JSON.stringify(s.tabs) === '["post.md"]' && s.activeDirty, `with its last terminal closed a project stays, with its files (${projects(s)}, ${JSON.stringify(s.tabs)})`);
  await send({ cmd: 'project', op: 'close', index: s.projects.findIndex((p) => p.name === 'blog') });
  s = await waitFor((s) => s.projects.length === 2 && s.tabs.includes('post.md'));
  check(JSON.stringify(s.tabs) === '["README.md","post.md"]' && s.panes === 2, `the unsaved file moves to the project shown (${projects(s)}, ${JSON.stringify(s.tabs)}, ${s.panes} panes)`);

  // A file from Finder dropped on the tab bar opens in the editor; dropped on the terminal it would be typed.
  const dropped = path.join(work, 'from finder.txt');
  fs.writeFileSync(dropped, 'dropped text\n');
  await send({ cmd: 'mouse', kind: 'file_drop', x: 900, y: 59, paths: [dropped] });
  s = await waitFor((s) => s.tabs.includes('from finder.txt'), 4000);
  check(s.tabs.includes('from finder.txt') && s.activeText === 'dropped text\n', `a file dropped on the tab bar opens in the editor (${JSON.stringify(s.tabs)})`);
  check(!active(s).screen.includes('from finder'), 'and nothing is typed in the terminal');

  // A new text file (the title bar's Text button, ⌥⌘N): untitled, to paste into; it is not saved with the
  // project until it is saved somewhere, and then it is that file.
  await send({ cmd: 'action', name: 'new_text_file' });
  s = await waitFor((s) => s.tabs.includes('Untitled-1'));
  check(s.tabs.includes('Untitled-1') && s.activeText === '' && !s.activeDirty, `a new text file is untitled and empty (${JSON.stringify(s.tabs)})`);
  await send({ cmd: 'editor_set', text: 'pasted from somewhere\n' });
  s = await state();
  check(s.activeDirty, 'text pasted into it is unsaved');
  await shot('projects-2f-untitled.png');
  await sleep(800);
  const savedWs = JSON.parse(fs.readFileSync(path.join(ud, 'state.json'), 'utf8')).workspaces[0];
  check(!JSON.stringify(savedWs).includes('Untitled'), 'an untitled file is not saved in state.json');
  const keep = path.join(work, 'kept.md');
  const r2 = await send({ cmd: 'editor_save_as', path: keep });
  s = await waitFor((s) => s.tabs.includes('kept.md'));
  check(r2.ok && fs.readFileSync(keep, 'utf8') === 'pasted from somewhere\n', 'saving it writes the text where you chose');
  check(s.tabs.includes('kept.md') && !s.tabs.includes('Untitled-1') && !s.activeDirty, `and the tab is that file now (${JSON.stringify(s.tabs)})`);

  // Saving one over a file that another tab has unsaved changes to asks first: that tab goes, and its changes with it.
  const inTab = async (text) => {
    await send({ cmd: 'action', name: 'new_text_file' });
    await waitFor((s) => s.tabs.includes('Untitled-1') && s.activeText === '');
    await send({ cmd: 'editor_set', text });
  };
  const count = (s, name) => s.tabs.filter((t) => t === name).length;
  const onDisk = () => fs.readFileSync(keep, 'utf8');
  await send({ cmd: 'editor_set', text: 'changed, not saved\n' });
  await inTab('from another tab\n');
  let r3 = await send({ cmd: 'editor_save_as', path: keep });
  let asked = (await send({ cmd: 'state' })).prompt;
  check(!r3.ok && asked?.message === 'kept.md has unsaved changes in another tab.', `saving over a file with unsaved changes in another tab asks first (${JSON.stringify(asked)})`);
  check(onDisk() === 'pasted from somewhere\n', 'and writes nothing yet');
  if (asked) await send({ cmd: 'prompt', answer: 'Cancel' });
  await sleep(200);
  s = await state();
  check(s.tabs.includes('kept.md') && s.activeText === 'from another tab\n' && s.activeDirty && onDisk() === 'pasted from somewhere\n', `Cancel keeps both tabs and the file (${JSON.stringify(s.tabs)})`);
  const other = path.join(work, 'second.md');
  await send({ cmd: 'editor_save_as', path: other });
  await send({ cmd: 'open', path: keep });
  s = await waitFor((s) => s.activeText === 'changed, not saved\n', 3000);
  check(s.activeText === 'changed, not saved\n' && s.activeDirty, `the changes are still in their tab (${JSON.stringify(s.activeText)})`);
  await inTab('the one to keep\n');
  await send({ cmd: 'editor_save_as', path: keep });
  if ((await send({ cmd: 'state' })).prompt) await send({ cmd: 'prompt', answer: 'Replace' });
  s = await waitFor((s) => !s.activeDirty && !s.tabs.includes('Untitled-1'), 3000);
  check(onDisk() === 'the one to keep\n' && count(s, 'kept.md') === 1 && s.activeText === 'the one to keep\n' && !s.activeDirty, `Replace writes the new text, in one tab (${JSON.stringify(s.tabs)})`);
  // With nothing to lose in the other tab there is no question.
  await inTab('over a saved one\n');
  r3 = await send({ cmd: 'editor_save_as', path: other });
  asked = (await send({ cmd: 'state' })).prompt;
  s = await waitFor((s) => !s.tabs.includes('Untitled-1'), 3000);
  check(r3.ok && !asked && count(s, 'second.md') === 1 && fs.readFileSync(other, 'utf8') === 'over a saved one\n', `saving over a file open without changes asks nothing (${JSON.stringify(s.tabs)})`);

  // A VS Code / Cursor workspace file (comments, trailing commas, a folder that's gone), as File → Import VS Code /
  // Cursor workspace… adds it after its picker: its folders come in as projects under a section named after the
  // file, keeping the names the file gives them, and the list shows that section's heading.
  const cws = path.join(work, 'Client.code-workspace');
  fs.writeFileSync(cws, `{
    // written by Cursor
    "folders": [ { "name": "Frontend (web)", "path": "demo-app" }, { "path": "./blog" }, { "path": "gone" }, ],
  }`);
  const before = (await state()).terminals.length;
  const imp = await send({ cmd: 'project', op: 'import', path: cws });
  s = await waitFor((s) => s.terminals.length === before + 2);
  const imported = s.projects.filter((p) => p.section === 'Client').map((p) => p.name).join();
  check(!imp.error && imported === 'Frontend (web),blog', `an imported workspace's folders are projects under its section (${imp.error ?? imported})`);
  s = await waitFor((s) => s.rail.some((x) => x.kind === 'section' && x.name === 'Client'));
  check(s.rail.some((x) => x.kind === 'section' && x.name === 'Client'), 'the list shows the section heading');
  const bad = await send({ cmd: 'project', op: 'import', path: path.join(work, 'nope.code-workspace') });
  check(!!bad.error, `a file that can't be read is refused (${bad.error})`);
  await shot('projects-2g-imported.png');

  // The projects on top: saved (the old layout setting goes from the file), the tabs stay, ⌘1 is still the first
  // project, and a click on a project there shows it.
  const r = await send({ cmd: 'settings', op: 'projects', value: 'top' });
  const written = JSON.parse(fs.readFileSync(settingsFile, 'utf8')).terminalList;
  check(r.file.terminalList.projects === 'top' && written.projects === 'top', `the setting is saved (${JSON.stringify(written)})`);
  check(!('layout' in written), 'and the older layout setting is dropped from the file');
  await key('1', 'cmd');
  await send({ cmd: 'mouse', kind: 'move', x: 600, y: 400 });
  s = await state();
  check(s.projectsOnTop && active(s).group === adopted?.id && s.tabBar.length > 0, `on top, ⌘1 is still the first project, its terminals tabs (${active(s).id} ${JSON.stringify(s.tabBar)})`);
  const second = s.rail.filter((x) => x.kind === 'project')[1];
  await send({ cmd: 'mouse', kind: 'click', x: second.x + second.w / 2, y: second.y + second.h / 2 });
  s = await waitFor((s) => s.projects[1]?.active);
  check(s.projects[1]?.active, `a click on a project on top shows it (${second.name})`);
  await shot('projects-3-top.png');

  // ⇧⌘N opens a whole new window.
  await key('n', 'cmd-shift');
  const all = await send({ cmd: 'state' });
  check(all.welcome === 1, `⇧⌘N opens a new window (${all.welcome})`);

  await send({ cmd: 'quit' });
  close();
} catch (e) {
  console.error(e);
  failures.push(String(e));
} finally {
  child.kill();
  if (!process.env.TERN_KEEP) fs.rmSync(work, { recursive: true, force: true });
}
console.log(failures.length ? `\n${failures.length} check(s) failed` : '\nAll checks passed');
process.exit(failures.length ? 1 : 0);
