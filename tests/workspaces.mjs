// Checks workspaces through the control socket (TERN_TEST=1): with "Open sections as workspaces" on, a section's
// projects share one pane. Its name shows the workspace: every terminal of its projects as tabs, each project's
// folder as a row of the file tree, and each repository as a block of the Git panel with its own branch, changes
// and commit box. The title bar's branch button follows the shown tab's repository and the Git badge counts every
// repository's changes. Also: the workspace keeps the tab it showed last, its open files are saved with it,
// "Open a terminal here" on a folder adds the terminal to that folder's project, a change in one repository
// refreshes that repository, and turning the setting off makes the section a heading again.
// Build first: cargo build --features test-support   Usage: node tests/workspaces.mjs [binary]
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
const work = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'tern-workspaces-'));
// Two repositories side by side in a folder that is not one, and a project of its own.
const deploy = path.join(work, 'NSDL_Deployment');
const argocd = path.join(deploy, 'raptorx-argocd-deployment');
const charts = path.join(deploy, 'RaptorXDeployment');
const site = path.join(work, 'site');
const ud = path.join(work, 'ud');
for (const d of [path.join(argocd, 'k8s'), path.join(charts, 'docs'), site, ud]) fs.mkdirSync(d, { recursive: true });
const git = (repo, ...args) => execFileSync('git', ['-C', repo, '-c', 'user.name=t', '-c', 'user.email=t@example.com', ...args], { encoding: 'utf8' }).trim();
for (const repo of [argocd, charts, site]) {
  fs.writeFileSync(path.join(repo, 'README.md'), '# readme\n');
  git(repo, 'init', '-q', '-b', 'main');
  git(repo, 'add', '.');
  git(repo, 'commit', '-q', '-m', 'start');
}
// RaptorXDeployment has two changes; the other two repositories none.
fs.writeFileSync(path.join(charts, 'README.md'), '# readme\nchanged\n');
fs.writeFileSync(path.join(charts, 'docs', 'rollout.md'), '# rollout\n');

const layout = { panel: null, panelWidth: 280, railWidth: 220, editorFraction: 0.5 };
const terms = [
  { id: 'a1', cwd: argocd, group: 'ga' },
  { id: 'b1', cwd: charts, group: 'gb' },
  { id: 'b2', cwd: path.join(charts, 'docs'), project: charts, group: 'gb' },
  { id: 's1', cwd: site, group: 'gs' },
];
const groups = [
  { id: 'ga', name: 'raptorx-argocd-deployment', color: 'cyan', section: 'sx' },
  { id: 'gb', name: 'RaptorXDeployment', color: 'orange', section: 'sx' },
  { id: 'gs', name: 'site', color: 'blue' },
];
const sections = [{ id: 'sx', name: 'NSDL_Deployment' }];
const stateFile = path.join(ud, 'state.json');
fs.writeFileSync(stateFile, JSON.stringify({ version: 1, openWindows: ['w'], workspaces: [{ id: 'w', name: 'RaptorX', folder: site, terminals: terms, groups, sections, activeTerminalId: 's1', openFiles: [], layout }] }));
const settingsFile = path.join(ud, 'settings.json');
fs.writeFileSync(settingsFile, JSON.stringify({ terminalList: { workspaces: false } }));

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
  const repos = (s) => s.repos.repos.map((r) => `${r.name}:${r.count}`).join(' ');
  const roots = (s) => s.files.filter((f) => f.startsWith('['));
  const shot = async (name) => {
    await send({ cmd: 'mouse', kind: 'move', x: 700, y: 400 });
    await sleep(400);
    await send({ cmd: 'screenshot', path: path.join(shots, name) });
  };
  const tabIndex = (s, id) => s.terminals.findIndex((t) => t.id === id);

  let s = await waitFor((s) => s.terminals.length === 4 && s.terminals.every((t) => t.branch));
  check(!s.workspaces && s.workspace === null, 'workspaces are off by default here');
  // Off: a section is a heading, and each of its projects is shown on its own.
  await send({ cmd: 'project', op: 'select', index: 0 });
  s = await waitFor((s) => active(s)?.id === 'a1');
  check(JSON.stringify(s.tabBar) === '["raptorx-argocd-deployment"]', `off, a project in a section shows only its own tabs (${JSON.stringify(s.tabBar)})`);

  // On: the section's projects share one pane.
  const r = await send({ cmd: 'settings', op: 'workspaces', value: 'on' });
  check(r.file.terminalList.workspaces === true && JSON.parse(fs.readFileSync(settingsFile, 'utf8')).terminalList.workspaces === true, 'the setting is saved');
  s = await waitFor((s) => s.workspace === 'NSDL_Deployment' && s.tabBar.length === 3);
  check(s.workspace === 'NSDL_Deployment', `the section opens as a workspace (${s.workspace})`);
  check(JSON.stringify(s.tabBar) === '["raptorx-argocd-deployment","RaptorXDeployment","docs"]', `every terminal of its projects is a tab (${JSON.stringify(s.tabBar)})`);
  check(s.panes === 2, `the workspace's pane took over its project's, so no pane is added (${s.panes})`);

  await send({ cmd: 'action', name: 'toggle_files' });
  s = await waitFor((s) => roots(s).length === 2 && s.files.includes('  k8s') && s.files.includes('  docs'));
  check(JSON.stringify(roots(s)) === '["[raptorx-argocd-deployment]","[RaptorXDeployment]"]', `Files shows each project's folder as a row (${JSON.stringify(roots(s))})`);
  check(s.files.includes('  k8s') && s.files.includes('  docs'), `with each folder's files under it (${JSON.stringify(s.files)})`);
  await shot('workspaces-1-files.png');

  // A search looks in every folder, and names the folder a file is in.
  await send({ cmd: 'explorer', op: 'search', text: 'README' });
  s = await waitFor((s) => s.files.includes('raptorx-argocd-deployment/README.md') && s.files.includes('RaptorXDeployment/README.md'));
  check(s.files.includes('raptorx-argocd-deployment/README.md') && s.files.includes('RaptorXDeployment/README.md'), `a search finds files in both folders (${JSON.stringify(s.files)})`);
  await send({ cmd: 'explorer', op: 'search', text: '' });

  await send({ cmd: 'action', name: 'toggle_git' });
  s = await waitFor((s) => s.repos.repos.length === 2 && s.repos.repos.every((r) => r.count !== null) && s.gitCount === 2);
  check(repos(s) === 'raptorx-argocd-deployment:0 RaptorXDeployment:2', `Git shows each repository with its own changes (${repos(s)})`);
  check(s.gitCount === 2, `the Git badge counts every repository's changes (${s.gitCount})`);
  check(JSON.stringify(s.repos.repos[1].rows) === '["README.md","docs/rollout.md"]', `a block lists its repository's files (${JSON.stringify(s.repos.repos[1].rows)})`);
  s = await waitFor((s) => s.branch.label === 'raptorx-argocd-deployment / main');
  check(s.branch.label === 'raptorx-argocd-deployment / main', `the branch button names the shown tab's repository (${s.branch.label})`);
  await shot('workspaces-2-git.png');

  // Another tab of the workspace: the same pane, the branch button on its repository.
  await send({ cmd: 'action', name: `select_terminal:${tabIndex(s, 'b1')}` });
  s = await waitFor((s) => s.branch.label === 'RaptorXDeployment / main');
  check(s.workspace === 'NSDL_Deployment' && s.panes === 2, `another tab keeps the workspace's pane (${s.workspace}, ${s.panes} panes)`);
  check(s.branch.label === 'RaptorXDeployment / main', `and the branch button follows its repository (${s.branch.label})`);

  // A block folds, and shows its repository alone, at its history, until all repositories come back.
  await send({ cmd: 'git', repo: 0, op: 'fold' });
  s = await state();
  check(s.repos.repos[0].folded, 'a block folds away');
  await send({ cmd: 'git', repo: 0, op: 'fold' });
  await send({ cmd: 'git', repo: 1, op: 'alone' });
  s = await waitFor((s) => s.repos.alone === 'RaptorXDeployment' && s.repos.repos[1].rows.some((r) => r.includes('start')));
  check(s.repos.alone === 'RaptorXDeployment', `History shows one repository on its own (${s.repos.alone})`);
  check(s.repos.repos[1].rows.some((r) => r.includes('start')), `at its history (${JSON.stringify(s.repos.repos[1].rows)})`);
  await shot('workspaces-3-alone.png');
  await send({ cmd: 'git', op: 'alone' });
  s = await state();
  check(s.repos.alone === null, 'and "All repositories" goes back');
  await send({ cmd: 'git', repo: 1, op: 'tab', value: 'changes' });

  // Commit in one repository; the other is left alone.
  await send({ cmd: 'git', repo: 1, op: 'message', value: 'deploy notes' });
  await send({ cmd: 'git', repo: 1, op: 'commit_changes', value: false });
  s = await waitFor((s) => s.repos.repos[1].count === 0);
  check(s.repos.repos[1].count === 0 && git(charts, 'log', '-1', '--format=%s') === 'deploy notes', `a block commits its own repository (${git(charts, 'log', '-1', '--format=%s')})`);
  check(git(argocd, 'log', '-1', '--format=%s') === 'start', 'and not the other');

  // A change in one repository refreshes it.
  fs.writeFileSync(path.join(argocd, 'k8s', 'ingress.yaml'), 'kind: Ingress\n');
  s = await waitFor((s) => s.repos.repos[0].count === 1 && s.gitCount === 1);
  check(s.repos.repos[0].count === 1 && s.gitCount === 1, `a file written in one repository shows up in its block (${repos(s)}, badge ${s.gitCount})`);

  // "Open a terminal here" on a folder of the workspace: the terminal joins that folder's project.
  await send({ cmd: 'explorer', op: 'terminal', dir: path.join(argocd, 'k8s') });
  s = await waitFor((s) => s.terminals.length === 5);
  const added = active(s);
  check(added?.group === 'ga' && added?.cwd === path.join(argocd, 'k8s'), `a terminal opened from a folder joins its project (${added?.group} in ${added?.cwd})`);
  check(s.tabBar.length === 4 && s.workspace === 'NSDL_Deployment', `and is a tab of the workspace (${JSON.stringify(s.tabBar)})`);

  // Away and back: the workspace comes back at the tab it showed last.
  await send({ cmd: 'project', op: 'select', index: 2 });
  s = await waitFor((s) => active(s)?.id === 's1');
  check(s.workspace === null && JSON.stringify(s.tabBar) === '["site"]', `a project in no section is shown on its own (${JSON.stringify(s.tabBar)})`);
  check(s.branch.label === 'main', `its branch button shows its branch at once, with no repository name (${s.branch.label})`);
  await send({ cmd: 'project', op: 'select_section', section: 0 });
  s = await waitFor((s) => s.workspace === 'NSDL_Deployment');
  check(active(s)?.id === added.id, `the workspace's name shows it at its last tab (${active(s)?.id})`);

  // Its side panel is saved with it (a moment after a change).
  await send({ cmd: 'git_open', path: 'k8s/ingress.yaml' });
  s = await waitFor((s) => s.tabs.length === 1);
  let saved = {};
  for (let i = 0; i < 30 && saved['section:sx']?.panel !== 'git'; i++) {
    await sleep(200);
    saved = JSON.parse(fs.readFileSync(stateFile, 'utf8')).workspaces[0].projects ?? {};
  }
  check(saved['section:sx']?.panel === 'git', `the workspace's side panel is saved with it (${JSON.stringify(saved)})`);

  // Off again: the section is a heading, its projects shown one at a time.
  await send({ cmd: 'settings', op: 'workspaces', value: 'off' });
  s = await waitFor((s) => s.workspace === null);
  check(s.workspace === null && JSON.stringify(s.tabBar) === '["raptorx-argocd-deployment","k8s"]', `off, the shown tab's project is shown on its own (${JSON.stringify(s.tabBar)})`);
  check(s.tabs.length === 1, `and keeps the workspace's open files (${JSON.stringify(s.tabs)})`);
  await send({ cmd: 'action', name: 'toggle_files' });
  s = await waitFor((s) => s.files.includes('k8s'));
  check(roots(s).length === 0 && s.files.includes('k8s'), `Files shows the one project's folder again (${JSON.stringify(s.files)})`);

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
