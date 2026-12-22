# Contributing to Tern

Thanks for helping. Tern's goal is to let people keep their IDE closed: the terminal comes first, and next to it only
the parts of an IDE people really use, in an app that stays small and fast. This guide covers how to build it, how
the code is laid out, how to test a change, and what makes a change easy to accept.

## How a change gets in

Every change follows the same path, from a typo to a feature, whether a person or an AI agent writes it. CI checks
it, so a pull request that skips a step can't be merged.

1. **Open an issue first.** Look for an open issue that covers the work; if there is none, open one with the bug
   report or feature idea template. For a bug: the steps, what you expected and what happened (a screenshot or a
   short recording helps a lot). For a feature: the task you still leave Tern for. Wait for a maintainer to agree
   before building a feature: Tern deliberately has few, and one fits when it saves a trip to the IDE and doesn't
   make the app noticeably heavier. Talking first saves you from building something that can't be merged.
2. **Make a branch named after the issue**, from an up-to-date `main`, in your fork if you can't push here:
   `<type>/<issue number>-<a few words>`, for example `fix/42-long-branch-names` or `feat/57-split-terminal`. Types:
   `feat`, `fix`, `perf`, `refactor`, `docs`, `test`, `chore`, `ci`. Lowercase, words joined by hyphens, at most 60
   characters. `node scripts/check-branch.mjs` checks the branch you're on, and that its issue exists and is open.
3. **Never push to `main`.** Every change reaches it through a pull request, one issue per pull request.
4. **No AI attribution.** Commits and pull requests carry the names of the people who made them, not an AI tool's:
   no `Co-authored-by: Claude …` (or Codex, Copilot, Cursor…) trailer, no "Generated with …" line, no 🤖, no AI
   tool as a commit's author. You answer for what you submit, whatever helped you write it. Run
   `git config core.hooksPath .githooks` once in your clone: its `commit-msg` hook removes those lines from every
   commit. `node scripts/check-commits.mjs` checks the commits on your branch and tells you how to fix them.
5. **Open a pull request** whose description closes the issue (`Closes #42`), with the template filled in.

What runs on every pull request:

| Check | Runs in | Fails when |
| --- | --- | --- |
| PR rules / Issue, branch and commits | GitHub Actions (`.github/workflows/pr-rules.yml`) | the branch isn't `<type>/<issue>-…`, the issue is missing or closed, the description doesn't close it, or a commit or the description carries AI attribution |
| CI / check | GitHub Actions (`.github/workflows/ci.yml`) | `cargo fmt --check`, `cargo test` or the release build fails |
| ci/circleci: five-projects | CircleCI (`.circleci/config.yml`), an M4 Pro Mac | memory or CPU with five projects open goes over `tests/bench-budget.json` (see [Keep it small and fast](#keep-it-small-and-fast)) |

A pull request's branch can't be renamed: if the name is wrong, rename the branch (`git branch -m <new-name>`), push
it and open a new pull request.

**Using an AI agent?** [AGENTS.md](AGENTS.md) gives it these rules. Codex, Cursor, GitHub Copilot, Windsurf, Zed and
most other agents read it by themselves; `CLAUDE.md` and `GEMINI.md` bring it to Claude Code and Gemini CLI. For a
tool that reads none of them, point it at the file (in Aider: `--read AGENTS.md`). The shared `.claude/settings.json`
stops Claude Code from adding its name to commits and pull requests; for other tools, turn their attribution off in
their own settings, and the hook catches what is left.

## Build and run

You need macOS 13 or later, Apple's command line tools and Rust:

```sh
xcode-select --install
brew install rustup && rustup default stable
```

Then:

```sh
git clone https://github.com/Nirmitee-tech/tern.git
cd tern
TERN_USER_DATA=/tmp/tern-dev cargo run
```

The first build compiles GPUI and takes a few minutes; later builds take seconds.

`TERN_USER_DATA` points Tern at its own data folder (saved workspaces and the control socket), so a development
build doesn't share state with a Tern you have installed. `TERN_FRESH=1` starts without reopening the last windows.

To build the app bundle: `./scripts/bundle.sh` (it lands in `target/app.noindex/Tern.app`; add `--install` to copy
it to /Applications, `--zip` and `--dmg` to also make the zip and the disk image a release carries, with their
checksums, and `--universal` to build one app for Apple silicon and Intel Macs, as releases are).

## How the code is laid out

| Path | What it does |
| --- | --- |
| `src/main.rs`, `src/app.rs`, `src/actions.rs` | Start-up, windows and menus |
| `src/bindings.rs`, `src/bindings_page.rs` | Every command with its keys and mouse buttons, and the part of the Settings page that changes them |
| `src/workspace.rs` | A window: the projects (a list on the left or a bar on top) and their tabs, sections, dragging, panels, editor area, saving |
| `src/arrange.rs` | The order of terminals: keeping sections and projects together, moving dragged ones |
| `src/terminal/mod.rs` | Starting a shell in a pseudo-terminal (alacritty_terminal) |
| `src/terminal/view.rs` | Drawing a terminal, selection, scrolling, ⌘-click, dropped files |
| `src/terminal/keys.rs`, `src/terminal/mouse.rs` | Keystrokes and mouse wheel to bytes for the program |
| `src/terminal/links.rs` | Finding the web address, hyperlink or path under the pointer, over wrapped rows |
| `src/terminal/complete.rs` | Path suggestions at the prompt: reading the typed command line, matching a folder's entries |
| `src/terminal/status.rs` | What the program in a terminal says it is doing (OSC 7501), for the dots on tabs and projects |
| `src/explorer.rs`, `src/search.rs` | The file tree, search, new files and folders |
| `src/gitpanel.rs`, `src/branches.rs`, `src/git.rs` | Git changes (stage, revert, commit, push), history graph, branch switcher, and running git |
| `src/repos.rs` | The Git panel of a workspace: one block per repository, or a project's one panel |
| `src/conflict.rs` | A file git couldn't merge: which kind of conflict it is, what its tab shows, and the text that keeping a side leaves |
| `src/watch.rs` | Watching a repository for changes (FSEvents), so git, diffs and files follow along |
| `src/editor.rs` | Open files, diffs and conflicts |
| `src/definition/` | Go to definition, with no language server: what a source file declares and imports (`outline.rs`), the file an import names (`modules.rs`), following a name to where it is declared (`mod.rs`) |
| `src/markdown.rs` | A Markdown file shown formatted: checking it before it is drawn, its links and pictures |
| `src/palette.rs`, `src/format.rs` | The command palette and quick open; Format document (finding and running formatters) |
| `src/store.rs` | Saved workspaces (`state.json`) |
| `src/settings.rs`, `src/theme.rs` | `settings.json`, and the colours of the dark and light themes |
| `src/settings_page.rs` | The Settings page shown in place of the terminals |
| `src/control.rs` | The local socket used by the `tern` command and by the tests |
| `src/browser.rs` | Opening web links from terminals, in Chrome or the default browser |
| `src/update.rs` | Updates from GitHub releases: checking, downloading, checking the download, replacing the app |
| `src/remote.rs`, `src/tether.rs` | Remote Access: its button and panel with the QR code; installing, starting and stopping Tether, and reading its state |
| `src/procinfo.rs`, `src/paths.rs`, `src/ui.rs` | Helpers |
| `bin/tern` | The `tern <file>` shell command |
| `scripts/` | `bundle.sh` builds Tern.app, `release.sh` publishes a version, `install.sh` installs the latest release |
| `Casks/tern.rb` | The Homebrew cask: this repository is also its tap |
| `packaging/chocolatey/` | The Chocolatey package for Windows, not published until Tern builds there |
| `tests/` | End-to-end tests and benchmarks (Node scripts) |
| `docs/history.md` | The decision log: what was built, why, and what was tried |

Tern is built on [GPUI](https://www.gpui.rs) through [GPUI Kit](https://github.com/longbridge/gpui-kit). Read
`docs/history.md` before larger changes: it explains choices that look odd at first, such as why cursors don't blink.

## Tests

```sh
cargo test                                   # unit tests: git parsing, graph layout, search, paths, keys, store, settings, definitions
cargo build --features test-support          # a debug build the end-to-end tests drive (adds screenshots)
node tests/smoke.mjs                         # terminals, files, editor and git against a throwaway repository
node tests/tabs.mjs                          # the terminal menu, colours and groups, with real clicks
node tests/mouse.mjs                         # the mouse wheel in full-screen programs and the shell
node tests/links.mjs                         # links under ⌘ and ⌘-click: addresses, paths, folders, wrapped lines, hyperlinks, ssh
node tests/files.mjs                         # file search, new files and folders, dragging onto a terminal
node tests/dock.mjs                          # files and folders dropped on the Dock icon, and what lights up while files are dragged over the window
node tests/preview-tabs.mjs                  # the preview tab: clicks, double-clicks, typing, search results, each project's own, a restart
node tests/filetabs.mjs                      # an open file's tab: dragging it onto a terminal, its right-click menu (uses your clipboard)
node tests/memory.mjs                        # the memory of pictures and big files comes back once they are closed
node tests/git.mjs                           # git list and tree, history, branches, live updates, stage/revert/commit/push
node tests/settings.mjs                      # tinted rows, what the list shows, the light theme, settings.json reloads, the Settings page
node tests/bindings.mjs                      # Settings → Input bindings: choosing keys and mouse buttons, taken ones, parts of the window, a restart
node tests/complete.mjs                      # Tab reaching the shell, path suggestions after cd, cat, ls, Enter typing one or running the command
node tests/projects.mjs                      # the tabs layout: projects, tabs, ⌘T, ⌘1…⌘9, a new project, ⇧⌘N, each project's own files and panels
node tests/drag.mjs                          # dragging projects, sections and tabs, and terminals into groups, with real drags
node tests/empty-project.mjs                 # a project with no terminal: it stays in the list, its screen, ⌘T, Close project, a restart
node tests/panes.mjs                         # each project's own files and panels over a restart, from an older state.json, and as groups change
node tests/update.mjs                        # the updater against a release made on disk: when it checks, offer, checksum, install, restart
node tests/remote.mjs                        # Remote Access with stand-ins for brew and tether: install, start, a Tether account, the link, stop (uses your clipboard)
node tests/paste.mjs                         # ⌘V: text, and an image as Ctrl+V for Claude Code and Codex (uses your clipboard)
node tests/gitpanel.mjs                      # the Git header: a long branch name, pull and push; reverting a folder
node tests/git-many-changes.mjs              # 3,000 changed files: only the rows on screen are built, a frame stays fast, rows still scroll, open, stage and revert
node tests/conflicts.mjs                     # conflicts: a merge, rebase and cherry-pick that stop, choosing sides, a pull that stops, a rejected push
node tests/palette.mjs                       # ⇧⌘P and ⌘P with real keys, Format document (rustfmt), ⌘1…⌘9 and ⌥⌘1…⌥⌘9
node tests/markdown.mjs                      # a Markdown file shown formatted: palette, edits, links, pictures, a document the parser can't read (uses your clipboard)
node tests/definition.mjs                    # Go to definition: ⌘ over a name, ⌘-click on calls, imports and import paths, F12, the palette, a name found through the project
node tests/sidebar.mjs                       # the list collapsed to project squares: real clicks, ⌘1…⌘9, both layouts, a restart
node tests/welcome.mjs                       # the welcome window: a recent workspace opens in its place; ⌘W and ⇧⌘W close windows
node tests/agents.mjs                        # the dots for agents working, waiting and finished: hidden projects, kill -9, closing, quitting
node tests/bench-projects.mjs                # five projects at once: memory and CPU against tests/bench-budget.json (release build)
```

The end-to-end tests need Node 18 or later. Each starts its own Tern with a temporary data folder and drives it
through the control socket, so they don't touch your workspaces. Its window opens behind the app you are using, so
you can keep working while they run. Set `TERN_SHOTS` to a folder to keep their screenshots, and `TERN_KEEP=1` to
keep their temporary files.

To check the Intel build on an Apple silicon Mac, build it with `cargo build --features test-support --target
x86_64-apple-darwin` and pass `target/x86_64-apple-darwin/debug/tern` to a test: it runs under Rosetta. On macOS 27,
Rosetta can't start Apple's `/usr/bin/git` (its command line tools are arm64 only), so for tests that use git put a
`git` first in `PATH` that runs `exec arch -arm64 /usr/bin/git "$@"`.

The control socket accepts test commands only when Tern was started with `TERN_TEST=1`: `state` (what's on screen),
`type`, `key` (with `mods` such as `"cmd-shift"`), `mouse` (click, move, scroll, drag, file drop), `open_urls` (as
macOS hands over what is dropped on the Dock icon), `action`, `tab`,
`project`, `explorer`, `git`, `branch`,
`settings`, `settings_page`, `editor_bounds` (where some of the open file's text is, to point at it), `update`, `screenshot` and `quit`. They're implemented in `src/control.rs` and `test_command` in `src/workspace.rs`. A new
feature should come with a test in this style, and new logic with unit tests.

## Keep it small and fast

Low memory and CPU are the point of Tern, so a change must not make them worse without a good reason. The rule:
**every change is tested with five projects open at once.**

```sh
cargo build --release
node tests/bench-projects.mjs                # five projects, ten terminals: what every pull request must pass
node tests/measure.mjs target/release/tern   # one project: idle, files open, background output, a burst of output
```

`tests/bench-projects.mjs` opens Tern with five git projects in the tabs layout, two terminals each, and measures
memory and CPU idle, after every project's files, a diff and its Git panel are open, while four hidden projects
print like dev servers, during a burst of 300,000 lines, and settled afterwards. CircleCI runs it on an M4 Pro Mac
for every pull request that changes the app (not for docs or packaging alone) and fails the check when
a number goes over `tests/bench-budget.json`; the numbers are in the job's output and its Tests tab. Raise a budget
only in the pull request that needs it, saying why the cost is worth it; lower it when Tern gets lighter.

CircleCI doesn't start pipelines for pull requests from forks, so a maintainer runs the benchmark for one after
reading its code, by pushing its branch to this repository: `gh pr checkout 57`, then
`git push origin HEAD:fix/57-the-same-name`. The result shows on the pull request, since it is the same commit.

For changes to drawing, terminals, panels or anything that runs in the background, run both scripts on `main` and on
your branch and put both results in the pull request: the budget is set for CircleCI's Mac, so on your own Mac
compare before and after. The benchmarks start Tern in front of your other apps (`TERN_TEST=front`); leave it there,
because a covered window isn't drawn and would measure too light. `node tests/compare-ide.mjs <three folders>` compares
Tern with VS Code, Cursor and Antigravity on three projects with Claude Code in each (the README's table). `node tests/compare.mjs <three
folders>` compares Tern with Terminal and Warp on the same work.

Some things learned the hard way, all in `docs/history.md`: a blinking cursor kept about 100 MB of graphics memory;
polling `lsof` cost CPU where a system call costs nothing; work that runs on a timer should run only when its
result can be seen.

Colours come from `theme.rs` tokens (`c(theme::TEXT)`), never hex values in views, so the light theme and the
colours people set in `settings.json` reach every part of the app.

## Style

- Run `cargo fmt` (the settings are in `rustfmt.toml`). The build should have no warnings, and neither should
  `cargo clippy --features test-support --all-targets`.
- Nothing in the app panics on purpose: a release build aborts on a panic, and every terminal ends with it. Shape
  the data so the case cannot happen (a field rather than a lookup that may fail), or handle it.
- Comments say why, not what.
- Text people see is plain and short, in sentence case, and names things the way a user would.
- Keep macOS-only code in the places listed under Windows and Linux below, so porting stays possible.

## Pull requests

- One issue per pull request, on a branch named after it, with a description that closes the issue and says what
  changed and why, how you tested it, and before/after numbers when performance could be affected.
- Small, focused commits with messages that explain the reason for the change.
- When you make a decision others will wonder about, add a line to `docs/history.md`.
- Every pull request must pass the three checks in [How a change gets in](#how-a-change-gets-in).

## Releasing

Installed copies of Tern update themselves from this repository's GitHub releases, so a release reaches everyone
within about an hour (or at once from **Check for Updates…**). The Homebrew cask, the website's **Download** button
(`Tern.dmg`) and `scripts/install.sh` always take the latest release too.

**A maintainer releases by hand; merging to `main` releases nothing.** Many pull requests go in between two
releases. To release what `main` holds, start the New release workflow (`.github/workflows/auto-release.yml`) from
the repository's **Actions** tab (**Run workflow**, on `main`), or:

```sh
gh workflow run auto-release.yml -R Nirmitee-tech/tern                # the version step picked for you
gh workflow run auto-release.yml -R Nirmitee-tech/tern -f bump=major  # or patch, minor
```

It runs `scripts/auto-release.mjs`, which:

- releases only when the app changed since the last version (`src/`, `Cargo.toml`, `Cargo.lock`, `assets/`, `bin/`
  or `scripts/bundle.sh`): docs, tests or CI alone make no release;
- goes up the step you chose, or by default a minor version when a `feat/` branch was merged since the last
  release (0.4.1 → 0.5.0), else a patch version (0.4.1 → 0.4.2);
- sets the version in `Cargo.toml` and `Cargo.lock`, commits `Release vX.Y.Z`, tags it and pushes both.
  `node scripts/auto-release.mjs --dry-run` says what it would do.

So never change the version in a pull request. To release from your own machine instead, run
`scripts/release.sh 1.0.0` from an up-to-date `main`: it sets the version, commits, tags and pushes.

The workflow pushes with a deploy key, because a push with GitHub's own workflow token starts no other workflow and
can't pass `main`'s protection. Setting it up, once (`gh` signed in as a repository admin):

```sh
ssh-keygen -t ed25519 -N "" -C "tern auto-release" -f /tmp/tern-release
gh repo deploy-key add /tmp/tern-release.pub --allow-write --title "Auto release" -R Nirmitee-tech/tern
gh api -X PUT repos/Nirmitee-tech/tern/environments/release \
  -F "deployment_branch_policy[protected_branches]=false" -F "deployment_branch_policy[custom_branch_policies]=true"
gh api -X POST repos/Nirmitee-tech/tern/environments/release/deployment-branch-policies -f name=main
gh secret set RELEASE_DEPLOY_KEY --env release -R Nirmitee-tech/tern < /tmp/tern-release
rm /tmp/tern-release /tmp/tern-release.pub
```

Then add **Deploy keys** to the bypass list of `main`'s ruleset, so the release commit can reach it. The secret
lives in an environment that only `main` can use, so no pull request's workflow can read it.

Either way, the release commit is the one change that goes to `main` without a pull request. The Release workflow
(`.github/workflows/release.yml`) then runs the unit tests, builds one Tern.app for Apple silicon and Intel Macs
with `scripts/bundle.sh --universal --zip --dmg` and publishes `Tern-macos.zip` (for the updater, the install script
and Homebrew) and `Tern.dmg` (for the website's download button), each with its `.sha256`, as the release, with
notes from the commits since the last one. The Homebrew cask always installs the latest release, so it needs no
change.
It refuses a tag that doesn't match `Cargo.toml`. A version only ever goes up: Tern offers a release only when its
version is newer than its own.

The app is signed ad hoc. Tern's updater and `scripts/install.sh` download with curl, which doesn't quarantine
files, and the Homebrew cask clears the quarantine flag after installing, so macOS opens the app without asking.
The disk image downloaded in a browser needs **Open Anyway** in System Settings → Privacy & Security once (on
macOS 13 and 14, right-click → **Open**). Signing with a Developer ID and notarizing would remove that step.

## Windows and Linux

Tern is macOS-only today, but most of it isn't. GPUI and alacritty_terminal run on Windows and Linux. The
macOS-specific parts are:

- `src/procinfo.rs`: reading a terminal's folder and running program (`proc_pidinfo`, `tcgetpgrp`). Linux can read
  `/proc`; Windows needs the shell to report its folder.
- `src/control.rs`: a Unix socket for the `tern` command and tests (a named pipe on Windows).
- `src/terminal/mod.rs`: the shell runs on a Unix pty, `$SHELL` with `-l`, and `PATH` is joined with `:`.
- `src/update.rs`: the updater runs `curl`, `ditto`, `shasum`, `plutil` and `codesign`, and reopens the app with `open`.
- `src/tether.rs`: Tether is installed with Homebrew, started through your login shell and asked about itself with
  `curl`. Tether itself runs on Windows and Linux too.
- `src/browser.rs`: Chrome is started with `open -b`; where that fails, the default browser opens the link.
- `src/bindings.rs`: shortcuts are `cmd-…` (`secondary-…` would be ⌘ on macOS and Ctrl elsewhere).
- `src/voice.rs`: reading aloud runs `say`; dictation uses Apple's Speech and AVFoundation frameworks.
- `scripts/bundle.sh`: the `.app` bundle.

The Windows port is tracked in [issue #5](https://github.com/Nirmitee-tech/tern/issues/5), which lists these in
more detail. Its Chocolatey package is ready in `packaging/chocolatey`; see its README for what it expects from a
release. If you want to work on a port, comment there or open an issue so we can plan it together.

## Code of conduct

Everyone taking part is expected to follow the [code of conduct](CODE_OF_CONDUCT.md).
