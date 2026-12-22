# How Tern was built

A record of what was built, in what order, and why. The README says what Tern does today; this file keeps the
decisions behind it, the problems hit on the way and what was left out on purpose.

## The goal

Work in the terminal and never open VS Code, Cursor or Antigravity just to look at files or git. Tern has only
the features that make that possible:

- several terminals, each tied to a folder;
- workspaces that save themselves and reopen from recents, with every terminal back in its folder;
- one button for a file browser that opens and shows any file;
- one button for git status.

Scope rule: few features. A new feature has to serve one of the four above.

## Timeline (all on 2026-12-03)

1. **Written from scratch.** Warp was the reference point for a modern terminal, but it does far more than the four
   features needed, so Tern started from an empty folder with only those.
2. **Electron version** (commit `305ef3f`). Electron with xterm.js and node-pty for terminals, Monaco for files,
   bundled by esbuild, Playwright for end-to-end tests. It worked but idled at 484 MB in 4 processes.
3. **Electron optimised.** Down to 147 MB idle and 1.0% CPU, still 4 processes and a 266 MB app.
4. **Native rewrite in Rust.** To cut memory and CPU further, with Windows support possible later. Chosen stack: GPUI (the
   framework behind the Zed editor) through GPUI Kit 0.12 and gpui-component, with alacritty_terminal 0.26 as the
   terminal engine. Result: 1 process, about 85 MB idle, 0–0.5% CPU, a 22–23 MB app.
5. **Terminal menu, colours and groups.** A ⋯ button and right-click menu on each terminal (Rename, Copy path,
   Show in Finder, Colour, group options, Close). Named groups plus a one-click "group this project's terminals".
6. **Electron removed** (commit `80e5cb5`). The Rust app moved to the repository root.
7. **Duplicate in Spotlight fixed.** The bundle script now builds into `target/app.noindex/`, which Spotlight
   skips, and `--install` copies the app into /Applications.
8. **Mouse wheel in Claude Code fixed** (details under Problems fixed).
9. **File browser: search, new files and folders, drag to terminal.** So files can be found and created
   without an editor, and dragged straight into Claude Code running in a terminal.
10. **Git: list or tree view, commit history with a graph, a branch switcher.** To match what VS Code
    shows: changed files by folder, every commit and branch, and switching branches from the top right.
11. **Compared with Warp and Terminal** (`tests/compare.mjs`): with three Claude Code sessions Tern used 111 MB,
    Terminal 167 MB and a Warp already in use 623 MB; Tern printed a million lines about 5× faster than Terminal
    and used 0.6% CPU for steady output against Terminal's 10.2%. Warp was measured as it was, not restarted.
12. **Tinted terminal rows, a light theme and a settings file.** A coloured terminal showed only a small dot, which
    was easy to miss; now its whole row is tinted. The terminal list can hide the folder, branch and running
    program lines (down to names only). Themes: dark, light, or following macOS. Everything is in one
    `settings.json`, which the settings button under the list and the View menu also change. Measured before and
    after on the same machine (three runs of `tests/measure.mjs` each): idle 80–83 MB and 0% CPU both; a hidden
    terminal printing 0.4% both; a burst 15–16% both; files open settled at 64–111 MB before and 84–111 MB after
    (that scenario swings by about 25 MB from run to run in both); binary 165 KB larger.
13. **Tab fixed, and path suggestions at the prompt** (2026-12-04). Tab did nothing in a terminal (details under
    Problems fixed). While typing an argument, a list now shows the matching entries of the folder being typed
    into, only folders after `cd`; Tab types the highlighted one. Measured before and after (three runs of
    `tests/measure.mjs` each): idle 83 MB and 0–0.1% CPU both; a hidden terminal printing 0.3–0.4% both; a burst
    15.3–15.9% both; files open 85–110 MB both; release binary 27.9 MB both.
14. **Projects and tabs** (2026-12-04). A setting shows terminals as tabs on top instead of in the list: the list
    on the left then shows projects, and the selected project's terminals are its tabs. ⌘N adds a folder as a
    project, ⌘T adds a tab to the project, ⌘1…⌘9 pick its tabs, and ⇧⌘N opens a new Tern window. Measured before and
    after (three runs of `tests/measure.mjs` each, and three more of the new build with tabs): idle 86 MB in all;
    a hidden terminal printing 0.3–0.4% before, 0.3–0.4% after (list) and 0.4–1.0% (tabs); a burst 14.3–19.4%
    before, 15.5–16.0% and 15.6–20.6% after; files open settled at 79–90 MB before, 88–109 MB and 88–89 MB after (the
    usual swing of that scenario). Idle CPU read 0.7–0.8% in two of the six runs after; ten alternating idle-only runs
    (five each) then read 0–0.1% for both builds, so that was other load on the machine. Release binary 76 KB larger.
15. **Commit from the Git panel, live git, and a Settings page** (2026-12-04). Changes is now one list (or tree)
    without Staged / Changes / New groups; hovering a file shows revert, stage (+) and unstage (−), and staged files
    keep a check. A message box on top commits with **Commit** (⌘↵; **Commit all** when nothing is staged) or
    **Commit & Push**, and offers **Push** when commits are waiting. The panel, open diffs and the file browser now
    follow changes as they happen (a file watcher), where before they waited for a command to finish or the refresh
    button. Settings moved from a menu to a page shown in place of the terminals, its sections listed on the left.
    Measured against the last commit (three alternating runs of `tests/measure.mjs` each; that baseline also lacks
    items 13 and 14, which were not committed yet): idle 83 MB and 0.1–0.2% CPU both; a hidden terminal printing
    0.2–0.4% before, 0.3–0.4% after; a burst 14.3–17.1% before, 12.3–17.6% after; files open settled at 85–104 MB
    before and 85–109 MB after (its usual swing). With the Git panel open on a 300-file repository: idle 0.1%; an
    agent saving a file every 100 ms 0.4% in Tern, plus about 10 ms of `git status` per refresh (at most one a
    second); a build writing 20 ignored files every 100 ms 0.3%, with no refreshes. Release binary 606 KB larger
    than that baseline.
16. **The panels stay on the project** (2026-12-05). `cd ..` or `cd` into another repository used to move the file
    browser and Git panel along with the shell. Each terminal now keeps the project folder it was opened in, and the
    panels and branch button stay on it. Measured before and after (three runs of `tests/measure.mjs` each): idle
    83–84 MB both; a hidden terminal printing 0.4–0.5% both; a burst and files open swing as usual in both.
17. **Drag to sort and group, and the branch stays too** (2026-12-05). The branch in the terminal list still followed
    `cd`; it now shows the project's branch, like the panels. In the tabs layout, projects can be dragged up and
    down the list and tabs along the tab bar; a tab dropped on another project moves the terminal there, and past the
    end of the list it becomes a project of its own. **Sections** are named headings that hold projects: a project is
    filed under one from its menu or by dropping it on the section or next to a project in it, and a section drags
    with its projects and folds away. In the list layout, terminals and groups drag the same way. Measured before and
    after (seven runs of `tests/measure.mjs` each): idle 83–84 MB both; a hidden terminal printing 0.2–0.5% both;
    files open 78–122 MB across both (its usual swing). Its burst read 11.6–15.9% before and 14.8–19.1% after, so the
    burst was measured directly: the CPU time Tern spends on the same 300,000 lines was 0.78–0.85 s before and
    0.83 s after (medians of five bursts, two processes each), the same; the difference was other work landing in
    the 6-second window. Release binary 100 KB larger.
18. **Releases and updates in the app** (2026-12-05). Asked for a build to share with a team, and a way to update it
    while bugs get fixed and features land. A pushed version tag now builds Tern.app on GitHub and publishes it as a
    release (`scripts/release.sh` sets the version, tags and pushes). Teammates install it with one `curl … | sh`
    line. Tern then checks for a newer release a few seconds after it starts and every six hours, and offers it in a
    card next to the settings button (which gets a dot); **Update** downloads it, checks it and swaps it in, and
    **Restart** opens it. **Check for Updates…** and **Settings → Updates** check at once; `checkForUpdates` turns
    the automatic check off. Measured before and after (three runs of `tests/measure.mjs` each, the updater active
    against a local release): idle 83 MB and 0–0.2% CPU both; a hidden terminal printing 0.1–0.4% both; a burst
    and files open swing as usual in both. Release binary 80 KB larger; the zip a release carries is 8.2 MB.
19. **A project's colour is the accent** (2026-12-05). Asked for: a project's colour should colour the rest of the
    window too, not only its dot. While a project with a colour is shown, it replaces the theme's amber everywhere
    the accent is used: the cursor, the active row's and tab's marker, the Files and Git buttons, the update card,
    the editor's caret, switches and buttons. Measured before and after (three runs of `tests/measure.mjs` each):
    idle 83–84 MB both; a hidden terminal printing 0.1–0.4% both; a burst 13.8–15.6% before and 13.8–14.4% after,
    and the CPU time for the same 300,000-line burst 0.83 s before and 0.81 s after (medians of five). Release
    binary 352 bytes larger.
20. **The project moves to Nirmitee-tech/tern** (2026-12-06). The repository, its releases and the updater now live
    at https://github.com/Nirmitee-tech/tern; the first repository is being deleted. Copies installed from it
    (0.3.0 and 0.3.1) look for updates there, so they are moved over once with the install line; from 0.3.2 on, Tern
    updates from Nirmitee-tech/tern.
21. **Compared with VS Code, Cursor and Antigravity, and a website** (2026-12-06). Asked to say in the README why
    Tern exists (agents moved the work into the terminal; editors bring preinstalled features that go unused and
    cost memory on every project) and to compare it with the AI editors on three projects at once. With three
    projects open, each in its own window with Claude Code running in a terminal: Tern 189 MB and 0% CPU when idle
    (1 process); VS Code 1.149 2,214 MB and 5.5% (18); Cursor 3.33 2,955 MB and 6.1% (28); Antigravity 2.8 3,568 MB
    and 6.4% (22) (`tests/compare-ide.mjs`). A landing page (`site/`, published by GitHub Pages at
    https://nirmitee-tech.github.io/tern/) carries the same comparison for search engines, with structured data. It
    passes the design kit's gate, and Google Search Console verified it the same day.
22. **A new look for the website** (2026-12-07). Asked for a different, more creative design for the website. It
    is now hand-written (`site/index.html`, `style.css`, `main.js`, 50 KB together) in place of the design kit's
    files, which are removed. The page is light, in a theme named after the bird Tern is named after (Arctic
    Frost's ice and steel), and the numbers sit on Tern's own slate. Memory is drawn in blocks shaped like the
    icon's amber cursor, one block per 32 MB at the same scale in both comparisons, so Tern's 6 blocks sit beside
    Antigravity's 112. The million-line test is replayed at four times speed. Amber marks only Tern: its figures,
    its cursor and the install button. Headlines are set in Martian Mono, light; the rest in the system font.
23. **The website's search setup** (2026-12-07). Checked against the claude-seo skill's rules. The description is
    now under 160 characters, the hero's alt text under 125, and the hero's legend no longer jumps from h1 to h3.
    Screenshots are served as WebP (JPEG for anything that can't show it); the headline font is served from the
    site, so the page makes no requests elsewhere. The structured data is one graph: WebSite, Organization,
    WebPage, the app (SoftwareApplication) and its code (SoftwareSourceCode, which is where `codeRepository`
    belongs). The sitemap lists the screenshots and drops `priority` and `changefreq`, which Google ignores. The
    share image shows the new page. Lighthouse on a phone, before and after: performance 79 to 100, largest paint
    4.0 s to 1.5 s, 661 KB to 102 KB, accessibility 96 to 100; SEO 100 in both.
24. **Each project keeps its own files and panels** (2026-12-10). Reported: a file opened in one project, or the Git
    panel opened there, stayed on screen after switching to another project. The window had one editor, one file
    browser, one Git panel and one Files/Git choice for every project. Each project now has its own (its pane): its
    open files, which side panel is open, the file browser's search and the Git panel's commit message, tab and
    history. Switching projects swaps the panes, and each project's files and panel are saved with it in
    `state.json`. Profiling the switch found an older cost: every save rebuilt the whole menu bar (about 3 ms,
    most of it macOS looking up its Writing Tools items), and a save follows every switch, finished command and
    opened file. The menu bar is now rebuilt only when File → Open recent would change. Measured before and after
    (three runs each, release builds): `tests/measure.mjs` idle 86–88 MB both, a hidden terminal printing 0.4%
    both, a burst 14.1–15.6% before and 14.8–15.6% after. Five projects, each with two files, a diff and the Git
    panel open: 83–131 MB before and 112–132 MB after, nothing used while idle; a switch of project is handled in
    0.6–0.8 ms instead of 5.5–12.7 ms, and 50 switches use 0.68–1.53 s of CPU before and 0.74–0.91 s after, most
    of it drawing the files of the project shown.
25. **The file browser creates where you are, files from Finder open, and a text file to paste into**
    (2026-12-10). Asked for: the header's New file and New folder create in the selected folder; a right-click on a
    file or folder offers Show in Finder; a file dropped from Finder on the top of the window (the title bar or the
    tab bar) or on the editor opens there, while one dropped on a terminal is still typed as a path; and a new text
    file (the title bar's **Text**, ⌥⌘N) that is untitled until saved. Reported and fixed: each project's row keeps
    its own colour while another project is shown.
26. **The day's changes, reviewed** (2026-12-10). Asked to test the performance, look for bugs and check the Rust.
    Found in the new code and fixed: the shown project's pane was looked up in a map with `expect`, and a release
    build aborts on a panic, so it is now a field that always exists; an untitled file was told by its path not
    being absolute, and is now marked as one; the file browser asked the disk on every frame whether the selection
    was a folder, and now remembers; a window whose last terminal was closed lost its open files when a terminal
    was opened in it again and over a restart. Clippy over the whole crate went from 33 warnings (one of them in
    the new code) to none. A new suite, `tests/panes.mjs`, restarts Tern and regroups terminals. Measured before
    (the last release) and after on release builds, three runs each: idle 81–87 MB before and 80–87 MB after; a
    hidden terminal printing 0.4% both; a burst 14.6–15.8% and 15.9–16.2%, and the CPU time for the same
    300,000-line burst 0.84 s and 0.86 s (medians of five). Five projects, each with two files, a diff and the Git
    panel open: 121–129 MB before and 126–132 MB after, about 1 MB for each project's own panels, and nothing used
    while idle; a switch of project is handled in 1.0–1.5 ms instead of 6.8–8.7 ms, and 50 switches use 1.21–1.32 s
    of CPU before and 0.93–0.95 s after.
27. **Rules for every change, checked by CI, and the five-project benchmark** (2026-12-13). Asked for: every change,
    by a person or any AI agent, starts from an issue and is made on a branch named after it, and every change is
    tested with five projects open at once. `AGENTS.md` gives agents the rules (`CLAUDE.md` and `GEMINI.md` import
    it); `scripts/check-branch.mjs` checks a branch's name, `<type>/<issue>-<a few words>`, that its issue is open and
    that the pull request closes it, run by `.github/workflows/pr-rules.yml`; `tests/bench-projects.mjs` opens five
    projects with ten terminals and fails over `tests/bench-budget.json`, run by CircleCI on an M4 Pro Mac. On an M4
    Pro (release build, six runs): startup 0.5–1.1 s, idle 83–85 MB and 0–0.3% CPU, every project's files, diff and
    Git panel open 116 MB, four hidden projects printing 0.5–0.6%, a 300,000-line burst 0.5–1.1 s of CPU, settled
    94–131 MB. Memory is the median of one reading a second: single readings jumped by up to 100 MB for a second or
    two (once while settled, at 1.5% CPU), which would fail a check at random. The first run on CircleCI's virtual
    M4 Pro (macOS 26.6.2) took 3 min 54 s, 1 min 56 s of it building from nothing: startup 0.95 s, idle 54 MB and
    0.2% CPU, every project open 69 MB, four hidden projects printing 0.7%, the burst 0.44 s, settled 86 MB.
28. **Every merge that changes the app is released by itself** (2026-12-13; started by hand since item 32). Asked for: a merge to main should
    become a version everyone gets, through the updater, Homebrew and the website's disk image, all of which take
    the latest GitHub release. `.github/workflows/auto-release.yml` runs `scripts/auto-release.mjs` on every push
    to main: when `src/`, `Cargo.toml`, `Cargo.lock`, `assets/`, `bin/` or `scripts/bundle.sh` changed since the
    last tag, it goes up a minor version if a `feat/` branch was merged, else a patch version, sets it in
    `Cargo.toml`, `Cargo.lock` and the website's description of the app (which still said 0.3.3), commits
    `Release vX.Y.Z`, tags it and pushes; the tag starts `release.yml` as before. A merge of only docs, tests, the
    website or CI makes no release, so nobody downloads the same app again. It pushes with a deploy key kept in a
    `release` environment only main can use: a push made with `GITHUB_TOKEN` starts no other workflow, and can't
    pass main's protection. CircleCI skips the release commit, which changes only the version.
    Also asked for: no AI attribution in commits (36 of the 40 commits on `main` then ended with `Co-Authored-By:
    Claude`). `.claude/settings.json` turns Claude Code's off; `.githooks/commit-msg` removes any AI tool's
    trailer or "Generated with" line from every commit; `scripts/check-commits.mjs` refuses them in a pull request's
    commits, authors and description. The commits already on `main` were left as they are: rewriting them would
    change every hash and the release tags.
29. **Terminals are always tabs; projects go on the left or on top** (2026-12-13, issue #19). Reported: the
    **Show terminals as** setting (list on the left, the default, or tabs on top) was really about where the
    projects go, and the list of terminals mixed switching projects with switching terminals. The setting and the
    list of terminals are gone: a project's terminals are always tabs on top, and **Show projects** (Settings →
    Projects, View → Show projects, `terminalList.projects`) puts the projects in the list on the left, as before,
    or in a bar across the window under the title bar. The bar holds what the list holds: sections (a section's
    name before its projects, folding them away when clicked), renaming, colours, the menus, and dragging projects,
    sections and tabs across it. With the projects on top there is nothing for ⌃⌘S to collapse, and a new version
    shows as the dot on the bar's settings button rather than the list's card. Groups lost what only the list of
    terminals used (folding a group, Ungroup); "Remove from project" does what Ungroup did for a project's last
    terminal. Measured with `tests/bench-projects.mjs` on an M4 Pro (release builds, `main` twice, this change four
    times with the projects on the left and three times on top): idle 84 MB in every run, 0.4–0.5% CPU before and
    0–0.5% after; every project open 79–116 MB before, 90–114 MB (left) and 80–118 MB (top) after, 0–0.1% CPU in
    all; four hidden projects printing 0.6–0.7% before and 0.3–0.7% after; the burst 0.92–1.16 s before and
    0.84–1.22 s after; settled 112–136 MB in all. One run on top read a 5-second jump to about 210 MB and 3.2% CPU
    while idle, and one run of `main` a 2-second jump to 182 MB: the jumps described under item 27, not seen again
    in the other runs. Release binary 20 KB smaller.
30. **Workspaces: a section opens as one** (2026-12-13, issue #23). Asked for: work that spans several repositories
    side by side (a deployment in two repositories under one folder that is not one) needed VS Code's multi-root
    workspace, because in Tern each repository was a project of its own, and the parent folder as a project showed
    no Git at all. Rather than read `.code-workspace` files, a section becomes the workspace: **Open sections as
    workspaces** (Settings → Projects, `terminalList.workspaces`, off by default) makes a section's name select the
    workspace, and its projects share one pane. Panes are now kept per owner, a project or a workspace
    (`Owner` in `workspace.rs`), so the code that hands a gone project's files to where its terminals went also
    covers a section opening or closing as a workspace. The file tree takes several folders (each a row that folds,
    with its own New file, Copy path, Show in Finder and terminal; search looks in all of them), and the Git panel
    became `repos.rs`: one `GitPanel` per repository, drawn as blocks, each keeping its own commit message, and
    shown alone for its history. Each shown repository gets its own file watcher, only while its workspace is
    shown. A workspace's files and panel are saved under `section:<id>` in `projects`; `store.rs` now keeps those
    keys for sections that exist, where before it dropped every key that was not a project's. A second setting,
    `workspaceNewTerminal`, makes the tab bar's **+** a menu of the workspace's projects. Measured with
    `tests/bench-projects.mjs` on an M4 Pro (release builds, three alternating runs of `main` and this change; the
    benchmark has no sections, so it measures what the change costs when workspaces are not used): startup
    0.48–0.51 s before and 0.47–1.20 s after; idle 83–101 MB and 0.1–0.3% CPU before, 84 MB and 0–0.1% after;
    every project open 79–96 MB before and 79–115 MB after (the swing described under item 27), 0–0.2% CPU and
    0.1%; four hidden projects printing 0.7% and 0.6–0.8%; the burst 1.13–1.18 s and 0.86–1.23 s of CPU; settled
    112–129 MB in both. Release binary 133 KB larger.
31. **The pull and push counts fetch first** (2026-12-13, issue #25). Reported: ↓ and ↑ seemed not to work and
    nothing synced. Clicking them did pull and push; the counts beside them were the problem, since Tern never
    fetched, so they were as old as the last `git fetch` in a terminal, and Refresh only read `git status`. Asked
    for: the counts an IDE shows, checked when Refresh is pressed or the branch changes, with nothing on a timer.
    `git::fetch` runs `git fetch` for a branch that has an upstream, never asks for a password and is stopped after
    30 seconds; it doesn't take the lock staging and committing use, so they don't wait on the network. The panel
    fetches from its Refresh button, a block's Refresh and the workspace's "Fetch and refresh every repository",
    and when a status read finds the repository on another branch than it was last on (switched in Tern or in a
    terminal; a rebase leaves its branch and comes back to it, which is not a switch). git names what a fetch
    moves and says nothing otherwise, so the status and history are read again only when something moved. The
    counts are dimmed while a fetch runs, and a pull or push of the same repository waits for it (`RemoteTurn` in
    `git.rs`): git refuses to move a remote branch another git is moving. A fetch that fails says why after
    Refresh, until the next one works, and stays quiet after a switch. How a pull, push or fetch went was written
    only in the commit box, so on the History tab and under a folded block a failure said nothing; both now show
    that line. Measured with `tests/bench-projects.mjs` on an M4 Pro (release builds, three runs of `main` and
    two of this change; the benchmark has no remotes, so it measures that nothing else changed): idle 84–85 MB
    and 0–0.3% CPU before, 84 MB and 0.1–0.5% after; every project open 81–112 MB before and 80–111 MB after (the
    swing described under item 27), 0–0.1% CPU; four hidden projects printing 0.6% and 0.7%; the burst 0.86 s of
    CPU before and 0.85–0.89 s after; settled 113–122 MB and 112–126 MB. Two earlier runs of `main` read the burst
    as 0.01 s, too low to be one, and are left out of that figure. Release binary 24 KB larger.
32. **Releases are started by hand** (2026-12-15). Undoes the trigger of item 28: every merge that
    changed the app became a version everyone downloaded, and many pull requests go in between two releases that
    are worth shipping. `.github/workflows/auto-release.yml` (now named New release) runs only from **Run
    workflow** on `main` or `gh workflow run`, with a `bump` choice: `auto` keeps item 28's rule (minor when a
    `feat/` branch was merged, else patch), or `patch`, `minor` or `major`, so a major version no longer needs
    `scripts/release.sh`. The rest of item 28 stands: no release when the app didn't change, the deploy key, the
    tag starting `release.yml`.
33. **A commit's files as a list or a tree** (2026-12-15, issue #39). History listed the files of an open commit
    only as one list, while Changes could show them by folder. The header's list/tree button now shows on both tabs
    and sets both, saved with the workspace as before. A commit's folders fold like Changes' (`file_tree`, single
    folder chains joined), are closed apart from Changes' and all open again with the next commit; a file still
    opens what the commit changed in it, and switching keeps the commit open. Measured with
    `tests/bench-projects.mjs` on an M4 Pro (release builds, three runs of `main` and three of this change; the
    benchmark opens no commit, so it measures that nothing else changed): idle 81–84 MB and 0.2–0.5% CPU before, 68–84
    MB and 0–0.6% after, leaving out one run of this change that read 198 MB (its readings swung between 100 and 198
    MB within the run, as `main`'s swing between 82 and 182); every project open 104–111 MB before and 64–111 MB
    after, 0–0.3% CPU both; four hidden projects printing 0.3–1.3% and 0.2–0.6%; the burst 0.51–0.93 s of CPU before
    and 0.76–1.12 s after; settled 112–131 MB and 99–126 MB. Release binary 18 KB larger.
34. **Remote Access, through Tether** (2026-12-16, issue #64). The button that only announced it now slides in a panel
    that installs [Tether](https://tether.ahabyte.com/about), starts and stops it, and shows the QR code a phone scans
    (`src/remote.rs`, `src/tether.rs`). Tried with the real programs too: an install into a throwaway
    Homebrew, and a start, a login and a stop of Tether with a stand-in for cloudflared, so nothing was public.
    `tests/bench-projects.mjs` on an M4 Pro (release builds, three runs of `main` and three of this change, taken in
    turns): idle 80 MB and 80–148 MB, every project open 98–104 MB and 76–98 MB, settled 115–119 MB and 108–116 MB,
    idle CPU 0.1% and 0–0.1%, four hidden projects printing 0.5–1.2% and 0.6–0.7%, the burst 0.51–0.93 s of CPU and
    0.51–1.14 s. The idle reading depends on how long memory stays near 180 MB after launch, which it does on any
    build: over 16 more starts of each, that was 6.3 s and 6.7 s on average, and the benchmark's idle number would
    have been over its 140 MB budget twice on `main` and once here. The release binary is 188 KB larger.
35. **The website moves out** (2026-12-17). Asked for: this repository holds the app, and the website's files are kept
    apart from it. `site/` and the workflow that published it (`pages.yml`) are gone, and a release no longer writes
    its version into the page. GitHub Pages goes on serving the page as last published, at
    https://nirmitee-tech.github.io/tern/, until this repository publishes there again or its Pages are turned off.
    That address belongs to this repository's Pages: published from another one, the page gets a new address, which
    the README, `Casks/tern.rb`, `packaging/chocolatey` and Google Search Console then need.
36. **A project outlives its terminals** (2026-12-17, issue #74). Reported: closing a project's last terminal took the
    project out of the list, with its name, colour, section, open files and panel. A project was only the group its
    terminals were in, and its folder was read from them. A group now keeps its own `folder`, so a project stays when
    its last terminal closes (or its shell exits), and the screen shows Tern's mark, which project it is and **New
    terminal**. It leaves with **Close project**, new in its menu. A project added on a folder inside a repository
    keeps both, as with a terminal: its panels show the repository (`root`), its terminals start in the folder, and ⌘N
    on that folder opens a terminal in it rather than a second project. The window remembers which groups were closed empty
    (`idle`), so a project emptied by moving its terminals to another one still goes: they took it along. Its place in
    the list can't come from its terminals any more, so it comes from the order of the saved groups, and `loose_at`
    says where the terminals in no group come among them (`arrange::projects`). `shown` is saved when no terminal is
    on screen, and a window whose projects are all empty starts no terminal. ⌘W on an empty project does nothing while
    another has terminals, so pressing it once too often doesn't close the window. Measured with
    `tests/bench-projects.mjs` on an M4 Pro (release builds, three alternating runs of `main` and this change, with other
    apps running): startup 0.61–1.70 s before and 0.61–1.29 s after; idle 80 MB before and 81 MB after, 0–0.1% CPU in
    both; every project open 99–104 MB before and 83–99 MB after; settled 117–125 MB before and 120–124 MB after; the
    burst took 0.57–0.94 s before and 0.91–0.95 s after. Release binary 50 KB bigger.
37. **Enter takes a suggestion** (2026-12-20, issue #71). Reported: with the list of folders open after `cd doc`,
    people press Enter, not Tab, so the command ran as typed and failed. Enter now types the highlighted entry and
    runs nothing; the next Enter runs the command. After `cd`, `pushd` and `rmdir` the first folder is highlighted as
    soon as the list opens, unless what is typed already is a folder's whole name. After other commands none is
    until ↓ picks one, so Enter still runs `cargo test` beside a `tests` folder and `git add .` beside `.git`. Tab
    types the highlighted entry, or the first. The list's last line says which keys pick an entry ("Enter or Tab to
    pick", or "↓ or Tab to pick"), and while the scrollback is shown, which hides the list, its keys go to the shell.
    Measured with `tests/bench-projects.mjs` on an M4 Pro (release builds, three alternating runs of `main` and this
    change, while other builds and tests ran on the machine): startup 0.42–1.09 s before and 0.36–1.07 s after; idle
    80 MB in both once settled and 0–0.3% CPU in both (single readings of up to 179 MB put one run's median at 144 MB
    in each build); every project open 98–103 MB before and 86–108 MB after; settled 111–117 MB before and 102–117 MB
    after; the burst took 0.91–1.04 s before and 0.49–1.03 s after. Release binary 17 KB bigger.
38. **Go to definition, with no language server** (2026-12-20, issue #89). Asked for: ⌘-click on a call or an import in
    the editor goes to where it is declared, which is what an IDE was still opened for while reading what an agent
    wrote. IDEs answer that with a language server for each language, and those are much of why they are heavy: a
    process each, an index of the project kept in memory and kept up to date. Tern has none. `src/definition` reads a
    file's syntax tree with the tree-sitter parser and grammars the editor already colours code with, and follows the
    name itself: to its declaration in the file (the nearest one around it); through an import to the file it names
    and on through what that file passes on (`export … from`, `export *`, `pub use`, `from x import *`); for a member,
    to the class or impl around it and what that extends. Import paths are found by each language's own rules: paths
    beside the file, `tsconfig.json` `paths` and `baseUrl`, `node_modules`; Rust's module files, `crate`, `super`, a
    workspace's crates and the ones cargo downloaded; Python's packages and dots; Go's `go.mod` and packages. In
    JavaScript, TypeScript, Rust, Python and Go. The editor component already underlines what it is told a name leads
    to while ⌘ is held, with a hand pointer; Tern tells it (`Lookups` in `editor.rs`) and takes the ⌘-click itself.
    F12 and the palette's **Go to definition** go from the cursor. What it can't find it says in a notice, and the
    cursor stays. Measured on an M4 Pro (release build): in Tern's own `workspace.rs` (4,300 lines) a lookup takes
    18–20 ms, nearly all of it reading that file; in `editor.rs` 9–11 ms, also for a name three downloaded crates pass
    on in turn; a click that looks through Tern's 38 files 32 ms. In a made-up project of 5,000 TypeScript files (59
    MB) the pointer's lookups take 1–8 ms and a click that looks through all of it 0.4 s, 1 s the first time, none
    of it on the main thread. There, 405 names pointed at and 34 clicked took Tern from 115 MB to 119 MB with three
    files open, and it was back at 0% CPU after. `tests/bench-projects.mjs` (three runs of `main` and four of this
    change, in turns): idle 80 MB and 0–0.4% CPU before, 80–96 MB and 0–0.1% after; every project open 99–104 MB and
    75–102 MB; four hidden projects printing 0.3–0.6% and 0.4–0.6%; the burst 0.54–1.01 s and 0.50–0.97 s of CPU;
    settled 112–117 MB and 108–114 MB. Release binary 259 KB bigger.
39. **Conflicts, and pulls and pushes that say what went wrong** (2026-12-20, issue #76). Reported: a file in conflict
    opened as plain text, so nothing showed which lines disagreed or whose they were; a file one side had deleted
    opened as an empty new file; and a pull or push that failed showed git's words in red with nothing to do next.
    gpui-component's diff view already reads conflict markers (`DiffFile::parse_conflicts`) and offers Accept Current,
    Incoming or Both with Undo; Tern never called it. A conflicted file now opens in a conflict tab (`src/conflict.rs`,
    `Body::Conflict` in `editor.rs`): its conflicts with both versions labelled, under a line on which branch or
    commit each side is. Choices stay in the tab until **Save** writes them, a few at a time if wanted; the file is
    staged only by **Mark as resolved**. A file a side deleted, one only a side has under that name, and one that is
    not text say so and offer **Keep file**, **Delete file**, **Use current file** or **Use incoming file**. The Git
    panel reads what is under way (a merge, rebase, cherry-pick or revert) from git's own files with each status, and
    shows it over the changes with **View conflicts**, then **Finish merge** or **Continue rebase**, and **Abort**
    (which asks). `git.rs` sorts a failed commit, pull or push by what git printed (`Failure`, `Why`): conflicts, a
    step not finished, a remote that is ahead (**Pull now**), branches that both changed, uncommitted changes in the
    way, a sign-in, a network; anything else stays in git's words. Tern's sentence comes with git's output to unfold.
    Along the way: **Commit all** used to run `git add -A` over conflicted files and commit their markers, and
    **Revert** failed on a conflicted file its own side had deleted. Measured with `tests/bench-projects.mjs` on an
    M4 Pro (release builds, five runs of `main` and seven of this change, the first five of each taken in turns; the
    benchmark has no conflict, so it measures that nothing else changed): startup 0.35–0.89 s before and 0.35–1.13 s
    after; idle 61–81 MB before, and after 57–96 MB in six runs and 158 MB in one, over the 140 MB budget (its
    readings were 158 MB for six seconds after launch, then 80: the wait of entry 34, which any build has); idle CPU
    0–0.4% and 0–0.3%; every project open 57–119 MB and 57–112 MB; four hidden projects printing 0.3–0.6% and
    0.4–0.7%; the burst 0.96–1.12 s of CPU and 0.45–1.09 s; settled 89–121 MB and 89–119 MB. Release binary 150 KB
    larger, stripped as a release is.

## Decisions and why

| Decision | Why |
| --- | --- |
| Rust + GPUI instead of Electron | One process drawn on the GPU, no bundled browser; GPUI and alacritty_terminal both run on Windows. |
| Terminals are always tabs; the one layout setting says where the projects go (left or top) | "Show terminals as" mixed two jobs in one list: switching projects and switching terminals. The list of terminals was the default but not how Tern is meant to be used, and keeping it doubled the drawing, dragging and menu code (issue #19). |
| The project setting stays under `terminalList` in `settings.json` | Renaming the key would reset everyone's folder, branch, program and tint choices. An old `"layout"` in it is ignored and dropped the next time the file is written, so older files open with no error. |
| Every command is listed once, in `src/bindings.rs`, with its default keys; the palette and Settings → Input bindings read that list | Issue #51 (keys and mouse buttons people can change). The keys were in `app.rs` and the commands again in the palette. `settings.json` keeps only what was changed, under `bindings`, so a later Tern can still change a default. There is no AI agents category, as the issue suggested: Tern has no command for agents yet. |
| A mouse button is looked up as it goes down, by a layer over each part of the window, before what is under it hears of it | Issue #51. It costs nothing while the mouse moves, and a program in a terminal that uses the mouse doesn't get a press that Tern took. Layers are tried from the part under the pointer to the whole window, so a binding for a part goes before one for anywhere; keys follow the same rule through their key context. |
| A plain click and a key typed without ⌘, ⌃ or ⌥ can't be bound (F1 and the like can) | Issue #51. Tern could not be used with them bound, nor Settings to undo it. Everything else can, with a warning where it takes something away: ⌃ keys from terminals, text editing's own keys, a right click's menus, or a shortcut macOS keeps. |
| Only five mouse buttons can be bound | GPUI passes on left, right, middle, back and forward (Mouse 4 and 5), and drops the rest. A gaming mouse's other buttons work when its own software makes them send a key. |
| alacritty_terminal as the terminal engine | A proven engine; hidden terminals keep their output but are not drawn. |
| The issue and branch rules run in GitHub Actions, the benchmark in CircleCI | The rules read pull request details: GitHub Actions sees them for pull requests from forks, free on a public repository, while CircleCI builds forks only under its older OAuth integration (the organization uses its GitHub App, so a maintainer pushes a fork's branch here to benchmark it). The benchmark needs a steady Mac: CircleCI's M4 Pro is the chip the README's numbers come from. |
| `pull_request` for the rules, not `pull_request_target` | `pull_request_target` would run the check as it is on `main`, so a pull request couldn't change it, but GitHub blocks it in public repositories by default (the first run ended in `startup_failure`, issue #17) and recommends `pull_request` for a workflow without secrets. A change to the check now shows in the pull request's diff instead. |
| The benchmark skips docs-only changes | CircleCI's free plan gives about 150 macOS minutes a month, and each run builds Tern in release mode before measuring. |
| Read a terminal's folder with `proc_pidinfo`, its program with `tcgetpgrp` | Polling `lsof` cost CPU; system calls are nearly free. |
| Look up the git branch only after a command finishes | Avoids running git while the shell is busy. |
| The Git panel fetches when Refresh is pressed or the branch changes, never on a timer | The pull and push counts are only as new as the last fetch, and IDEs fetch every few minutes; a timer would go to the network while nobody looks, against the rule that an idle Tern does nothing. A fetch never asks for a password and is stopped after 30 seconds, since a pull or push of the same repository waits for it. |
| Re-check the folder on every quiet pause, plus once after each command | Fixes a race where `cd` output arrived after the check (it flaked under CPU load). |
| Steady cursors (no blinking) | A blinking editor cursor kept about 100 MB of graphics memory. |
| Check open files for outside changes every 2 s, always | Agents and builds change files while the window is in the background. |
| Save to `state.json` in Application Support; import the Electron `workspaces.json` on first run | Workspaces carry over from the Electron version. |
| Control socket (`tern.sock`, mode 0600) accepts only "open this file" unless started with `TERN_TEST=1` | The `tern <file>` command needs it; typing, reading state and screenshots are test-only. |
| Tests keep Tern behind other apps (`TERN_TEST=1`); benchmarks keep it in front (`TERN_TEST=front`) | A test run shouldn't take the keyboard. But GPUI draws less in an app that isn't the active one, and nothing in a covered window, so a benchmark there would pass a Tern that got heavier. |
| Find the `tern` command next to the app, or by walking up to the repo | A path baked in at build time broke after the repo moved. |
| Build the app in `target/app.noindex/` | Spotlight indexed the build copy and listed Tern twice. |
| Mouse wheel: reports to programs that ask, ↑/↓ in other full-screen programs, else scrollback | What other terminals do; Claude Code's full-screen mode scrolls its own view from wheel reports. |
| Clicks, drags, releases and motion: reports to programs that ask (?1000/1002/1003), Shift-drag selects in Tern | What other terminals do. Claude Code's and Codex's full-screen modes place their cursor, select and scroll from these reports; Shift is the usual way past them. A drag past the terminal's edge is reported on its first or last row. |
| A drag is followed over the whole window, not only over the terminal | GPUI calls an element's move and release handlers only while the pointer is over it, so a selection stopped at the edge and a release outside was missed. The terminal listens at window level while it paints. |
| A selection held past the top or bottom scrolls every 50 ms, faster the further past | Selecting more than a screen needed it; the pointer often rests past the edge without moving. |
| One search box for file names and text in files | Covers both "find a file" and "find where this is used" without a second panel. |
| Search with the `ignore` crate's parallel walker, skipping gitignored, binary and >1 MB files; 200 names, 1,000 lines | Same rules as ripgrep. Single-threaded on GPUI's background executor took 34 s cold on a 21,000-file folder; parallel takes under 1 s warm. |
| A dropped path is typed backslash-escaped, as a paste | Matches Terminal.app, so shells read it; as a paste, Claude Code attaches dropped images. |
| New items: header buttons create in the selected folder (or next to the selected file, or in the project with nothing selected), right-click creates in that folder; a name may contain folders | Few controls; `src/new.ts` covers nested folders without extra steps. The header's buttons first always created in the project; asked for (2026-12-10): with a subfolder selected, they should create there. The file last clicked or opened is the selected one, as in VS Code, and a click on the empty part of the list selects nothing. The buttons' tooltips name the folder. |
| Files from Finder dropped on a terminal are typed as paths; dropped on the title bar, the tab bar or the editor they open in the editor | Asked for (2026-12-10): a text file dropped on Tern should open. Asked where, the user chose to keep dropping on a terminal as it was (Claude Code takes dropped files that way) and to open what is dropped on the top of the window. The editor takes drops too. Folders dropped there were left alone until issue #36; now a folder is shown as a project, as on the Dock icon, so a place that lights up always does something. |
| Dropped on the Dock icon, a file opens in the workspace in front and a folder is shown as a project there; with no workspace open, the folder, or the file's repository, opens as one | Issue #36. The same rules as a drop on the title bar, through the same function, so `open -a Tern` and Finder's Open With follow them too. macOS hands Tern the files before its windows exist when they are what starts it, so they wait in a channel until the last session's windows are back; nothing runs until something is dropped. |
| Tern's Info.plist claims only `public.data`, `public.text` and `public.folder`, at rank Alternate | The Dock refuses a drop on an app that claims no document types. Alternate alone doesn't keep Tern from becoming a default app: measured on macOS 27, an app that is the only one to claim a type becomes its default even at that rank. TextEdit and Finder claim text and folders on every Mac, and `public.data` is a wildcard that makes no default, so no file opens in Tern unless asked. macOS leaves a wildcard claim out of Open With, which is why text is claimed by name; a file macOS does not know as text (`.rs`, `.toml`) still opens from the Dock icon, but is not offered there. |
| Every place that takes files from Finder lights up the same way: a tint and an edge in the accent, laid over it | Issue #36: the title bar only faded a little, the tab bar changed by a shade and the editor not at all. A background would be hidden by what the place shows, so it is one element on top (`ui::drop_light`), there only while something is dragged. |
| A new text file is untitled until saved: ⌘S asks where, closing it with text asks first | Asked for (2026-12-10): somewhere to paste text and read it, as other editors have. Asked whether it should outlive Tern, the user chose "like a new file in other IDEs". It lives in the project's editor, is not written to `state.json`, and counts as unsaved when Tern or the window closes. Saved, it becomes that file, coloured for its name. |
| A click in the Files panel shows a file in one preview tab that the next click replaces; a double-click, an edit or a save makes it a normal tab | Asked for (issue #41): every file looked at left a tab and its text in memory. After clicking through 20 files of 0.65 MB, debug builds read 555–576 MB with 20 tabs before and 75–123 MB with one after. Which tab is the preview is a flag that one function sets, in place of the last one, so a project never has two; tabs that move to another project arrive as normal ones for the same reason. An edit clears it in the step that marks the file unsaved, and text still being composed (an accent, Japanese), which the editor doesn't report yet, is looked for before a tab is replaced. Opening a file any other way (`tern`, ⌘P, ⌘-click, a drop, the Git panel, a new file) is asking for that file, so it gets a normal tab. |
| An italic tab name means a preview, so diffs' names are upright | Diffs were in italic before there were previews. They already say "changes", "staged" or the commit beside the name. |
| A picture's memory goes with its tab | GPUI keeps every image it has drawn until the app quits, so closing or replacing a picture's tab freed nothing. Each tab now owns its picture's cache. After clicking through eight screenshots of 2800×1762, debug builds read 261 MB before and 130 MB after, as much as for one. |
| What runs in a project is drawn in that project's colour, not the accent | Reported (2026-12-10): with a red project shown, a blue project's row turned red too, because its running program was drawn in the accent, which is the shown project's colour. The accent stays for what belongs to the shown project only (the cursor, the active marker). |
| History lists every branch, remote branch and tag (not the stash), 300 commits at a time | "See all the commits and branches"; 300 reads in about 0.2 s on a repository with 2,500 commits. |
| One list/tree choice for Changes and a commit's files in History | Issue #39 asked for the same toggle in both. One button in the header, shown on both tabs, is one fewer setting to save and to explain; folders closed in a commit are kept apart, because a commit's folders are not Changes' folders. |
| Graph lanes are kept in place (no shifting) and freed slots reused; past 10 lanes they share the last, drawn faint | A real repository needed 38 lanes; folding keeps every commit's dot without a graph wider than the panel. |
| Each history row is as wide as its own lanes | A fixed width set by the widest row pushed most commit messages far right. |
| A remote branch label is left out when its local branch is on the same commit | Two labels for one branch crowded out the message; ahead/behind already shows in the panel header. |
| Branch switching runs `git switch` (`-c … --track` for a remote branch) and shows git's message on failure | Tern does not stash or force anything; git decides, and its reason is clear enough to act on. |
| After a switch, the panels and every terminal's branch label are read again | A switch from the button is not a terminal command, so nothing else would notice it. |
| A coloured terminal's whole row is tinted (16% of the colour, stronger on hover and when active) instead of a dot | The dot was easy to miss; a tint is seen at a glance and costs nothing to draw. |
| Settings in one JSON file, `settings.json` next to `state.json`, not YAML or TOML | serde_json is already in the app (no new dependency, no bigger binary) and `state.json` is JSON too. YAML would add a crate and indentation mistakes. Parsing takes microseconds, once. |
| Re-read `settings.json` only when its modification time changes: checked on the existing 2-second open-file timer, when a window comes forward, and at once when Tern saves it | No file-watcher thread and no new timer: one file-status call that rides on work already done. |
| Colours are named tokens in a table of atomics; a theme switch refills the table and redraws | A colour lookup is one load and nothing is cached per view, so switching theme costs one redraw. Colours set in `settings.json` go into the same table. |
| A menu change rewrites the whole settings file, keeping keys Tern doesn't know | The file then lists every option and its value, which documents it; plain JSON can't carry comments. |
| A settings file that isn't valid JSON is ignored (previous settings stay); other mistakes are repaired and reported | A half-typed edit never breaks the app, and the message says what to fix. |
| "Match system" follows macOS through GPUI's appearance observer; Dark and Light also set the native appearance | No polling; alerts and the file picker match the chosen theme. |
| Dim terminal text is blended a third of the way to the background (was: two-thirds brightness) | Works on a light background too. |
| Tab is bound to nothing (`NoAction`) in the `Terminal` key context | gpui-component's root binds Tab to "focus the next control", and GPUI runs key bindings before a view's key handler. A binding in the deeper `Terminal` context outranks it, so Tab reaches the shell. |
| Path suggestions read the command line from the screen, from where typing began to the cursor | Tern can't see the shell's line editor. Recording keystrokes would go wrong with history recall, Ctrl+W and the shell's own completion; the screen is always right. The start is taken at the first key typed after Enter, only when no program is in the foreground and the screen is not a full-screen program's. |
| Suggestions list only folders after `cd`, `pushd` and `rmdir`; other commands get files and folders, once a character is typed | `cd ` alone lists every folder, but a bare space after other commands (`git commit `) would pop a list every time. Flags, variables, globs and open quotes get no list. |
| The list takes Enter, Tab, ↑/↓ and Escape only while it is shown; Enter types the highlighted entry and runs the command when none is highlighted | Issue #71 (until then Enter always ran the command, and people who never press Tab ran `cd doc` as typed). When the list is closed, or hidden behind the scrollback, Tab is the shell's completion and ↑ its history. Recalling history doesn't open the list, so ↑ keeps walking history. Tab types an entry as before, the first when none is highlighted, so which key does it was not made a setting. |
| An entry is highlighted before ↑ or ↓ is pressed only after `cd`, `pushd` and `rmdir`, and only while what is typed is not a folder's whole name | There the word has to be a folder that exists, so Enter changes only a command that would have failed. After other commands the word may not be a path (`cargo test` beside `tests/`, `git add .` beside `.git/`) or may be a new name (`mv a notes` beside `notes.txt`, where the next Enter would overwrite a file), so ↓ has to pick an entry first. `cd src` typed in full (in any case, the same folder on a Mac's disk), `cd .` and `cd ` alone highlight nothing: Enter runs them. A folder typed by Enter lists its own folders with none highlighted, so the next Enter runs the command. The list's last line says which keys pick, so it shows whether Enter will. |
| A folder is read once per command line, and only when a word names it | No watcher and no timer: work happens only on a keystroke at the prompt, so idle and output-heavy terminals cost the same as before. |
| Terminals as a list or as tabs is a setting (`terminalList.layout`), the list by default | Both ways of working stay available, and nothing changes for anyone who doesn't switch. Asked whether "side by side" meant split panes or tabs, the user chose tabs on top. |
| A project is a group; the terminals in no group form one more project, named after the folder of the terminal it shows | No new saved data: the tabs layout reuses the groups already in `state.json`, so switching layouts changes only the setting, and a project made in one layout is a group in the other. That project has the same right-click menu as the others; renaming or colouring it first makes its terminals a group, since only a group keeps a name and colour. (It first shipped without a menu, and right-clicking it did nothing.) |
| ⌘N asks for a folder and adds it as a project (a group with one terminal there) at the end of the list | The left side is the list of projects, so a new one goes there. On the welcome screen, where there is no list, ⌘N opens the folder in a new window. The folder button under the list now adds a project too; a terminal in another folder is still ⇧⌘T and **File → New terminal in folder…**. |
| With tabs, ⌘1…⌘9 and ⇧⌘[ / ⇧⌘] move through the project's tabs, not the whole list | As in a browser: the numbers match the tabs on screen. |
| A project remembers the tab last shown in it; closing a tab shows the nearest tab of the same project | Switching projects returns to where you were, and closing a tab never jumps to another project. |
| A tab is named after its own folder (or the name you gave it), not after its git project | In the list, a terminal is named after its project; on tabs that gave every tab of a project the same name. |
| Git Changes is one list (or tree): staged files carry a check, and hovering a file shows revert, stage (+) and unstage (−) | Asked for: no Staged / Changes / New groups. A partly staged file shows both + and −. Clicking a file shows all its changes since the last commit, staged or not, since the list no longer says which part was clicked. |
| With nothing staged, the button reads "Commit all" and commits every change, new files too | One click for the usual case, and the label says what will happen instead of a dialog asking. |
| Commit & Push pushes to the upstream, or to `origin` (and sets it as the upstream) when there is none; git never waits for input | A push that needs a password fails with git's message instead of hanging the panel (`GIT_TERMINAL_PROMPT=0`). If the commit works and the push fails, the message box is cleared and the push error shown. |
| Revert asks first; reverting a new or added file deletes it | It can't be undone. `git restore --source=HEAD --staged --worktree` (no overlay) also removes an added file and puts a rename back. |
| A file watcher (FSEvents through `notify`, which gpui-component already builds) drives git refreshes, not only finished commands | Agents edit files while their command is still running, so "after a command finishes" never came and the panel needed the refresh button. Ignored paths are dropped on the watcher's thread (the root .gitignore, .git/info/exclude and the global excludes); inside .git only the index, HEAD and refs count. A burst is read once after 200 ms, then at most once per 800 ms more. |
| A conflict tab keeps your choices until Save, and Save never stages | Issue #76 asks that looking at a conflict change nothing. A choice written at once could not be undone (the other side's lines would be gone from the file), so the tab holds choices as unsaved work: a dot on the tab, ⌘S, a question on closing. A conflict with no choice keeps its markers when the others are saved. Save reads the file again first and writes nothing if another program changed it meanwhile. Staging is its own step, as in git: the file can be built or read before it is marked as resolved. |
| The two sides are "current" and "incoming", with a sentence on which branch or commit each is | git's "ours" and "theirs" swap in a rebase: the branch replayed onto is "ours" and your own commit is "theirs". The conflict tab and the panel say "Current change is origin/main with your commits replayed so far. Incoming change is your own commit 1a2b3c4", from what git keeps while it is stopped (`Stopped` in `git.rs`). |
| What is under way is read from git's own files (`MERGE_HEAD`, `rebase-merge/`, `CHERRY_PICK_HEAD`, `REVERT_HEAD`) with each status | A few looks at the disk and no extra git on every refresh; only a rebase asks git one thing, the name of the branch it replays onto. `REBASE_HEAD` alone proves nothing: git 2.54 leaves it behind after a rebase. A `.git` file (a linked worktree) is followed to its folder. |
| Stage all, a folder's +, and Commit leave conflicted files out; a file's own + asks while conflict markers are left in it | **Commit all** ran `git add -A` first, which marked every conflict as resolved and committed the markers. A conflict is resolved one file at a time, by the person. Commit now says how many files are left instead. |
| A failed pull or push is sorted by what git printed, and anything Tern doesn't recognize stays in git's words | Issue #76: a rejected push is not a conflict, and neither is a password or a network. git runs with `LC_ALL=C`, so its messages are the English ones matched in `git::failure`. A push rejected while a merge of the remote's commits is under way says to finish the merge, not to pull again. Tern's sentence keeps git's whole output, hints included, behind **Show git's output**. Nothing is retried, forced or stashed. |
| Continue and Abort are in the panel; skipping a commit and starting a file's conflict over are not | Finishing is the one thing left once every conflict is resolved, and giving up is the way out of a pull that went wrong; both name the step under way, and Abort asks first. `git rebase --skip` and `git checkout -m` are rarer and easy to get wrong from a button: the terminal is beside the panel. Continuing keeps git's message (`GIT_EDITOR=true`), since no editor can open from the panel. |
| A conflicted file's letter is `!` in orange, not `U` in the accent | In other editors `U` is a new file, and the pull message already said "marked !". The accent takes a project's colour, which may be the green of an added file. |
| The Git panel tells the editor when it changed the repository | Open diffs and conflicts followed only the watcher, which waits out a burst and then refreshes at most once a second: after **Abort** the panel was right at once and the open conflict a second or two late. |
| Open diffs are read again on each change and redrawn only when the diff changed | Remaking the diff view loses its scroll position, so an unchanged diff is left alone. A diff with nothing left says so. |
| The file browser, Git panel and branch button stay on the project a terminal was opened in; `cd` moves only the shell | Asked for (2026-12-05): they used to follow the shell, so `cd ..` or `cd` into another repository swapped both panels. Each terminal now saves its `project` folder in `state.json` (older files use its folder). The panels show that folder's repository, looked up when the terminal starts and again after each command. A terminal opened from a project (⌘T, a project's "New terminal", the file browser's terminal button) starts in the current folder but stays in that project. **Open terminal in folder…** and a new project start a new one. A terminal's name in the list follows its project; a tab's name follows its shell. Memory and CPU measured the same before and after. |
| The branch shown in the terminal list is the project's, not that of the folder the shell is in | Asked for (2026-12-05), right after the panels stopped following `cd`: the branch label still did. The lookup after each command now asks git about the project folder (one `git rev-parse`, as before), so `git switch` in the terminal still updates the label and `cd` no longer does. |
| Each project has its own editor, file browser, Git panel and open side panel, made the first time it is shown | Asked for (2026-12-10): a project's open files and Git panel showed up in every other project. A project is a group, as in the tabs layout's list, so the terminals in no group share one. Panes are made only when a project is first shown, and only the shown one refreshes (a hidden one catches up when shown), so projects never looked at cost nothing. Saved as `projects` in `state.json`, by group id (`""` for no group). `openFiles`, `activeFile` and `layout.panel` keep holding the shown project's, so older versions still read them, and an older file's go to the project that was shown. Changed files as a list or a tree stays one choice for every project. |
| A project's open files follow its terminals; with none left they stay with the project, and **Close project** closes them, except files with unsaved changes | Making a group of a project's terminals, ungrouping them or dropping a project's only tab on another project moves its files with the terminals, so nothing seems to vanish. Closing the last terminal used to close the project and its files (until item 36). Closing the project does now, and files with unsaved changes move to the project shown next, so no edit is lost without a prompt. |
| A file tab's menu is made when it opens and finds its tab again by its key; a tab dragged onto a terminal is the same `DraggedPath` as a row of the file browser | Issue #37. The tabs are drawn on every frame, so a tab carries only its path for the drag and its place for the menu. Tabs can close while the menu is open, so an item looks for the tab it was opened on and does nothing once that is gone. What can't work is dimmed rather than left out, so the items keep their places: a file outside the project has no relative path and no row in Files. An untitled file, or the diff of a deleted one, has no file to point to: only **Close tab**, and no drag. Whether a diff's file is there is read when the diff is, not while drawing. |
| The menu bar is rebuilt only when the recent workspaces it lists change | Found while profiling project switches: a save rebuilt it every time, about 3 ms each on macOS 27, and a save follows every switch of terminal, finished command and opened file. Settings that the menus show rebuild it themselves, as before. The store says what a save changed (`Put::Relisted` for a workspace added, renamed or opened), so nothing is compared or sorted to find out. |
| The shown project's pane is a field of the window; the other projects' panes are kept in a map beside it | A pane looked up by project may be missing, and then the code can only panic: a release build aborts on a panic, and every terminal ends with it. As a field there is always one, and switching projects swaps it with the one kept for that project. |
| A window with no terminal left keeps what it shows for the terminal opened in it next, and over a restart | Its pane is still on screen and may hold files being read. Otherwise closing the last tab of the last project and opening a terminal again would close them, as that terminal starts another project. Saved, they are the legacy `openFiles`, which a file with no `projects` gives to the first terminal. |
| An older `state.json` is given its `projects` when it is read, not when a workspace is saved | Both went through `normalize`, where a workspace seen between two steps of a change (its shown project just closed) could have its files given to the wrong project. Reading is the only time a file can be an older one. |
| Clippy reports nothing; two drawing helpers with eight arguments are allowed by name | 32 of its 33 warnings were in older code, nearly all style (nested `if`s, unit `let`s). Kept at none so a new warning is seen. `build_frame` and `dir_row` take one argument more than its limit and are each called from one place: a struct for them would be built only to be taken apart. |
| Sections: named headings in the tabs layout's list that hold projects | Asked whether "group" meant merging projects into one or sections of projects, the user chose sections. Saved as `sections` in `state.json`, with each group naming its `section`; a section with no projects left is removed. Made from a project's menu (**Move to section → New section…**); the list layout doesn't show them. |
| Dragging moves terminals in the saved list; projects and sections are then kept together where each first appears | The order of terminals in `state.json` is the list's order, so nothing else had to be saved and both layouts read the same list (`src/arrange.rs`, unit-tested). Projects kept with no terminal (item 36) take their place from the order of the groups. A project dropped next to another joins that one's section; dropped on a section, it goes in at the end. |
| Where a drag lands is worked out in one listener per list, from the rows' places as last drawn | One place decides before / after / into for every kind of row, and a row needs no drop code of its own. A line marks before or after, a tint marks into, and the dragged label sits beside the pointer so it doesn't cover the line. The tests read the same places to drag real rows. |
| Updates come from the repository's GitHub releases, fetched with `curl`; downloads are checked with `shasum`, unpacked with `ditto` and checked with `codesign` | Every Mac has these programs, so Tern needs no HTTP or zip library and the binary grew 80 KB. The repository is public, so no token is needed; `TERN_UPDATE_URL` points the updater elsewhere (the tests use a release on disk). A development build, not running from a Tern.app, doesn't check. |
| Check a few seconds after start and every hour (every six until issue #68); say nothing unless there is a new version; never update without a click | One small request per check, well inside GitHub's limit for unauthenticated clients (60 an hour for an address, which an office shares). Offline or a failed check stays quiet and is tried again after ten minutes; Settings → Updates says how the last one went. A check you ask for says "up to date" or what went wrong. "Later" hides that version until you check again. |
| An update replaces the app only after its checksum, bundle identifier, version and signature match, then swaps it in with two renames | The new app is unpacked next to the old one (same disk), so the swap can't leave a half-copied app; if the second rename fails, the old app is put back. A wrong download leaves the installed app untouched. |
| Restart quits Tern and a small shell waits for it to exit, then opens the new app | The usual quit path runs first, so unsaved files are asked about and workspaces are saved; when programs are running in terminals, Tern asks before stopping them. Terminals reopen in their folders. |
| Releases are built for Apple silicon only and signed ad hoc; teammates install with `curl … \| sh` | The machine this was built on runs macOS 27, which runs only on Apple silicon, and an Intel build would double build time and download size. Files curl downloads aren't quarantined, so macOS opens the app without the warning an unsigned browser download gets. A Developer ID and notarization would remove that warning for browser downloads. |
| A release is made by pushing a version tag; CI builds and publishes it, and refuses a tag that doesn't match `Cargo.toml` | Builds come from a clean machine rather than a laptop, the zip and its checksum are always published together, and the version the app reports is the one in the release. |
| A project's colour stands in for the accent by rewriting the accent's four entries in the colour table as each window starts drawing | Asked whether it would cost performance: colours are read from that table only while drawing, so this is four stores a frame and no extra redraw (switching project already redraws). Each window draws on its own, so two windows showing different projects each get their own colour; the welcome window puts the theme's amber back. Hover and pressed shades are mixed from the colour; text on it stays the theme's. |
| The component library's accent (the editor's caret, switches, buttons) follows the window in front | Its colours are one set for the whole app and changing them notifies its observers, so it is changed only when the shown project or the front window changes, never per frame. |
| The editor comparison counts everything an editor starts, from a fresh profile, without Claude Code or your own MCP servers | Fresh profiles give the editors their lowest figures and touch nobody's setup. The first run counted only processes inside each app and missed Cursor's four extension hosts per window and Antigravity's `agy` agent; a run with an empty home folder sent the editors into first-run screens with Claude Code not started. So: the real home folder, every process an editor starts counted, the three Claude Code sessions and the MCP servers from the user's own settings (`~/.cursor/mcp.json`, Antigravity's `mcp_config.json`) left out and listed apart. The editors' sockets live in their profile, so the script works in a short folder under `/tmp` (macOS caps a socket path at 103 bytes). |
| The website is one static page (in `site/` until item 35), hand-written with no framework: `index.html`, `style.css` and `main.js` | A page with its own title, description and structured data ranks where a README cannot. It was first built with a design kit (1.3 MB of it copied in); the redesign of 2026-12-07 replaced the kit with 50 KB of its own. Without JavaScript the page still reads in full: the charts show their final state. Its screenshots were taken through the test socket with a neutral prompt and a demo home folder, so no user name or private path shows. |
| The website is verified in Google Search Console as a URL-prefix property (`https://nirmitee-tech.github.io/tern/`), by the file `googlee152813d9ceb1706.html` beside the page | Only GitHub controls the DNS of `github.io`, so a Domain property can't be verified there. The file has to stay: deleting or renaming it unverifies the site. The sitemap is submitted in Search Console by hand, because Google reads `robots.txt` only at the root of `nirmitee-tech.github.io`, which this project site does not control. |
| No review stars, no FAQPage markup, and `robots.txt` and `llms.txt` kept only as files beside the page | Google's software rich result needs ratings or reviews, and Tern has none to report honestly. Google no longer shows FAQ rich results for a site like this one. Crawlers read `robots.txt` only at the root of `nirmitee-tech.github.io`, which this project site does not control, so AI crawler rules can't be set from here; `llms.txt` may sit in a subpath, and Google says it neither helps nor hurts. A custom domain would put both at a root. |
| A **Remote Access** button at the top right, marked "Soon", that only says the feature is coming (until item 34) | Asked for (2026-12-06): remote access to a workspace from another device is planned for the next update, and the button announces it now. Clicking it opens a card that says what it will do and when; nothing connects, listens or is saved (`src/remote.rs`). The card is gpui-component's popover with no state of Tern's own; memory and CPU measured the same before and after. The title bar's labelled buttons now share one style (`ui::titlebar_button`). |
| Tether stays a separate program that Tern installs with Homebrew and runs, neither bundled nor rewritten | Asked for (issue #64). Bundling it with cloudflared would add tens of MB to a small app and tie the two releases together, and its source isn't public while Tern's is; rewriting it is about 11,000 lines of Go. This way it costs Tern nothing while it runs, updates on its own, and keeps running when Tern quits. |
| Tern reads `~/.tether/run/state.json` and asks Tether's own server on this Mac (`/api/auth/state`), and reads no printed output except the link to approve a Mac, which is nowhere else | What Tether prints is for people and changes; the state file and that address are what its own `tether status` and app use. What it shows is what Tether says is running, not what was clicked: a Mac already on a Tether account stays on it when started as before. |
| `tether` is started through the login shell | Tether saves the PATH it is started with for its terminals, git and cloudflared. Started straight from an app opened in Finder, it would replace the PATH of one set up in a terminal with a bare one. |
| The Remote Access panel lies over the terminals and is tinted blue | Asked for: in from the right, about 30% of the window. Beside them it would resize every terminal, and full-screen programs such as Claude Code would draw themselves anew each time it opens. |
| Tether's state is followed only while the panel shows; otherwise one small file is read when a window comes to the front | That is enough for the green dot, which matters because the Mac can then be reached from the internet. A change made in a terminal while Tern is in front shows when the panel opens or the window is next brought to the front. |
| A quick link still asks for a login, made on the phone with a setup code | Asked for as "no sign-in": no Tether account is needed, but the link opens a shell on the Mac, so Tether never goes without a login and Tern shows its code. The code isn't in the QR code, so a photo of that alone gives nothing away. |
| Settings is a page in place of the terminals, with its sections listed on the left, not a menu | Asked for. Built from Tern's colour tokens rather than gpui-component's Settings component, so it looks like the rest of the app. The View menu keeps its theme and layout items. |
| Release build: thin LTO, stripped, abort on panic | Smaller, faster binary. |
| Keep macOS-only code in `procinfo.rs`, `control.rs` (Unix socket) and `scripts/bundle.sh` | Keeps the Windows port contained. |
| Releases are one universal app for Apple silicon and Intel Macs, not one download per kind of Mac | Asked for (issue #1, 2026-12-12), which reverses the Apple-silicon-only release above. One app means one disk image behind the website's button (a browser can't reliably tell an Intel Mac from an Apple silicon one), one zip for the updater, the install script and Homebrew, and no change to the updater, which already looks for `Tern-macos.zip`. The zip grew from 8.6 MB to 17 MB; memory doesn't change, since a Mac loads only its own half. Nothing in Tern's code needed changing for Intel. Checked under Rosetta on an Apple silicon Mac: the end-to-end tests pass, except where Tern runs `/usr/bin/git`, which can't start under Rosetta on macOS 27 because the command line tools there hold only arm64 (`libxcrun`); with an arm64 git first in `PATH`, the git tests pass too. A real Intel Mac runs macOS 26 or earlier, with Intel tools. |
| Three ways to install on a Mac: Homebrew, a disk image and the install script | Asked for (issue #2: the website's **Install Tern** button only scrolled to the install line). The website's main button now downloads `Tern.dmg`, and **Other ways to install** scrolls. The cask lives in this repository (`Casks/tern.rb`), so there is no tap repository to keep: installing takes `brew tap` with this repository's URL, then the cask's full name, since Homebrew's own `tern` is an unrelated formula. The cask installs the latest release (`version :latest`) and says Tern updates itself (`auto_updates`), so it needs no change per release. Homebrew quarantines what it downloads, and a quarantined app signed ad hoc won't open, so the cask clears the flag after installing, which matches the install script's curl. Checked with Homebrew 7.0: `brew style` passes, installing the cask trusts it without a separate `brew trust`, and without the step the installed app is quarantined. |
| The disk image is made blank, filled while mounted, then compressed | `hdiutil create -srcfolder` failed with "Resource busy" on every try on macOS 27; the three steps work there and on older macOS. |
| ⌘V with only an image on the clipboard sends Ctrl+V to a running program, and nothing at the shell's prompt | Issue #4: Claude Code and Codex take an image from the clipboard when they get Ctrl+V, and a terminal has no way to hand them an image itself. At the prompt, zsh takes Ctrl+V as "insert the next key literally", so nothing is sent there. Text on the clipboard is pasted as before (`tests/paste.mjs`). |
| ⌘V with files copied in Finder types their paths, as a drop does | Issue #33. Finder puts the file's name beside it as text, and that name was pasted: an agent found no picture there. |
| Whether ⌘V may send Ctrl+V is asked of everything in the foreground group, not of its first process | Issue #33. An agent started by a zsh script runs in a group named after the script's zsh, which looked like the shell at its prompt, so a picture was not pasted. |
| A drag from another app wakes the pointer (`ui::notice_pointer`) | Issue #33: a screenshot dropped right after typing was ignored, and the next one worked. GPUI takes nothing to be under the pointer after a key press until the mouse moves, and doesn't count files dragged in as the mouse. The tests missed it because the control socket moved the mouse before each drop; it no longer does. Ruled out by dragging real screenshots onto a test window: macOS lets Tern and the programs in it read a thumbnail's temporary file, which is still there 12 seconds later. |
| Pull (↓) and push (↑) sit beside the branch in the Git panel's header, with the counts git's status gives | Issue #6. The counts come from the last fetch: Tern doesn't fetch in the background, which would cost network and battery and could ask for a password. ↓ runs `git pull --no-edit`, so it merges or rebases as the user's own git settings say. When git won't choose (both sides changed and no `pull.rebase`), or the pull stops on conflicts, the panel says what to run next instead of git's hints. A branch with no upstream shows only ↑, which publishes it. |
| A folder's revert asks first, naming the new files it would delete | Issue #9. It reverts staged and unstaged changes with one `git restore` and deletes new files, as reverting each file does; nothing outside the folder changes. New files can't be brought back, so the question lists them (the first five) and its button reads **Revert and delete**. |
| A long branch name is cut with an ellipsis in the Git panel's header and after 36 characters on the title bar's button | Issue #8: the name ran over the panel's buttons. The whole name is in the tooltip. |
| The command palette (⇧⌘P) and quick open (⌘P) are GPUI Kit's `Command` component in an overlay of the window | Issue #7. The component already has the search field, keyboard moves and shortcut hints, so Tern adds only the list: the palette's commands are the menus' actions, so each shows its own shortcut, and a new command is one line in `palette.rs`. Quick open reads the project's file names once when it opens (git-ignored files left out, at most 50,000) and ranks them with no index kept in memory; terminals come first, marked. Escape closes even with text typed, which the component alone would only clear. |
| ⌘1…⌘9 show projects in the list on the left; the project's tabs moved to ⌥⌘1…⌥⌘9 | Issue #7 asked for projects. In the list layout a terminal in no group has a row of its own, so it counts as a project there, and ⌘N follows the rows as they read. ⇧⌘[ / ⇧⌘] still step through the tabs. |
| Format document runs the formatter the project already uses, found where the shell would find it | Tern bundles none: a project's formatter and its settings are what its team uses. The project's `node_modules/.bin` comes first, then the PATH of the user's login shell (read once, since an app opened from the Dock has only the system's folders on its PATH), then the usual install folders. The editor's text goes in on stdin, so unsaved edits are formatted too, and rustfmt is given the crate's edition from Cargo.toml. The result is an edit, saved with ⌘S, and it is dropped if the file changed while the formatter ran. |
| A Markdown file is shown formatted in its own tab, block by block, by GPUI Kit's TextView | Issue #45. No web view, and the renderer was in the app already. TextView can scroll a whole document, but then it measures all of it: a 1 MB change log stopped Tern for 7 s, again on every edit. So Tern lists the document's top-level blocks and gives a TextView only to those near the screen; an edit replaces the blocks that changed, so the place on screen stays. Nothing is read while the tab is hidden. |
| A Markdown file is read by a second Tern that lives for a moment (`--read-markdown`) | TextView's parser (markdown 1.0.0) panics on some small documents, such as a list with an unfinished `$$` or `<!--`. The component catches that, but a release build aborts on a panic, and every terminal goes. So the document, and each block of it, is parsed first where a panic costs nothing, and Tern says it can't show the file. Starting one takes about 10 ms and 12 MB. It also keeps memory down: parsing leaves freed blocks that macOS holds for the process, and a 100 KB file read 100 times left 230 MB of them. `panic = "unwind"` would only solve the first, with a bigger binary. Blocks nested past 64 levels are refused too: drawing them overflows the stack. |
| Pictures in a Markdown file come only from files, and GIFs show as links | GPUI would fetch a picture on the web as the document is drawn, which tells its server; it becomes a link with the picture's description. A GIF would redraw all the time. A picture is decoded when it comes near the screen and freed when it leaves: a screenshot takes 40 MB, half of it on the GPU, and GPUI's own cache never lets go. Its image cache element doesn't help: it doesn't reach the rows of a list. |
| The list on the left collapses to a strip of squares, one per project, rather than disappearing | Asked for (2026-12-12): a first version hid the list entirely, and the user wanted projects still one click away, as avatars. Each square shows the project's initials in its colour (a project with none gets one picked from its name, so it stays the same), the shown one filled and marked at the edge, with a count when it has several terminals. The squares follow the same entries as ⌘1…⌘9 (`rail_entries`), so a terminal in no group gets its own square in the list layout. ⌃⌘S is the shortcut macOS apps use for a sidebar (⌘B was already Files). The strip keeps new terminal and settings, with the update dot, at its bottom. Saved per workspace as `railCollapsed`. |
| What an agent is doing is what it says itself, in the Program Status Protocol (OSC 7501, https://www.superlogical.com/rex/docs/build/program-status), not read from its title, output or process | Issue #46. Titles were the first plan, and recordings of Claude Code 2.1.347 and Codex 0.177.4 ruled them out: Claude Code's title is the same while it waits for an approval as while it is idle, and Codex's spins while it starts, before any prompt. Both send OSC 7501, Claude Code (since 2.1.295) only to a terminal that answers its query. alacritty_terminal drops the sequence, so `ReportingPty` (`src/terminal/status.rs`) looks for it in each read from the pty: one `memmem` search, no copy, no thread or timer. On a 300,000-line burst that is 1 to 2.4 ms; the burst took 0.187 s of CPU with it and 0.186 s without, 0.228 s and 0.227 s with colours on every line (development build, medians of twelve). Working and waiting go when the program in front ends or changes, so one that is killed leaves neither; finished and failed stay until the terminal is looked at, also after the program has ended, as the protocol asks. A program that says nothing, such as an older Claude Code, shows nothing. |
| A working agent's dot doesn't move | Issue #46 asked for a pulse. Each step of one draws the whole window again. Measured with two agents working and the window in front, 30 s a run, development build: still, 0.03% CPU and 79 to 98 MB (five runs); a pulse of one step a second, 0.75 to 1.35% and 183 to 202 MB for as long as an agent works (four runs); a smooth one, 38% (one run). |
| Links in a terminal are looked for only under the pointer, and only while ⌘ is held | Issue #40. Marking every link on screen would mean reading the whole screen and asking the disk about every word on each redraw, while an agent prints. With ⌘ up a moving pointer costs one comparison; with ⌘ down a lookup is made when the pointer enters another cell, and again for each frame drawn meanwhile, so new output or a scroll can't leave an underline behind. A lookup took 4–70 µs on ordinary lines and 0.24 ms on one wrapped over 80 rows (`src/terminal/links.rs`, debug build). Rows the terminal wrapped are joined; lines a program broke itself (Claude Code wraps its own text) are not, since guessing would join lines that only look alike. |
| A path is a link only when it exists, looked for in the terminal's folder, then the project's | Issue #40. It keeps "and/or" and "v0.5.1" from looking like links, and agents often print paths from the repository's top folder whatever folder they run in. A ⌘-click on what is clearly a path but isn't there says so. Under ssh or mosh no path opens, since it names a file on the other computer. |
| Whether a path exists is asked in the background, one path at a time in each terminal | Issue #57. It was asked on the main thread, for each cell the pointer entered with ⌘ held and each frame drawn, so a network drive that stopped answering held up every window. One at a time, or a pointer moved along such a path would leave a thread waiting for each cell. The last answer is kept while ⌘ is held. Addresses and plain words need no disk and are answered at once. A ⌘-click asks on its own, and says so when there is no answer after 10 seconds, which a disk that was asleep doesn't take. `tests/links.mjs` stands in for the drive with a library that makes checks in one folder slow, since a real mount that hangs holds up Finder too. |
| A ⌘-clicked file is selected in Files only when that panel is open; a folder opens the panel | Issue #40. Opening the panel narrows the terminal and moves the text under the pointer, and the file is already shown in the editor. A folder has nowhere else to be shown. |
| Web links open in Google Chrome when it is installed, else in the default browser | Asked for (issue #40); `"openLinksIn": "system"` goes to the default browser always. Addresses come from whatever a program printed, so only `http`, `https`, `mailto` and `file` are followed, also in hyperlinks (OSC 8), and `open` gets the address as an argument after `--`, with no shell. |
| macOS's cache of freed memory is off (`MallocLargeCache=0` in the app's Info.plist) | Issue #58. macOS's allocator keeps much of what a program frees, to hand it out again, and it counts as the program's: "Malloc Large (empty)" and "Malloc Small (empty)" in `vmmap`. After pictures, big files, a Markdown preview, a diff and a search were opened and closed, Tern held 196 MB with it and 99 MB without, and the most it took was 499 and 316 MB (release build, medians of four). With a build running beside it the two ended at 131 and 114 MB, probably because macOS takes such memory back when others need it. Work that takes big blocks costs up to 5% more CPU, less than runs differ by, and idle costs no more. The allocator reads the setting before a program starts, so it is in `LSEnvironment`, and Tern takes it out of its own environment first thing, or every program in its terminals would get it. `malloc_zone_pressure_relief` gave nothing back. An allocator of Tern's own that takes blocks from 256 KB straight from the system did as well for the big ones but not for the small, with more code and a program 0.5 MB bigger. Apple doesn't document the setting: a macOS that ignores it gives the memory use of before, and `tests/memory.mjs` fails. |
| A formatted Markdown file's pictures leave memory while it isn't on screen | Issue #56. They were freed only as it was drawn or closed, so each one behind another tab, project or the Settings page kept about 40 MB a screenshot: with four open and hidden, a debug build read 272 MB before and 91 MB after. They load again when it is drawn. A picture has no size until then, so its block keeps the height it had: without that, a short document lost its place and came back at the top (`tests/memory.mjs`). |
| Go to definition reads the code's syntax and follows imports itself; no language server is run | Issue #89. A server per language (rust-analyzer, tsserver, gopls, pyright) is a process each, hundreds of MB, and work in the background whether or not anyone asks: what Tern exists to do without. The parser and grammars are in the app already for colouring, so this costs nothing until ⌘ is held over a name, keeps nothing between lookups and adds no process. What is given up is types: `user.save()` leads to a `save` Tern can find, not to the one `user` has. |
| The pointer never makes Tern look through the project; a click or the command does | The editor asks about every name the pointer crosses while ⌘ is held. Following a name through its file and imports reads a handful of files; looking through the project reads every source file in it (0.4 s for 5,000). So a name that nothing in the file brings in (a Go method on a value, a global) gets no underline, and a click on it still finds it or says it didn't. Before a file is read closely, its text is checked for the name written the way a declaration writes it (first on its line, or after `function`, `fn`, `def`, `func`…), which leaves out most files that only use it. |
| A member of something whose type isn't known leads to the nearest declaration of that name, with a note of how many more there are | Issue #89. What can be told is used first: `this` and `self` are the class or impl around them, a name that is an import is followed, `Type::name` and `Store{Name: …}` name their type. Past that it is a guess, as in editors that go by tags: the class around it, then the file, then the project by how few folders away. A list to choose from was left out: one more surface, for the case the nearest gets right most often. A name declared nowhere in its file (`console`, `Math`) is the language's own, so its members are not looked for at all. |
| ⌘-click in the editor is Tern's own, as in a terminal; Go to definition is a command with F12, in the editor only and not in the menu bar | A mouse button someone gave another command there goes first, and Settings says so before ⌘ click is given away. F12 belongs to the program in a terminal (htop, mc), and macOS runs a menu item's key wherever the keyboard is. Tern takes the click rather than leaving it to the component, which follows a name only once the pointer has moved over it with ⌘ held, never looks further than the provider it asked, and says nothing when there is nothing. |
| ⌘ pressed or let go with the pointer at rest tells the editor the pointer moved | The component looks under the pointer only as it moves, so the underline came after a nudge and stayed after ⌘ was let go. Not while a mouse button is held: a move with no button ends a drag for whatever follows one. |
| Syntax trees are walked with a cursor, never by a function calling itself, and following a name has limits | Generated code nests deeper than a thread's stack (a test reads 60,000 levels), and a stack overflow ends a release build with every terminal. A name is followed 24 steps and 64 files at most, 20,000 steps in all, and never twice through the same file for the same name: files that pass everything on to each other (`export *`) would otherwise multiply the ways to follow one. Files over 2 MB are not read: they are bundles. |
| Other tabs with unsaved changes are read as they are open for a click, and from disk while the pointer moves | A declaration is where it is in the tab, not where it was when the file was last saved. The component asks for the underline from inside its own update, where other tabs can't be read, so the pointer goes by the disk; a click with such a tab open asks again. |
| `tree-sitter` and `lsp-types` are named in Cargo.toml | gpui-component builds both already and hands out the grammars, so naming them adds no crate and changes no feature (`cargo tree` lists the same packages). They have to stay the versions it uses. |
| Windows: the Chocolatey package is written but not published | Asked for, with Windows marked "coming soon" on the website and in the README: Tern doesn't build for Windows yet (issue #5), so there is nothing to install. `packaging/chocolatey` expects a release file `Tern-windows-x64.zip` with `Tern.exe` in it. |
| Changes builds only the rows on screen, with an element of Tern's own (`ui::Rows`) rather than `uniform_list` | Issue #88. Every changed file had a row, built and laid out again for each frame the window drew, and a terminal draws a frame for each line it prints and each key it echoes. One frame, release build: 20 ms with 2,000 changed files and 63 ms with 6,000 (71 ms as a tree), against 0.4 to 0.7 ms with no changes or the panel closed. A terminal printing a line every 20 ms then took 70% of a core with 2,000 files listed and all of one with 6,000, and the main thread answered after 17 and 49 ms. Now a frame is 0.4 to 0.9 ms whatever the count (25 rows built of 6,000), and that terminal takes 9 to 10% with the main thread answering in 0.1 ms. `uniform_list` builds visible rows too, but scrolls by itself: here "Changes" and its count scroll with the rows, and in a workspace each repository's rows sit under its commit box in one panel that scrolls them all. `Rows` is as tall as all its rows and builds those inside what the scrolling element around it shows (GPUI's content mask), so both stay as they were. What a frame used to work out is now kept: `git::status` gives the files in path order, the folder tree is built when the status, the view or a folder changes, and a folder's files (one run of the ordered list) are looked up when its button is clicked. |
| Voice: ⌥⌘R reads aloud and ⌥⌘V dictates, the same whatever runs in the terminal | Issue #99. Reading runs macOS's `say`, one line at a time, so it can stop or pause between lines and the editor can select the line being read; it uses the voice and speed set in System Settings → Spoken Content, and adds no setting of its own. Dictation calls Apple's Speech and AVFoundation frameworks through `objc2` and `block2`, which GPUI already builds, on the Mac when its language allows; it toggles (press, talk, press) because GPUI has no key-up for a held shortcut, and types only when it stops, as a terminal can't take words back. "The last response" is the rows after the one Enter was pressed on, without the rows on screen then and the cursor's row: that drops the prompt, input boxes and status lines that CLI models draw again, with no knowledge of any one tool. Prompt marks (OSC 133) would be exact for shell commands, but CLI models don't send them. Info.plist now has `NSMicrophoneUsageDescription`: without it macOS killed any program in Tern that opened the microphone (Claude Code's `/voice` heard nothing). Nothing runs until a command is used. |

Measure memory and CPU (`node tests/measure.mjs`) before and after changes: several obvious choices measured worse.

## Problems fixed

- node-pty `posix_spawnp failed` (Electron): its spawn-helper lacked the execute bit; fixed in postinstall.
- A terminal's folder did not update after `cd`: the race above.
- Test actions were flaky in background windows: tests call the handlers directly.
- The test mouse hook crashed through re-entrant view updates: the test socket (`src/control.rs`) now dispatches
  input at window level, outside any view update.
- `tern: command not found` after the repo moved: the baked-in path above.
- Two Terns in Spotlight: the `.noindex` build folder above.
- A project's open files and Git panel showed up in other projects: the window had one editor and one set of
  panels for all of them. Each project now has its own (see above).
- Every save rebuilt the whole menu bar (about 3 ms), so switching terminals and finishing commands cost more
  than they needed to: it is rebuilt only when the recent workspaces change.
- A project's row in the list took the shown project's colour for its running program: it keeps its own now.
- A window whose last terminal was closed lost its open files, when a terminal was opened in it again and over a
  restart: they stay, for the terminal opened next (`tests/panes.mjs`).
- Scrolling in Claude Code went wrong: with `"tui": "fullscreen"` Claude Code takes the alternate screen and asks for
  mouse reports (`?1000/1002/1003/1006`). Tern did not support mouse reporting, so the wheel became ↑/↓ keys, which
  Claude Code reads as prompt-history keys. The wheel now sends wheel reports to programs that ask for them
  (`src/terminal/mouse.rs`, checked by `tests/mouse.mjs`); arrow keys remain only for programs like `less`.
- Clicking and dragging in Claude Code and Codex did nothing useful (2026-12-07): both take the alternate screen
  and ask for click, drag and motion reports (Codex 0.174 too), but Tern sent them only the wheel. A click selected
  text in Tern instead of placing the agent's cursor, and a drag selected Tern's copy of the alternate screen, which
  has no scrollback, so it could not scroll and was redrawn away while the agent answered. Clicks, drags, releases
  and motion now go to programs that ask for them. Checked by `tests/mouse.mjs`, and by hand in Claude Code 2.1.337
  and Codex 0.174: a click in the prompt moves the cursor there, a drag selects in Claude Code's view.
- A selection could not be dragged past the edge of a terminal, in any program: the drag stopped at the edge, never
  scrolled, and a release outside the terminal was missed. Drags are now followed over the whole window, and a
  selection held past the top or bottom scrolls the scrollback (`tests/mouse.mjs`).

- The drag test failed about one run in four: a test window behind other windows had not drawn its latest
  state, and GPUI hit-tests the pointer against the last drawn frame. The test socket now draws the window before
  sending pointer or key input and before screenshots.

- Tab did nothing in a terminal, so the shell's completion never ran: gpui-component's root binds Tab to moving
  focus, and GPUI dispatches key bindings before the terminal's key handler. Tab and Shift+Tab are now bound to
  `NoAction` in the `Terminal` context (`src/app.rs`), checked by `tests/complete.mjs`.

- In full screen the title bar started with an empty gap (issue #21): gpui-component's `TitleBar` always keeps 80
  points on the left for the close, minimize and zoom buttons, which macOS hides in full screen. In full screen the
  workspace's title bar pads by 9 instead, so the sidebar button sits over the collapsed project list
  (`tests/fullscreen.mjs`).

- The welcome window stayed open after a recent workspace was clicked in it (issue #27), and ⌘W, ⇧⌘W and Close
  window in the menu closed nothing: each asked to remove the window from inside that window's own click or key
  handling, where GPUI can't update it, and the error was dropped. Tern stopped listing the window but it stayed
  on screen. `close_window` now removes it once the event is handled (`cx.defer`). `tests/welcome.mjs` counts
  the windows GPUI has open, not Tern's list of them.

- Caps Lock typed lower case in a terminal (issue #30), on every Mac, not only Intel ones: GPUI's macOS keystroke
  works out the character a key types from Shift and Option only, and the terminal sends that character. The
  editor wasn't affected because it gets its text from macOS. The terminal now capitalises a single letter while
  `window.capslock()` is on, without Control or ⌘ (`src/terminal/keys.rs`); Shift doesn't undo it, as elsewhere
  on a Mac (`tests/smoke.mjs`).

- Restart after an update did nothing when a program was running in a terminal or a file was unsaved (issue #34),
  and ⌘Q did nothing with a file unsaved: the question they ask was put to the window through its handle, from
  inside that window's own click or key handling, where GPUI can't update it again, and the error was dropped. The
  questions are now asked once the event is handled (`cx.defer`). The test socket's `Restart` skipped the click, so
  it never showed; in tests, questions are now drawn in the window and answered through the socket
  (`tests/update.mjs`).

- The card that offers a new version rarely showed in a Tern left open (issue #68). Checks were six hours apart, and
  GPUI's timers count `mach_absolute_time`, which stands still while the Mac sleeps, so on a laptop the next one could
  be most of a day away; a check that failed (no Wi-Fi yet after login, GitHub's limit for a shared address) was
  dropped and waited as long again. Tern now keeps when the next check is due by the clock, and looks at it when the
  Mac wakes (`cx.on_system_wake`), so nothing polls. The card was also only in the full list on the left: with the
  projects collapsed to squares or on top there was just the dot on the settings button. There it now floats at the
  bottom right, where notices show and where it covers the least of a terminal (`tests/update.mjs`).

- Closing a file with unsaved changes could close a diff of the same file instead and leave the file open, when the
  diff's tab came first: the answer to "Save changes?" looked the tab up by its path, which both have. For the same
  reason **Replace**, when another program had changed the file, wrote nothing. Both now look it up by the tab's key
  (`tests/filetabs.mjs`).
- Saving a new file over one open with unsaved changes in another tab closed that tab and lost them (issue #54):
  the save dialog asks about the file on disk, not about the tab. Tern asks before it writes.
- One file has two tabs when two projects with different unsaved edits to it are joined, and the key they share found
  the first: closing or saving the second threw away or wrote the first's edits, and its menu acted on the first
  (issue #55). Each tab now has an id, which questions and menus look it up by; the key only says what a tab shows
  (`tests/filetabs.mjs`).
- Closing a project's last terminal closed the project (issue #74): see item 36 (`tests/empty-project.mjs`).
- With thousands of changed files and the Git panel open, typing in the terminal lagged and the panel was slow to
  scroll, stage and refresh (issue #88): the list built a row for every file on every frame. It builds the rows on
  screen; see "Changes builds only the rows on screen" above (`tests/git-many-changes.mjs`). Staged or not made no
  difference, and neither did the files themselves: with the panel closed, or on Files, nothing was slow.

## Left out on purpose

- Tern's open terminals on the phone: Tether runs terminals of its own. Handing it Tern's projects needs a way in on
  Tether's side first (issue #64).
- Search across the editor tabs on the right: declined.
- A language server, and what only one can do (types, find references, rename): see item 38.
- Go to definition into Rust's standard library, Go's module cache and Python's own library: they are outside the
  project and its lock files, and may not be on the Mac as source. A crate cargo downloaded and a package in
  `node_modules` or the project's `.venv` are followed into.
- Editing a conflict's lines in its tab, and a three-way merge editor: **Open file** edits the file with its
  markers, and the tab reads it again (issue #76 asked for the conflicts shown and resolved, not for an editor).
- The rest of what Warp does: only the four features above were wanted.

## Still open

- Windows (issue #5): reading a terminal's folder needs the shell to report it there, and the release needs a
  Windows build for the Chocolatey package in `packaging/chocolatey` to install.
- Notarization with an Apple Developer ID, so the disk image opens without **Open Anyway**.
