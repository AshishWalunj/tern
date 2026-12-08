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

## Decisions and why

| Decision | Why |
| --- | --- |
| Rust + GPUI instead of Electron | One process drawn on the GPU, no bundled browser; GPUI and alacritty_terminal both run on Windows. |
| alacritty_terminal as the terminal engine | A proven engine; hidden terminals keep their output but are not drawn. |
| Read a terminal's folder with `proc_pidinfo`, its program with `tcgetpgrp` | Polling `lsof` cost CPU; system calls are nearly free. |
| Look up the git branch only after a command finishes | Avoids running git while the shell is busy. |
| Re-check the folder on every quiet pause, plus once after each command | Fixes a race where `cd` output arrived after the check (it flaked under CPU load). |
| Steady cursors (no blinking) | A blinking editor cursor kept about 100 MB of graphics memory. |
| Check open files for outside changes every 2 s, always | Agents and builds change files while the window is in the background. |
| Save to `state.json` in Application Support; import the Electron `workspaces.json` on first run | Workspaces carry over from the Electron version. |
| Control socket (`tern.sock`, mode 0600) accepts only "open this file" unless started with `TERN_TEST=1` | The `tern <file>` command needs it; typing, reading state and screenshots are test-only. |
| Find the `tern` command next to the app, or by walking up to the repo | A path baked in at build time broke after the repo moved. |
| Build the app in `target/app.noindex/` | Spotlight indexed the build copy and listed Tern twice. |
| Mouse wheel: reports to programs that ask, ↑/↓ in other full-screen programs, else scrollback | What other terminals do; Claude Code's full-screen mode scrolls its own view from wheel reports. |
| Clicks, drags, releases and motion: reports to programs that ask (?1000/1002/1003), Shift-drag selects in Tern | What other terminals do. Claude Code's and Codex's full-screen modes place their cursor, select and scroll from these reports; Shift is the usual way past them. A drag past the terminal's edge is reported on its first or last row. |
| A drag is followed over the whole window, not only over the terminal | GPUI calls an element's move and release handlers only while the pointer is over it, so a selection stopped at the edge and a release outside was missed. The terminal listens at window level while it paints. |
| A selection held past the top or bottom scrolls every 50 ms, faster the further past | Selecting more than a screen needed it; the pointer often rests past the edge without moving. |
| One search box for file names and text in files | Covers both "find a file" and "find where this is used" without a second panel. |
| Search with the `ignore` crate's parallel walker, skipping gitignored, binary and >1 MB files; 200 names, 1,000 lines | Same rules as ripgrep. Single-threaded on GPUI's background executor took 34 s cold on a 21,000-file folder; parallel takes under 1 s warm. |
| A dropped path is typed backslash-escaped, as a paste | Matches Terminal.app, so shells read it; as a paste, Claude Code attaches dropped images. |
| New items: header buttons create in the project, right-click creates in that folder; a name may contain folders | Few controls; `src/new.ts` covers nested folders without extra steps. |
| History lists every branch, remote branch and tag (not the stash), 300 commits at a time | "See all the commits and branches"; 300 reads in about 0.2 s on a repository with 2,500 commits. |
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
| The list takes Tab, ↑/↓ and Escape only while it is open; Enter always runs the command | When the list is closed, Tab is the shell's completion and ↑ its history. Recalling history doesn't open the list, so ↑ keeps walking history. |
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
| Open diffs are read again on each change and redrawn only when the diff changed | Remaking the diff view loses its scroll position, so an unchanged diff is left alone. A diff with nothing left says so. |
| The file browser, Git panel and branch button stay on the project a terminal was opened in; `cd` moves only the shell | Asked for (2026-12-05): they used to follow the shell, so `cd ..` or `cd` into another repository swapped both panels. Each terminal now saves its `project` folder in `state.json` (older files use its folder). The panels show that folder's repository, looked up when the terminal starts and again after each command. A terminal opened from a project (⌘T, a project's "New terminal", the file browser's terminal button) starts in the current folder but stays in that project. **Open terminal in folder…** and a new project start a new one. A terminal's name in the list follows its project; a tab's name follows its shell. Memory and CPU measured the same before and after. |
| The branch shown in the terminal list is the project's, not that of the folder the shell is in | Asked for (2026-12-05), right after the panels stopped following `cd`: the branch label still did. The lookup after each command now asks git about the project folder (one `git rev-parse`, as before), so `git switch` in the terminal still updates the label and `cd` no longer does. |
| Sections: named headings in the tabs layout's list that hold projects | Asked whether "group" meant merging projects into one or sections of projects, the user chose sections. Saved as `sections` in `state.json`, with each group naming its `section`; a section with no projects left is removed, as an empty group is. Made from a project's menu (**Move to section → New section…**); the list layout doesn't show them. |
| Dragging moves terminals in the saved list; projects and sections are then kept together where each first appears | The order of terminals in `state.json` stays the only record of order, so nothing else had to be saved and both layouts read the same list (`src/arrange.rs`, unit-tested). A project dropped next to another joins that one's section; dropped on a section, it goes in at the end. |
| Where a drag lands is worked out in one listener per list, from the rows' places as last drawn | One place decides before / after / into for every kind of row, and a row needs no drop code of its own. A line marks before or after, a tint marks into, and the dragged label sits beside the pointer so it doesn't cover the line. The tests read the same places to drag real rows. |
| Updates come from the repository's GitHub releases, fetched with `curl`; downloads are checked with `shasum`, unpacked with `ditto` and checked with `codesign` | Every Mac has these programs, so Tern needs no HTTP or zip library and the binary grew 80 KB. The repository is public, so no token is needed; `TERN_UPDATE_URL` points the updater elsewhere (the tests use a release on disk). A development build, not running from a Tern.app, doesn't check. |
| Check a few seconds after start and every six hours; say nothing unless there is a new version; never update without a click | One small request per check, well inside GitHub's limit for unauthenticated clients. Offline or a failed check stays quiet and is tried again next time; a check you ask for says "up to date" or what went wrong. "Later" hides that version until you check again. |
| An update replaces the app only after its checksum, bundle identifier, version and signature match, then swaps it in with two renames | The new app is unpacked next to the old one (same disk), so the swap can't leave a half-copied app; if the second rename fails, the old app is put back. A wrong download leaves the installed app untouched. |
| Restart quits Tern and a small shell waits for it to exit, then opens the new app | The usual quit path runs first, so unsaved files are asked about and workspaces are saved; when programs are running in terminals, Tern asks before stopping them. Terminals reopen in their folders. |
| Releases are built for Apple silicon only and signed ad hoc; teammates install with `curl … \| sh` | The machine this was built on runs macOS 27, which runs only on Apple silicon, and an Intel build would double build time and download size. Files curl downloads aren't quarantined, so macOS opens the app without the warning an unsigned browser download gets. A Developer ID and notarization would remove that warning for browser downloads. |
| A release is made by pushing a version tag; CI builds and publishes it, and refuses a tag that doesn't match `Cargo.toml` | Builds come from a clean machine rather than a laptop, the zip and its checksum are always published together, and the version the app reports is the one in the release. |
| A project's colour stands in for the accent by rewriting the accent's four entries in the colour table as each window starts drawing | Asked whether it would cost performance: colours are read from that table only while drawing, so this is four stores a frame and no extra redraw (switching project already redraws). Each window draws on its own, so two windows showing different projects each get their own colour; the welcome window puts the theme's amber back. Hover and pressed shades are mixed from the colour; text on it stays the theme's. |
| The component library's accent (the editor's caret, switches, buttons) follows the window in front | Its colours are one set for the whole app and changing them notifies its observers, so it is changed only when the shown project or the front window changes, never per frame. |
| The editor comparison counts everything an editor starts, from a fresh profile, without Claude Code or your own MCP servers | Fresh profiles give the editors their lowest figures and touch nobody's setup. The first run counted only processes inside each app and missed Cursor's four extension hosts per window and Antigravity's `agy` agent; a run with an empty home folder sent the editors into first-run screens with Claude Code not started. So: the real home folder, every process an editor starts counted, the three Claude Code sessions and the MCP servers from the user's own settings (`~/.cursor/mcp.json`, Antigravity's `mcp_config.json`) left out and listed apart. The editors' sockets live in their profile, so the script works in a short folder under `/tmp` (macOS caps a socket path at 103 bytes). |
| The website is one static page in `site/`, hand-written with no framework: `index.html`, `style.css` and `main.js` | A page with its own title, description and structured data ranks where a README cannot. It was first built with a design kit (1.3 MB of it copied in); the redesign of 2026-12-07 replaced the kit with 50 KB of its own. Without JavaScript the page still reads in full: the charts show their final state. Its screenshots were taken through the test socket with a neutral prompt and a demo home folder, so no user name or private path shows. |
| The website is verified in Google Search Console as a URL-prefix property (`https://nirmitee-tech.github.io/tern/`), by the file `site/googlee152813d9ceb1706.html` | Only GitHub controls the DNS of `github.io`, so a Domain property can't be verified there. The file has to stay: deleting or renaming it unverifies the site. The sitemap is submitted in Search Console by hand, because Google reads `robots.txt` only at the root of `nirmitee-tech.github.io`, which this project site does not control. |
| No review stars, no FAQPage markup, and `robots.txt` and `llms.txt` kept only as files in `site/` | Google's software rich result needs ratings or reviews, and Tern has none to report honestly. Google no longer shows FAQ rich results for a site like this one. Crawlers read `robots.txt` only at the root of `nirmitee-tech.github.io`, which this project site does not control, so AI crawler rules can't be set from here; `llms.txt` may sit in a subpath, and Google says it neither helps nor hurts. A custom domain would put both at a root. |
| A **Remote Access** button at the top right, marked "Soon", that only says the feature is coming | Asked for (2026-12-06): remote access to a workspace from another device is planned for the next update, and the button announces it now. Clicking it opens a card that says what it will do and when; nothing connects, listens or is saved (`src/remote.rs`). The card is gpui-component's popover with no state of Tern's own; memory and CPU measured the same before and after. The title bar's labelled buttons now share one style (`ui::titlebar_button`). |
| Settings is a page in place of the terminals, with its sections listed on the left, not a menu | Asked for. Built from Tern's colour tokens rather than gpui-component's Settings component, so it looks like the rest of the app. The View menu keeps its theme and layout items. |
| Release build: thin LTO, stripped, abort on panic | Smaller, faster binary. |
| Keep macOS-only code in `procinfo.rs`, `control.rs` (Unix socket) and `scripts/bundle.sh` | Keeps the Windows port contained. |
| A VS Code / Cursor `.code-workspace` imports as a section named after the file, one project per folder (2026-12-08) | Asked for: most people come to Tern from an IDE with multi-root workspaces already set up. A section keeps one workspace's projects together, so several imported workspaces can share a window; from a workspace window the import adds to that window, from the welcome screen it opens a new one. The folders' names from the file are kept. The file's `settings` (search excludes, language paths) are ignored: Tern has no equivalent. VS Code writes JSON with comments and trailing commas, so those are stripped by a few lines in `store.rs` rather than a new dependency. Folders that no longer exist are left out. |
| The list layout shows section headings too, with the sections' projects indented under a guide line | Sections had only been drawn in the "tabs" layout, so in the default layout a section's projects looked like loose ones. Section headings are larger and brighter than project rows so they read as the parent. |

Measure memory and CPU (`node tests/measure.mjs`) before and after changes: several obvious choices measured worse.

## Problems fixed

- node-pty `posix_spawnp failed` (Electron): its spawn-helper lacked the execute bit; fixed in postinstall.
- A terminal's folder did not update after `cd`: the race above.
- Test actions were flaky in background windows: tests call the handlers directly.
- The test mouse hook crashed through re-entrant view updates: the test socket (`src/control.rs`) now dispatches
  input at window level, outside any view update.
- `tern: command not found` after the repo moved: the baked-in path above.
- Two Terns in Spotlight: the `.noindex` build folder above.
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

## Left out on purpose

- Search across the editor tabs on the right: declined.
- The rest of what Warp does: only the four features above were wanted.

## Still open

- Windows: reading a terminal's folder needs the shell to report it there, and the app needs a Windows package.
