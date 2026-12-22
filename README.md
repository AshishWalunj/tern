<p align="center">
  <img src="assets/icon.png" width="96" alt="Tern icon">
</p>

<h1 align="center">Tern: a lightweight terminal for AI coding agents</h1>

<p align="center">
  <b>Replace your IDE with your terminal.</b><br>
  Run Claude Code, Codex or aider in a terminal for each project, with the parts of an IDE you still use beside
  it: files, search, an editor, git changes, history and branches. One native macOS app: three projects take
  about 190 MB, where VS Code, Cursor and Antigravity take 2.2 to 3.6 GB. It is lighter than macOS Terminal and
  Warp too.
</p>

<p align="center">
  <a href="https://nirmitee-tech.github.io/tern/">Website</a> ·
  <a href="#install">Install</a> ·
  <a href="#what-you-get">Features</a> ·
  <a href="#tern-vs-vs-code-cursor-and-antigravity">Compared with VS Code, Cursor and Antigravity</a> ·
  <a href="#compared-with-other-terminals">Compared with Terminal and Warp</a> ·
  <a href="CONTRIBUTING.md">Contributing</a>
</p>

![Tern with two grouped terminals for one project, a file search with highlighted matches, a running server and an open file](docs/images/files-and-search.png)

## Why Tern

AI coding agents changed where the work happens. With Claude Code, Codex or aider writing the code, most of the
day is spent in a terminal: starting the agent, answering it, and reading the files and git changes it leaves.
That is true even inside Cursor, Antigravity or VS Code.

Those editors still bring everything else: extensions, language servers, debuggers, an AI side panel and a
browser engine for every window. Most of it comes preinstalled and goes unused, and it costs memory and CPU for
every project you open. Developers work on several projects at once, so it adds up. With three projects open,
each with Claude Code in a terminal, the editors took 2.2 to 3.6 GB of memory; Tern took 189 MB.

Tern is a terminal with only the IDE parts that still matter when an agent writes the code: every terminal in
its own project folder, a file browser and search, an editor for small changes, and git changes, history and
branches, with commit and push. The file browser and git stay on the project while the shell moves around with
`cd`. The whole app is one native process drawn on the GPU, with no bundled browser. The IDE can stay closed.

With the same work open (three projects, each in its own window with Claude Code running in a terminal),
measured on an M4 Pro:

| | Memory | CPU when idle | Processes |
| --- | --- | --- | --- |
| **Tern** | **189 MB** | **0%** | **1** |
| VS Code | 2,214 MB | 5.5% | 18 |
| Cursor | 2,955 MB | 6.1% | 28 |
| Antigravity | 3,568 MB | 6.4% | 22 |

Next to other terminals, with three terminals in one window, each running Claude Code:

| | Memory | CPU when idle | 1,000,000 lines printed | 50 lines a second |
| --- | --- | --- | --- | --- |
| **Tern** | **111 MB** | **0%** | **3.0 s** | **0.6% CPU** |
| Terminal (macOS) | 167 MB | 0.1% | 14.7 s | 10.2% CPU |
| Warp | 623 MB | 1.6% | not measured | not measured |

Warp was measured as it was already in use, with four Claude Code tabs open for 11 hours, so its figure includes
their history. How both comparisons were measured, and how to run them yourself, is under
[Memory and CPU](#memory-and-cpu).

## What you get

### Terminals

- **Projects, and their terminals as tabs.** The list on the left shows your projects, each with its folder, git
  branch and running programs; the shown project's terminals are tabs above the terminal. A terminal's folder
  follows `cd`; its project, and the branch shown, stay the ones it was opened in. ⌘N adds a folder as a project,
  ⌘T adds a tab to the project you're in, in the same folder, ⌘1 … ⌘9 pick a project and ⌥⌘1 … ⌥⌘9 its tabs.
  Right-click a project (or its **⋯**) to rename or colour it, copy its folder's path, add a terminal to it, file it
  under a section, or close its terminals. A project stays in the list when its last terminal closes, with its files
  and panel as they were and **New terminal** where the terminal was; **Close project** in the same menu takes it out.
  **Settings** (⌘, or the gear under the list) hides the lines you don't need, down to names only.
- **Projects on the left or on top.** Choose **On top** (**Settings → Projects**, or **View → Show projects**) and
  the projects move to a bar across the window under the title bar, above the tabs, the panels and the editor.
  Everything works there as in the list: sections, renaming, colours, the menus and dragging.
- **Collapse the list to squares** with the button at the left of the title bar, ⌃⌘S or **View → Sidebar**. Each
  project becomes a square with its initials in its colour, and the terminals take the room. Click a square to switch to it; the shown one is filled, and a
  number says how many terminals a project has. The same keys expand it again. Each workspace remembers it.
- **Drag to sort and group.** Drag projects up and down the list, and tabs along the tab bar. Sections are named
  headings that hold projects ("Move to section → New section…" in a project's menu): drop a project on a section to
  file it there, next to a project to put it in that project's section, and drag a section to move it with its
  projects. A tab dropped on another project moves the terminal there, and past the end of the list it becomes a
  project of its own. With the projects on top, drag them across the bar the same way.
- **Workspaces: several repositories as one.** Turn on **Open sections as workspaces** (Settings → Projects) and a
  section's name shows all its projects together, the way a multi-root workspace does in VS Code, with no
  workspace file: every terminal of its projects as a tab (each with its project's colour), every project's
  folder as a row of the file tree, and every repository as a block of the Git panel, with its own branch, pull
  and push, commit box and changes. A block's clock shows that repository on its own, at its history. The branch
  button in the title bar names the shown tab's repository, and the Git badge counts every repository's changes.
  The section's chevron still folds its projects away.
- **Project colours.** Give a project (or group) a colour and it becomes the window's accent while that project is
  shown: the cursor, the marker on the active row and tab, the Files and Git buttons, the editor's caret and buttons.
  A project with no colour uses the theme's amber. Each window follows its own project, and each project's row in the
  list keeps its own colour.
- **Each project keeps its own files and panels.** Open files, whether Files or Git is open, the file search and the
  commit message belong to the project: switching projects swaps them, and they come back with the project.
- **Tab menus and colours.** Every tab has a menu (a right-click) to rename it, copy its path, colour it (the tab is
  tinted), make its folder's terminals a project, move it to another project or close it.
- **Workspaces that save themselves.** Terminals, folders, names, groups, sections, their order, open files and layout come back when you
  reopen Tern; older workspaces are a click away in **File → Open recent**.
- **Tab completion and path suggestions.** Tab completes as your shell does. While you type an argument at the
  prompt, a list under it shows the files and folders that match, read from that folder; after `cd`, `pushd` and
  `rmdir` it lists only folders. ↑/↓ highlight an entry, Enter or Tab types it (a folder's own entries are listed
  next), Escape closes the list. After `cd` the first folder is highlighted as you type: `cd doc`, Enter, Enter takes
  you into `documents`. After other commands no entry is highlighted until you press ↓, and Enter runs the command
  as before, so `cargo test` still runs beside a `tests` folder. Programs you run (vim, Claude Code, ssh) get every
  key untouched.
- **Paths and links you can click.** Hold ⌘ over any output, Claude Code's and Codex's included, and the link under
  the pointer is underlined. ⌘-click `src/app.ts:12:5` to open the file at that line, a folder to show it in Files,
  or a web link to open it in the browser. Paths are looked for in the terminal's folder, then in the project's;
  under ssh only web links open. `tern <file>` opens a file from the shell.
- **Selecting text.** Drag a selection past the top or bottom of the terminal and it keeps scrolling while you hold
  it there; turning the wheel mid-drag grows it too. Double-click selects a word, triple-click a line.
- **Voice, with any CLI model.** ⌥⌘R reads aloud the selection, the open file from the cursor, or what a command
  or Claude Code, Codex, Gemini CLI or Aider just answered, without the boxes and marks drawn around it. ⌥⌘V
  dictates into the terminal, the editor or the palette, and never presses Enter. Both use the Mac's own voices
  and speech recognition. Programs with their own voice input, such as Claude Code's `/voice`, can use the
  microphone in Tern too.

### Files

- **Project tree** (⌘B) for the active terminal's project. Hover a folder for a button that opens a terminal there.
- **Search** across file names and the text inside files. It skips what git ignores, binary files and files over
  1 MB, and searched a folder of 21,000 files in under a second in testing.
- **New file and new folder**, from the panel header or by right-clicking a folder. The header's buttons create in
  the folder you selected last (or next to the selected file); click the empty part of the list to create in the
  project's folder again. `src/routes/tags.ts` creates the folders too.
- **Preview tab.** A click on a file or a search result shows it in one tab, its name in italic, that the next file
  takes over. Double-click the file or its tab, or edit it, and it stays.
- **Copy path** and **Show in Finder**: right-click a file or folder.
- **Drag a file onto a terminal** to type its path, escaped for the shell. Files dragged in from Finder work too.
  Dropped from Finder on the title bar, the tab bar or the editor, a file opens in the editor instead, and a folder
  becomes a project. The place that would take it lights up.
- **Drop files and folders on Tern's Dock icon** to open them the same way, also when Tern isn't running. So do
  `open -a Tern <file>` and, for folders and text files, Finder's **Open With**.

### Editor

- Syntax highlighting for common languages, search, and save (⌘S).
- **Right-click a file's tab** to show the file in Finder or in Files, copy its path (full, or relative to the project)
  or close it. Drag the tab onto a terminal to type its path.
- **A new text file** to paste into and read (**Text** in the title bar, ⌥⌘N, or **File → New text file**). It is
  untitled until you save it: ⌘S asks where, and closing it with text in it asks whether to save it first.
- Files changed on disk by another program (an agent, a formatter, a build) reload by themselves. If you have unsaved
  edits, Tern asks first.
- **Format document** (from the command palette or **File → Format document**) runs the formatter for the file's
  type on its text: rustfmt, prettier, ruff or black, gofmt, shfmt, taplo or clang-format. Tern uses the project's own
  copy (`node_modules/.bin/prettier`) or one on your shell's PATH, and says how to install it when it is missing. The
  result stays unsaved until ⌘S.
- **Go to definition**: hold ⌘ over a name or an import path and it is underlined when Tern can follow it; ⌘-click
  goes there. F12 does the same from the cursor, and so does **Go to definition** in the command palette. A call or
  an imported name leads to where it is declared, in the same file or another; an import path opens its file, in the
  tab it already has. It works in JavaScript, TypeScript, Rust, Python and Go, on the text as it is on screen, saved
  or not. Tern reads the code's syntax and follows imports itself rather than running a language server, so nothing
  is indexed and nothing runs until you ask. In exchange it knows names, not types: for `user.save()` it finds a
  `save` in the project, the nearest one first, and says when there are more. A name that nothing in the file brings
  in is looked for through the project when you click, not while the pointer only moves.
- **Markdown preview**: with a `.md` file open, run **Markdown: Open preview** from the command palette, or click the
  eye above the file, to read it formatted; the same place takes you back to the source. It follows your unsaved edits
  and changes on disk. Links open files in Tern and web pages in your browser. Pictures on the web are not downloaded:
  they show as links.

### Command palette and quick open

- **⇧⌘P** opens the command palette: type part of a command's name, move with ↑ ↓ and press Enter. It lists what
  the menus do, with their shortcuts, Format document and Go to definition.
- **⌘P** finds a file in the project by name, or a terminal by its name or folder; terminals are listed first and
  marked. Enter opens the file or shows the terminal. Escape or a click outside closes either.

### Git

![The Git panel's history: a branch graph with tags and branch labels, one commit opened to show its changed file, its diff, and the branch list](docs/images/git-history.png)

- **Changes** (⇧⌘G): every changed file in one list or folder tree, with side-by-side diffs. Hover a file to
  stage it (+), unstage it (−) or revert it (asks first). In the tree, hover a folder to stage or revert everything
  in it; reverting asks first and names any new files it would delete. Write a message and click **Commit** (⌘↵) or
  **Commit & Push**. When nothing is staged, the button reads **Commit all** and commits every change. When commits
  are waiting and nothing is left to commit, a **Push** button sends them.
- **Pull and push** beside the branch at the top of the panel: **↓ 2** pulls the two commits waiting on the remote,
  **↑ 1** pushes the one made here. The numbers are checked against the remote when you press **Refresh** and when
  you switch branches, in Tern or in a terminal; Tern never fetches on its own while idle. A branch with no remote
  branch yet gets only **↑**, which publishes it. A long branch name is cut short, with the whole name in its
  tooltip. A pull or push that fails says why in a sentence, with what git printed one click away: a push the remote
  rejects because it has commits you don't offers **Pull now**, and a sign-in or a network that failed is called
  that, never a conflict. Nothing is ever forced.
- **Conflicts**: when a merge, rebase, cherry-pick or pull stops, the panel says what is under way, marks the files
  in conflict with **!** and offers **View conflicts**. A file's conflicts open in a tab with both versions labelled
  (**Current change** and **Incoming change**, with a line on which branch or commit each one is, since a rebase
  swaps them). **Accept Current**, **Accept Incoming** or **Accept Both** for each, with **Undo**, then **Save**
  writes your choices to the file, a few at a time if you like. A file one side deleted, or one that isn't text,
  says what happened and offers the ways out (**Keep file**, **Delete file**, **Use current file**, **Use incoming
  file**). Looking changes nothing: a file is staged only by **Mark as resolved** or its **+**, which asks first if
  conflict markers are left, and **Stage all** and **Commit all** leave conflicted files alone. With nothing left
  to resolve, **Finish merge** (or **Continue rebase**) goes on; **Abort** asks, then puts the branch back.
- **Live**: changes an agent, a build or a git command in a terminal makes show up within a second in the list,
  in open diffs and in the file browser, with no refresh. Paths .gitignore leaves out (such as `target/` or
  `node_modules/`) are skipped, so a build costs nothing.
- **History**: the commits of every branch with a graph, branch and tag labels, and their age. Click a commit for
  the files it changed, as a list or a folder tree like Changes, and a file for what that commit changed in it.
- **Branch switcher** at the top right: find a branch and switch to it. A remote branch becomes a local branch that
  tracks it. If git refuses, for example because your changes would be overwritten, you see git's reason.

![The Git panel's changes as a folder tree, with an unstaged change open as a side-by-side diff](docs/images/git-changes.png)

### Made for AI agents in the terminal

- **The mouse works in Claude Code's and Codex's full-screen modes**: Tern sends the wheel, clicks, drags and pointer
  motion to programs that ask for them, as other terminals do. Click in the prompt to put the cursor there, drag to
  select in the agent's own view (it scrolls when you drag past the edge), and scroll its conversation with the
  wheel. Hold Shift to select with Tern instead.
- **Hand files to an agent by dragging them**: drop a screenshot on Claude Code to attach it.
- **Background agents cost almost nothing**: terminals you aren't looking at keep running but aren't drawn.
- **See what each project is running** at a glance in the list and on its tabs.
- **See which agents are working, and which wait for you**: a dot on each terminal's tab and one per terminal on its
  project, also for projects you aren't looking at. Blue is working, orange is waiting for an answer or approval; a
  green ring is finished and a red one failed, until you look at that terminal, even if the program has ended. Claude
  Code (2.1.295 or later) and Codex say this themselves, and so can any program or script, with the
  [Program Status Protocol](https://www.superlogical.com/rex/docs/build/program-status). One that says nothing
  shows nothing.

### Remote access

- **Open this Mac from your phone**: **Remote Access** at the top right slides in a panel with a QR code to scan.
  [Tether](https://tether.ahabyte.com/about) does the work, a separate program that gives your phone this Mac's
  projects, files and git, and new terminals. If you don't have it, **Install Tether** installs it with Homebrew.
- **Two ways to connect**: a **Quick link** needs no Tether account (Cloudflare gives your Mac a random address, a
  new one each time it starts), and a **Tether account** gives it an address that stays the same. Either way a login
  protects it: for a quick link you create one on your phone the first time, with the code the panel shows.
- **On until you stop it**, also after you quit Tern. A green dot on the button says so, because your Mac can then be
  reached from the internet. **Stop** asks first: it ends what runs in your phone's terminals.
- The terminals open in Tern stay in Tern; your phone gets its own. While your Mac sleeps, the link doesn't answer.

### Themes and settings

- **A Settings page** (⌘, or the gear under the project list) that takes the place of the terminals, with its
  sections listed on the left: theme, terminal font and text size, where the projects go and what the list shows, and
  the keys and mouse buttons for every action. Esc or **Back to terminals** returns.
- **Dark, light, or matching macOS**, from **Settings → Appearance** or **View → Theme**.
- **One settings file** for the theme, the terminal font, where the projects go and any colour you want to
  change. See [Settings](#settings).
- **Updates in the app.** Tern looks for a new release a few seconds after it starts and every hour. When there is
  one, a card at the bottom of the window offers it (and the settings button gets a dot): **Update** downloads it,
  checks it and puts it in place of the app; **Restart** then opens the new version, with your terminals back in their
  folders.
  **Tern → Check for Updates…** and **Settings → Updates** check at once.

## Install

Tern runs on macOS 13 or later, on Macs with Apple silicon and on Intel Macs: one app for both. Pick any of these
ways; they all install the same app, and Tern then updates itself (see [Themes and settings](#themes-and-settings)).

### Homebrew

```sh
brew tap nirmitee-tech/tern https://github.com/Nirmitee-tech/tern
brew install --cask nirmitee-tech/tern/tern
```

Use the full name `nirmitee-tech/tern/tern`: Homebrew's own `tern` is an unrelated package. `brew uninstall --cask
nirmitee-tech/tern/tern` removes Tern; add `--zap` to remove its settings and saved workspaces too.

### Download the app

**[Download Tern.dmg](https://github.com/Nirmitee-tech/tern/releases/latest/download/Tern.dmg)**, open it and drag
Tern onto Applications.

Tern is signed only ad hoc, not with an Apple Developer ID, so the first time you open a copy downloaded in a
browser, macOS says it can't check it. Open **System Settings → Privacy & Security**, scroll down and click **Open
Anyway** (on macOS 13 and 14, right-clicking Tern.app and choosing **Open** works too). Homebrew and the install
script below don't need this step.

### One line in Terminal

```sh
curl -fsSL https://raw.githubusercontent.com/Nirmitee-tech/tern/main/scripts/install.sh | sh
```

It downloads the latest release, checks it against its checksum, puts Tern.app in /Applications and opens it. Run
it again at any time to reinstall the latest version.

### Windows

Coming soon, with Chocolatey:

```powershell
choco install tern
```

Tern doesn't build for Windows yet, so this doesn't work today. The port is tracked in
[issue #5](https://github.com/Nirmitee-tech/tern/issues/5).

### Build from source

The first build compiles the UI framework and takes a few minutes.

```sh
xcode-select --install                            # Apple's command line tools, if you don't have them
brew install rustup && rustup default stable      # Rust, if you don't have it

git clone https://github.com/Nirmitee-tech/tern.git
cd tern
./scripts/bundle.sh --install                     # builds Tern.app and copies it to /Applications
```

Open Tern from Applications or Spotlight. A build you make yourself is signed for your Mac only, so macOS opens it
without warnings.

## Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| ⌘T | New tab in the project you're in, in the current terminal's folder |
| ⇧⌘T | New terminal in a folder you choose |
| ⌘N | Add a folder as a project |
| ⌘1 … ⌘9 | Show the project at that place in the project list |
| ⌥⌘1 … ⌥⌘9, ⇧⌘[ / ⇧⌘] | Switch between the project's tabs |
| ⇧⌘P | Command palette |
| ⌘P | Go to a file or a terminal by name |
| ⌘J | Focus the terminal |
| ⌘K | Clear the terminal |
| Enter or Tab, ↑ ↓, Escape | In the path suggestion list: type the highlighted entry (Tab: the first, when none is), move, close |
| ⌃⌘S | Collapse the project list on the left to squares, or expand it |
| ⌘B | Files |
| ⇧⌘G | Git |
| ⌘O | Open a folder as a new workspace |
| ⇧⌘N | New Tern window |
| ⌘S | Save the open file |
| F12, ⌘-click | In the editor: go to the definition of the name at the cursor, or the one clicked |
| ⌥⌘N | New text file, untitled until saved |
| ⌘W / ⇧⌘W | Close the tab / the window |
| ⌘= / ⌘- / ⌘0 | Text size bigger / smaller / reset |
| ⌘, | Settings |
| ⌘↵ | Commit (in the Git panel's message box) |

These are the keys Tern comes with. Change them, or use a mouse button, in **Settings → Input bindings**: find the
action, select what it has (or **+** to add another), then press the keys or the button. A binding can work anywhere or
only in one part of the window, such as a middle click that closes a tab in the editor's tab bar. Left, right, middle
and the two side buttons (Mouse 4 and 5) can be used, alone or with ⌘, ⌃, ⌥ or ⇧.

## Settings

Settings live in one JSON file, `~/Library/Application Support/Tern/settings.json`. Change them on the Settings
page (⌘,), or open the file from the page's **Settings file** section to edit it in Tern's editor. Changes apply when
you save, with no restart. Changing a setting on the page or from a menu rewrites the file with every option at its
current value, so the file always shows what you can set.

```json
{
  "theme": "dark",
  "fontFamily": "auto",
  "fontSize": 13,
  "terminalList": {
    "projects": "left",
    "showFolder": true,
    "showBranch": true,
    "showProgram": true,
    "colorStrength": 0.16,
    "workspaces": false,
    "workspaceNewTerminal": "tab"
  },
  "colors": {
    "dark": { "accent": "#e9a84c" },
    "light": {}
  },
  "bindings": {
    "nextProject": ["mouse5"],
    "closeTab": ["cmd-w", "middle-click in editorTabs"]
  },
  "openLinksIn": "chrome",
  "checkForUpdates": true
}
```

| Setting | Values |
| --- | --- |
| `theme` | `"dark"`, `"light"` or `"system"` (follows macOS) |
| `fontFamily` | A font installed on your Mac, or `"auto"` (JetBrains Mono, else SF Mono, else Menlo) |
| `fontSize` | The terminal's text size, 6–40. ⌘= and ⌘- change it until you quit; ⌘0 returns to this |
| `terminalList` | `projects`: `"left"` (a list on the left) or `"top"` (a bar under the title bar). Also which lines each project shows under its name, and how strongly a terminal's colour tints its tab (0–1). `workspaces`: a section opens as one workspace. `workspaceNewTerminal`: where a workspace's **+** opens a terminal, `"tab"` (the shown tab's folder) or `"ask"` (a menu of its projects) |
| `colors` | Colours to change in the dark or light theme, as `"name": "#rrggbb"` |
| `bindings` | Keys and mouse buttons changed in **Settings → Input bindings**, by action; an action that isn't here has its defaults, and `[]` gives it none. A key is `cmd-p`, `shift-cmd-g` or `f7`, a button `click`, `right-click`, `middle-click`, `mouse4` or `mouse5`, with the same `ctrl-`, `alt-`, `shift-` and `cmd-` before it. After it, `in terminal`, `in editor`, or for a button also `in terminalTabs`, `in editorTabs` or `in projectList`, keeps it to that part of the window |
| `openLinksIn` | What opens a web link ⌘-clicked in a terminal: `"chrome"` (Google Chrome, or the default browser if Chrome isn't installed) or `"system"` (the default browser) |
| `checkForUpdates` | `true` to look for a new release when Tern starts and every hour (updating always waits for you), `false` to check only when asked |

Colour names: `background`, `sidebar`, `selected`, `hover`, `surface`, `border`, `borderStrong`, `borderHover`,
`text`, `textSoft`, `textStrong`, `muted`, `faint`, `accent`, `accentHover`, `accentActive`, `onAccent`,
`selection`, `searchMatch`, `overlay`, `editorActiveLine`, `editorLineNumber`, `editorActiveLineNumber`, `red`,
`orange`, `yellow`, `green`, `cyan`, `blue`, `violet`, `pink`, `gray`, and the terminal's 16 colours `terminalBlack`,
`terminalRed`, `terminalGreen`, `terminalYellow`, `terminalBlue`, `terminalMagenta`, `terminalCyan`,
`terminalWhite`, and the same with `Bright` (`terminalBrightRed`, …).

If the file has a mistake, Tern tells you what it is. A file that isn't valid JSON is ignored until it's fixed, and
the settings already in use stay.

## Memory and CPU

Memory is the physical footprint of every process of the app, the number Activity Monitor shows, not counting the
shells and programs running inside it. CPU is the share of one core.

### Tern vs VS Code, Cursor and Antigravity

`node tests/compare-ide.mjs <three folders>` opens three projects in each app, each in its own window with Claude
Code running in a terminal (a task started on folder open in the editors), lets everything settle for a minute,
then samples for 30 seconds. Measured on 6 December 2026 on an M4 Pro with 24 GB, the projects being shallow clones
of Express, Flask and Tern:

| Three projects, Claude Code in each | Memory | CPU when idle | Processes |
| --- | --- | --- | --- |
| **Tern 0.3.2** | **189 MB** | **0%** | **1** |
| VS Code 1.149 | 2,214 MB | 5.5% | 18 |
| Cursor 3.33 | 2,955 MB | 6.1% | 28 |
| Antigravity 2.8 | 3,568 MB | 6.4% | 22 |

- Each editor started with a fresh profile: no extensions, signed out, telemetry and update checks off. These are
  the least memory they use; with your extensions and their AI features signed in, they use more.
- An editor's figure counts every process inside its app and every helper it starts from elsewhere: Cursor runs
  four extension hosts per window, Antigravity runs its agent (`agy`, about 350 MB) per window. The three Claude
  Code sessions and their shells (about 720 MB in every app) are left out, as are MCP servers from your own
  settings that Cursor and Antigravity start (`~/.cursor/mcp.json`, Antigravity's `mcp_config.json`).
- Tern ran its three projects in three windows, as the editors did; in one window with three projects it uses
  less.
- The editors' CPU when idle moved between 0.4% and 9.7% across four runs as they indexed and settled; Tern's
  stayed at 0 to 0.1%. Memory moved by under 10%.

### Compared with other terminals

`node tests/compare.mjs <three folders>` runs the same work in each app: three terminals, each running Claude Code,
in a 1512×949 window; then 1,000,000 lines printed at once and 50 lines a second in the first terminal. Measured on
3 December 2026 on an M4 Pro, one run:

| | Tern | Terminal (macOS) | Warp |
| --- | --- | --- | --- |
| Three Claude Code sessions, idle | **111 MB, 0%** | 167 MB, 0.1% | 623 MB, 1.6% |
| 1,000,000 lines at once | **3.0 s** (108% while running), 131 MB after | 14.7 s (22%), 180 MB after | — |
| 50 lines a second | **0.6%**, 114 MB | 10.2%, 257 MB | — |
| Settled after the output tests | **118 MB** | 229 MB | — |

Warp was measured as it was already in use, not restarted: four Claude Code tabs open for 11 hours, so its figure
includes their history, and its CPU comes from the one 5-second slice in which those sessions were idle (3.9% while
they worked). Terminal's three sessions are three stacked windows of the same size, because a script can't open
its tabs without Accessibility permission.

### Compared with Tern's first version

Tern started as an Electron app. With one window and three terminals (`node tests/measure.mjs`):

| Situation | Electron (first version) | Electron (optimised) | Tern today |
| --- | --- | --- | --- |
| Processes | 4 | 4 | **1** |
| Idle, three terminals | 484 MB, 2.1% | 147 MB, 1.0% | **85 MB, 0–0.5%** |
| Files, two files and a diff open (settled) | 476 MB, 5.0% | 237 MB, 1.9% | **82–117 MB, 0%** |
| A hidden terminal printing 50 lines a second | 11.2% | 4.7% | **0.4–0.8%** |
| 300,000 lines printed at once | 613 MB after | 242 MB after | **118–123 MB after, 15–16%** |
| App size | 266 MB | 266 MB | **23 MB** |

### Why it's small

- One process, drawn on the GPU by [GPUI](https://www.gpui.rs) (the framework behind the Zed editor), with
  components from [GPUI Kit](https://github.com/longbridge/gpui-kit). No bundled browser.
- The terminal engine is [alacritty_terminal](https://crates.io/crates/alacritty_terminal). Hidden terminals keep
  their output but aren't drawn.
- A terminal's folder and running program are read with macOS system calls (`proc_pidinfo`, `tcgetpgrp`) instead
  of polling `lsof`. The git branch is looked up only after a command finishes.
- The Git panel watches the repository with FSEvents instead of polling. Changes in ignored folders are dropped on
  the watcher's thread, and a burst of changes is read once, at most about once a second.
- Cursors don't blink: a blinking editor cursor kept about 100 MB of graphics memory.
- File search runs on the same parallel, gitignore-aware walker as ripgrep.

Every change is measured before and after; [docs/history.md](docs/history.md) records what was tried and why.

## Roadmap

- **Windows**, installed with Chocolatey ([issue #5](https://github.com/Nirmitee-tech/tern/issues/5)), then
  **Linux**. GPUI and the terminal engine already run there. The macOS-only parts are listed in
  [CONTRIBUTING.md](CONTRIBUTING.md#windows-and-linux), and the Chocolatey package is ready in
  `packaging/chocolatey`. Help is very welcome.
- **Notarized downloads** (an Apple Developer ID), so the disk image opens without the Open Anyway step.
- Ideas that keep the IDE closed without making Tern heavy: open an issue.

## Contributing

Bug reports, ideas and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) explains how to build Tern,
how the code is laid out, how to run the tests, and the rules every change follows: it starts from an issue, it is
made on a branch named after that issue, and it keeps Tern small and fast with five projects open at once. Working
with an AI agent? [AGENTS.md](AGENTS.md) gives it the same rules.

## License

[MIT](LICENSE). Tern is built on [GPUI](https://github.com/zed-industries/zed) and
[GPUI Kit](https://github.com/longbridge/gpui-kit) (Apache-2.0), [alacritty_terminal](https://github.com/alacritty/alacritty)
(Apache-2.0), the [ignore](https://github.com/BurntSushi/ripgrep/tree/master/crates/ignore) and memchr crates
(MIT or Unlicense) and [Lucide](https://lucide.dev) icons (ISC).
